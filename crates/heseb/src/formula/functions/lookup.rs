//! Looking values up and working with references.

use std::cmp::Ordering;
use std::sync::Arc;

use super::criteria::{Wild, has_wildcards};
use super::text::txt;
use super::{FuncDef, NONE, func, func_a, func_e, given};
use crate::addr::{CellRef, MAX_COLS, MAX_ROWS, Range, col_name, quote_sheet};
use crate::formula::ast::{ErrKind, Expr, display};
use crate::formula::engine::{R, Stop};
use crate::formula::eval::Cx;
use crate::formula::order::{self, Asked};
use crate::formula::value::{AreaRef, Array, Value, compare_counted, compare_for, length, long};

/// How a value is looked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Only the same value.
    Exact,
    /// The same value, or else the next smaller one.
    OrSmaller,
    /// The same value, or else the next larger one.
    OrLarger,
    /// A text with `*`, `?` and `~`.
    Wildcard,
}

fn kind(v: &Value) -> u8 {
    match v {
        Value::Num(_) => 1,
        Value::Text(_) => 2,
        Value::Bool(_) => 3,
        Value::Err(_) => 4,
        _ => 0,
    }
}

/// Finds `needle` in `hay`, which need not be sorted. `by_signs` says that it
/// is compared character by character, as `MATCH` does and `XMATCH` does not.
pub fn search(
    cx: &Cx,
    needle: &Value,
    hay: &[Value],
    mode: Mode,
    reverse: bool,
    by_signs: bool,
) -> R<Option<usize>> {
    let needle = match needle {
        Value::Empty => &Value::Num(0.0),
        other => other,
    };
    let k = kind(needle);
    let places: Box<dyn Iterator<Item = usize>> = if reverse {
        Box::new((0..hay.len()).rev())
    } else {
        Box::new(0..hay.len())
    };
    if mode == Mode::Wildcard {
        if let Value::Text(p) = needle {
            let pattern: Vec<char> = p.chars().take(255).flat_map(char::to_lowercase).collect();
            let pattern = Wild::new(&pattern);
            let twin: Vec<char> = order::folded(p, false).take(255).collect();
            let twin = Wild::new(&twin);
            for i in places {
                if let Value::Text(t) = &hay[i] {
                    let text: Vec<char> = t.chars().flat_map(char::to_lowercase).collect();
                    let (fits, turns) = pattern.fits(&text);
                    cx.eng.tick((length(&hay[i]) + long(turns)) / 8)?;
                    if !(t.is_ascii() && p.is_ascii()) {
                        let text: Vec<char> = order::folded(t, false).collect();
                        let (other, turns) = twin.fits(&text);
                        cx.eng.tick((length(&hay[i]) + long(turns)) / 8)?;
                        if other != fits {
                            order::note();
                        }
                    }
                    if fits {
                        return Ok(Some(i));
                    }
                }
            }
            return Ok(None);
        }
    }
    let order_of = |a: &Value, b: &Value| -> R<Ordering> {
        let asked = match mode {
            Mode::OrSmaller | Mode::OrLarger => Asked::First,
            _ if by_signs => Asked::SameSigns,
            _ => Asked::Same,
        };
        let (o, work) = compare_for(a, b, asked);
        if work > 0 {
            cx.eng.tick(work)?;
        }
        Ok(o)
    };
    let mut best: Option<usize> = None;
    for i in places {
        let v = &hay[i];
        if kind(v) != k {
            continue;
        }
        match order_of(v, needle)? {
            Ordering::Equal => return Ok(Some(i)),
            Ordering::Less if mode == Mode::OrSmaller => {
                let beyond = match best {
                    Some(b) => order_of(v, &hay[b])? == Ordering::Greater,
                    None => true,
                };
                if beyond {
                    best = Some(i);
                }
            }
            Ordering::Greater if mode == Mode::OrLarger => {
                let beyond = match best {
                    Some(b) => order_of(v, &hay[b])? == Ordering::Less,
                    None => true,
                };
                if beyond {
                    best = Some(i);
                }
            }
            _ => {}
        }
    }
    Ok(best)
}

/// Finds the place of `needle` in sorted values the way `VLOOKUP` and
/// `MATCH` do without an exact match: the last value that is not beyond it.
/// `blank` empty places follow the values, which count for where the middle
/// is.
pub fn search_sorted(
    cx: &Cx,
    needle: &Value,
    hay: &[Value],
    blank: usize,
    ascending: bool,
) -> R<Option<usize>> {
    let needle = match needle {
        Value::Empty => &Value::Num(0.0),
        other => other,
    };
    let k = kind(needle);
    let mut work = 0;
    if ascending {
        // Halving with the steps of Excel, so that values that are not
        // sorted give what Excel gives. Where a value of another kind stands
        // in the middle, the next one of the right kind counts.
        let (mut low, mut high) = (0, hay.len() + blank);
        while low < high {
            let middle = low + (high - low - 1) / 2;
            let Some(mid) = (middle..high.min(hay.len())).find(|&i| kind(&hay[i]) == k) else {
                work += high.min(hay.len()).saturating_sub(middle) as u64 / 8 + 1;
                high = middle;
                continue;
            };
            work += (mid - middle) as u64 / 8;
            let (o, cost) = compare_for(&hay[mid], needle, Asked::First);
            work += cost;
            match o {
                Ordering::Less => low = mid + 1,
                Ordering::Greater => high = middle,
                Ordering::Equal => {
                    // The last of those that follow and are the same.
                    let mut same = |i: usize| {
                        let (o, cost) = compare_counted(&hay[i], needle);
                        work += cost + 1;
                        o == Ordering::Equal
                    };
                    let mut at = mid;
                    while at + 1 < high.min(hay.len()) && at - mid < 1000 && same(at + 1) {
                        at += 1;
                    }
                    if at - mid == 1000 {
                        at += hay[at + 1..high.min(hay.len())]
                            .partition_point(|v| compare_counted(v, needle).0 == Ordering::Equal);
                    }
                    low = at + 1;
                    break;
                }
            }
        }
        cx.eng.tick(work)?;
        return Ok((0..low).rev().find(|&i| kind(&hay[i]) == k));
    }
    // One after the other, until one is below it; of equal ones the first.
    let mut last = None;
    for (i, v) in hay.iter().enumerate().filter(|(_, v)| kind(v) == k) {
        let (order, cost) = compare_for(v, needle, Asked::First);
        work += cost + 1;
        match order {
            Ordering::Less => break,
            Ordering::Equal => {
                last = Some(i);
                break;
            }
            Ordering::Greater => last = Some(i),
        }
        if work > 10_000 {
            cx.eng.tick(std::mem::take(&mut work))?;
        }
    }
    cx.eng.tick(work)?;
    Ok(last)
}

fn exact_or_wildcard(needle: &Value) -> Mode {
    match needle {
        Value::Text(t) if has_wildcards(t) => Mode::Wildcard,
        _ => Mode::Exact,
    }
}

fn opt_bool(cx: &Cx, v: Option<&Value>, default: bool) -> R<bool> {
    match v {
        Some(v) => cx.boolean(v),
        None => Ok(default),
    }
}

fn lookup_table(cx: &mut Cx, a: &[Value], vertical: bool) -> R<Value> {
    let needle = cx.scalar(&a[0])?;
    let (table, blank) = cx.searched(&a[1])?;
    let index = cx.int(&a[2])?;
    let approximate = opt_bool(cx, a.get(3), true)?;
    let (len, width) = if vertical {
        (table.rows, table.cols)
    } else {
        (table.cols, table.rows)
    };
    if index < 1 {
        return Err(ErrKind::Value.into());
    }
    // The table as given, not the part in use, decides what is out of range.
    let full_width = match &a[1] {
        Value::Ref(r) if vertical => r.range.cols() as usize,
        Value::Ref(r) => r.range.rows() as usize,
        // The rows below that are empty count, too.
        _ if !vertical => width + blank,
        _ => width,
    };
    // A table that is a text is none, unless it says a number.
    if matches!(&a[1], Value::Text(_)) && crate::formula::eval::to_num(&a[1]).is_err() {
        return Err(ErrKind::Value.into());
    }
    cx.eng.tick(len as u64)?;
    let keys: Vec<Value> = (0..len)
        .map(|i| {
            if vertical {
                table.get(i, 0).clone()
            } else {
                table.get(0, i).clone()
            }
        })
        .collect();
    let found = if approximate {
        search_sorted(cx, &needle, &keys, if vertical { blank } else { 0 }, true)?
    } else {
        search(cx, &needle, &keys, exact_or_wildcard(&needle), false, true)?
    };
    let i = found.ok_or(Stop::Err(ErrKind::NA))?;
    let j = index as usize - 1;
    if j >= full_width {
        return Err(ErrKind::Ref.into());
    }
    if j >= width {
        return Ok(Value::Empty);
    }
    Ok(if vertical {
        table.get(i, j).clone()
    } else {
        table.get(j, i).clone()
    })
}

/// The values of an argument as one line, which it must be.
struct Line {
    values: Arc<Array>,
    /// How many empty values follow.
    blank: usize,
    /// Whether it is a column.
    by_col: bool,
}

fn vector(cx: &Cx, v: &Value, many: ErrKind) -> R<Line> {
    let (a, blank) = cx.searched(v)?;
    let by_col = match v {
        Value::Ref(r) => r.range.cols() == 1,
        _ => a.cols == 1,
    };
    if !by_col && a.rows != 1 && !matches!(v, Value::Ref(r) if r.range.rows() == 1) {
        return Err(many.into());
    }
    Ok(Line {
        values: a,
        blank,
        by_col,
    })
}

fn match_mode(n: i64) -> Result<Mode, ErrKind> {
    match n {
        0 => Ok(Mode::Exact),
        -1 => Ok(Mode::OrSmaller),
        1 => Ok(Mode::OrLarger),
        2 => Ok(Mode::Wildcard),
        _ => Err(ErrKind::Value),
    }
}

/// The name of a sheet before a reference, which may have a workbook in square
/// brackets before it. Then neither can be mistaken for a cell.
fn quote_place(name: &str) -> String {
    let word = |s: &str| {
        s.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'))
    };
    if let Some((book, sheet)) = name.strip_prefix('[').and_then(|r| r.split_once(']')) {
        let digit = sheet.starts_with(|c: char| c.is_ascii_digit());
        if !book.is_empty() && word(book) && word(sheet) && !digit {
            return name.to_owned();
        }
    }
    quote_sheet(name)
}

/// The first or the last text in which a regular expression finds something.
fn search_pattern(cx: &Cx, needle: &Value, hay: &[Value], backwards: bool) -> R<Option<usize>> {
    let pattern = cx.text(needle)?;
    let place = |i: usize| if backwards { hay.len() - 1 - i } else { i };
    for i in (0..hay.len()).map(place) {
        let text = match &hay[i] {
            Value::Text(t) => t.to_string(),
            Value::Empty => String::new(),
            // A number as it is written, which for a fraction depends on the
            // language.
            Value::Num(n) if n.fract() == 0.0 => crate::formula::value::general(*n),
            Value::Err(_) => continue,
            // Also these are written in the language of Excel.
            _ => {
                return Err(super::open_question(
                    "for a regular expression and such values",
                ));
            }
        };
        if super::regexp::test(cx, &text, &pattern, false)? {
            return Ok(Some(i));
        }
    }
    Ok(None)
}

fn xsearch(
    cx: &Cx,
    needle: &Value,
    hay: &[Value],
    mode: Option<&Value>,
    order: Option<&Value>,
) -> R<Option<usize>> {
    let mode = match mode {
        Some(Value::Empty) | None => Mode::Exact,
        Some(v) => match cx.int(v)? {
            3 => {
                return match order {
                    None | Some(Value::Empty) => search_pattern(cx, needle, hay, false),
                    Some(v) => match cx.int(v)? {
                        1 => search_pattern(cx, needle, hay, false),
                        -1 => search_pattern(cx, needle, hay, true),
                        _ => Err(ErrKind::Value.into()),
                    },
                };
            }
            n => match_mode(n)?,
        },
    };
    let order = match order {
        None => 1,
        Some(Value::Empty) => 1,
        Some(v) => cx.int(v)?,
    };
    if !matches!(order, 1 | -1 | 2 | -2) {
        return Err(ErrKind::Value.into());
    }
    cx.eng.tick(hay.len() as u64)?;
    // Here nothing is looked for as nothing, not as zero.
    if matches!(needle, Value::Empty) {
        let is = |v: &Value| matches!(v, Value::Empty);
        let found = if order < 0 {
            hay.iter().rposition(is)
        } else {
            hay.iter().position(is)
        };
        return match found {
            None if mode == Mode::OrSmaller => {
                Err(super::open_question("for a search for nothing"))
            }
            found => Ok(found),
        };
    }
    if order.abs() == 2 {
        // Halving only finds what a look at each would in sorted values. Of
        // equal ones it finds the first going up and the last going down.
        let wrong = if order > 0 {
            Ordering::Greater
        } else {
            Ordering::Less
        };
        for pair in hay.windows(2) {
            let (o, work) = compare_for(&pair[0], &pair[1], Asked::First);
            cx.eng.tick(work)?;
            if o == wrong || kind(&pair[0]) != kind(&pair[1]) {
                return Err(super::open_question(
                    "for a search by halves in values that are not sorted",
                ));
            }
        }
    }
    let found = search(cx, needle, hay, mode, order < 0, false)?;
    if order.abs() == 2 && mode == Mode::OrSmaller {
        // Of smaller ones that are equal the one nearest to the larger ones.
        if let Some(i) = found.filter(|i| compare_counted(&hay[*i], needle).0 != Ordering::Equal) {
            let same = |v: &Value| compare_counted(v, &hay[i]).0 == Ordering::Equal;
            return Ok(if order > 0 {
                hay.iter().rposition(same)
            } else {
                hay.iter().position(same)
            });
        }
    }
    Ok(found)
}

/// Some of the cells of an area.
pub fn sub_ref(area: AreaRef, r1: u32, c1: u32, r2: u32, c2: u32) -> Value {
    Value::Ref(AreaRef {
        sheet: area.sheet,
        range: Range {
            r1: area.range.r1 + r1,
            c1: area.range.c1 + c1,
            r2: area.range.r1 + r2,
            c2: area.range.c1 + c2,
        },
    })
}

fn index(cx: &mut Cx, a: &[Value]) -> R<Value> {
    given(&a[..1])?;
    let many = |v: &Value| match v {
        Value::Ref(r) => r.range.area() > 1,
        v => matches!(v, Value::Array(_)),
    };
    if a[1..].iter().any(many) {
        // For lists of places the value at each.
        let places: Vec<Value> = a[1..]
            .iter()
            .map(|v| cx.deref(v.clone()))
            .collect::<R<_>>()?;
        let mut one = a.to_vec();
        return cx.each_place(&places, |cx, at| {
            one[1..].clone_from_slice(at);
            if let Some(e) = at.iter().find(|v| v.is_err()) {
                return Ok(e.clone());
            }
            match index(cx, &one) {
                Err(Stop::Err(e)) => Ok(Value::Err(e)),
                // Of a whole line the first.
                Ok(v) => cx.first(&v),
                stop => stop,
            }
        });
    }
    let opt = |i: usize| -> R<Option<i64>> {
        match a.get(i) {
            Some(Value::Empty) | None => Ok(None),
            Some(v) => Ok(Some(cx.int(v)?)),
        }
    };
    let (mut row, mut col) = (opt(1)?, opt(2)?);
    let source = match &a[0] {
        Value::Refs(areas) => {
            let n = opt(3)?.unwrap_or(1);
            if n < 1 || n as usize > areas.len() {
                return Err(ErrKind::Ref.into());
            }
            Value::Ref(areas[n as usize - 1])
        }
        Value::Err(e) => return Ok(Value::Err(*e)),
        other => other.clone(),
    };
    let (rows, cols) = match &source {
        Value::Ref(r) => (r.range.rows() as usize, r.range.cols() as usize),
        Value::Array(arr) => (arr.height(), arr.cols),
        _ => (1, 1),
    };
    // With one line and one number, the number counts along the line.
    if a.len() == 2 && rows == 1 && cols > 1 {
        col = row;
        row = Some(1);
    }
    // Of cells with several rows and columns it takes no row alone, only with
    // a comma behind it. Of an array it does.
    if a.len() == 2 && rows > 1 && cols > 1 && matches!(source, Value::Ref(_)) {
        return Err(ErrKind::Ref.into());
    }
    let row = row.unwrap_or(0);
    let col = col.unwrap_or(0);
    if row < 0 || col < 0 {
        return Err(ErrKind::Value.into());
    }
    if row as usize > rows || col as usize > cols {
        return Err(ErrKind::Ref.into());
    }
    let (r1, r2) = if row == 0 {
        (0, rows - 1)
    } else {
        (row as usize - 1, row as usize - 1)
    };
    let (c1, c2) = if col == 0 {
        (0, cols - 1)
    } else {
        (col as usize - 1, col as usize - 1)
    };
    match source {
        Value::Ref(area) => Ok(sub_ref(area, r1 as u32, c1 as u32, r2 as u32, c2 as u32)),
        Value::Array(arr) => {
            cx.eng
                .tick((arr.rows.min(r2 - r1 + 1) * (c2 - c1 + 1)) as u64)?;
            let part = arr.part(r1..r2 + 1, c1..c2 + 1);
            Ok(if row > 0 && col > 0 {
                part.or_single()
            } else {
                part.into_value()
            })
        }
        other => Ok(other),
    }
}

/// Whether an argument holds several values where one is usual.
fn is_list(v: &Value) -> bool {
    matches!(v, Value::Array(_)) || matches!(v, Value::Ref(r) if r.range.area() > 1)
}

fn indirect(cx: &mut Cx, a: &[Value]) -> R<Value> {
    if a.iter().any(is_list) {
        return cx.places(a, indirect);
    }
    let text = cx.text(&a[0])?;
    if !opt_bool(cx, a.get(1), true)? {
        return Err(Stop::Unknown(
            "Heseb does not read references written as R1C1".into(),
        ));
    }
    cx.eng.tick(4 * text.len() as u64)?;
    let Ok(expr) = crate::formula::parse::parse(&text) else {
        return Err(ErrKind::Ref.into());
    };
    if !matches!(
        expr.unparen(),
        Expr::Ref(_) | Expr::Name(_) | Expr::Table(_)
    ) {
        return Err(ErrKind::Ref.into());
    }
    match cx.eval(&expr)? {
        v @ (Value::Ref(_) | Value::Refs(_)) => Ok(v),
        _ => Err(ErrKind::Ref.into()),
    }
}

fn offset(cx: &mut Cx, a: &[Value]) -> R<Value> {
    if a[1..].iter().any(is_list) {
        let base = a[0].clone();
        return cx.places(&a[1..], |cx, one| {
            let mut args = vec![base.clone()];
            args.extend_from_slice(one);
            offset(cx, &args)
        });
    }
    let base = match &a[0] {
        Value::Ref(r) => *r,
        Value::Err(e) => return Ok(Value::Err(*e)),
        _ => return Err(ErrKind::Value.into()),
    };
    let rows = cx.int_cut(&a[1])?;
    let cols = cx.int_cut(&a[2])?;
    let size = |i: usize, d: u32| -> R<i64> {
        match a.get(i) {
            Some(Value::Empty) | None => Ok(i64::from(d)),
            Some(v) => {
                let n = cx.num(v)?;
                if n != 0.0 && n.abs() < 1.0 {
                    return Err(super::open_question("for a part of a row or a column"));
                }
                cx.int_cut(v)
            }
        }
    };
    let h = size(3, base.range.rows())?;
    let w = size(4, base.range.cols())?;
    if h == 0 || w == 0 {
        return Err(ErrKind::Ref.into());
    }
    // A negative size counts back from the starting cell.
    let (mut r1, mut c1) = (
        i64::from(base.range.r1) + rows,
        i64::from(base.range.c1) + cols,
    );
    let (mut r2, mut c2) = (r1 + h - h.signum(), c1 + w - w.signum());
    if r1 > r2 {
        std::mem::swap(&mut r1, &mut r2);
    }
    if c1 > c2 {
        std::mem::swap(&mut c1, &mut c2);
    }
    if r1 < 0 || c1 < 0 || r2 >= i64::from(MAX_ROWS) || c2 >= i64::from(MAX_COLS) {
        return Err(ErrKind::Ref.into());
    }
    Ok(Value::Ref(AreaRef {
        sheet: base.sheet,
        range: Range {
            r1: r1 as u32,
            c1: c1 as u32,
            r2: r2 as u32,
            c2: c2 as u32,
        },
    }))
}

fn row_or_column(cx: &mut Cx, a: &[Value], row: bool) -> R<Value> {
    let range = match a.first() {
        // Entered into several cells, a formula stands in all of them.
        None => cx.eng.entered(cx.home, cx.cell),
        Some(Value::Ref(r)) => r.range,
        Some(Value::Err(e)) => return Ok(Value::Err(*e)),
        Some(_) => return Err(ErrKind::Value.into()),
    };
    if row {
        let n = range.rows() as usize;
        cx.eng.tick(n as u64)?;
        Ok(Array::column(
            (0..n)
                .map(|i| Value::Num(f64::from(range.r1) + i as f64 + 1.0))
                .collect(),
        )
        .or_single())
    } else {
        let n = range.cols() as usize;
        Ok(Array::row(
            (0..n)
                .map(|i| Value::Num(f64::from(range.c1) + i as f64 + 1.0))
                .collect(),
        )
        .or_single())
    }
}

pub fn dims(cx: &Cx, v: &Value) -> R<(f64, f64)> {
    Ok(match v {
        Value::Ref(r) => (f64::from(r.range.rows()), f64::from(r.range.cols())),
        Value::Array(a) => (a.height() as f64, a.cols as f64),
        Value::Err(e) => return Err((*e).into()),
        Value::Refs(_) => return Err(ErrKind::Value.into()),
        _ => {
            let _ = cx;
            (1.0, 1.0)
        }
    })
}

/// A range without the empty rows and columns at its edges: 0 trims none, 1
/// those in front, 2 those behind, 3 both.
fn trim_range(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let mode = |v: Option<&Value>| -> R<(bool, bool)> {
        let n = match v {
            Some(Value::Empty) | None => 3,
            Some(v) if cx.num(v)?.fract() != 0.0 => return Err(ErrKind::Value.into()),
            Some(v) => cx.int(v)?,
        };
        if !(0..=3).contains(&n) {
            return Err(ErrKind::Value.into());
        }
        Ok((n & 1 == 1, n & 2 == 2))
    };
    let (rows, cols) = (mode(a.get(1))?, mode(a.get(2))?);
    let area = match &a[0] {
        Value::Ref(r) => *r,
        Value::Err(e) => return Err((*e).into()),
        Value::Empty | Value::Refs(_) | Value::Places(_) => return Err(ErrKind::Value.into()),
        // Values have no empty edges.
        other => return Ok(other.clone()),
    };
    let mut used: Option<Range> = None;
    cx.eng.visit(area, &mut |r, c, v| {
        if !matches!(v, Value::Empty) {
            let u = used.get_or_insert(Range {
                r1: r,
                c1: c,
                r2: r,
                c2: c,
            });
            u.r1 = u.r1.min(r);
            u.c1 = u.c1.min(c);
            u.r2 = u.r2.max(r);
            u.c2 = u.c2.max(c);
        }
        Ok(())
    })?;
    let Some(used) = used else {
        return Err(ErrKind::Ref.into());
    };
    let full = area.range;
    Ok(Value::Ref(AreaRef {
        sheet: area.sheet,
        range: Range {
            r1: if rows.0 { used.r1 } else { full.r1 },
            c1: if cols.0 { used.c1 } else { full.c1 },
            r2: if rows.1 { used.r2 } else { full.r2 },
            c2: if cols.1 { used.c2 } else { full.c2 },
        },
    }))
}

pub const FUNCS: &[FuncDef] = &[
    func("VLOOKUP", 3, 4, 0b1101, |cx, a| lookup_table(cx, a, true)),
    func("HLOOKUP", 3, 4, 0b1101, |cx, a| lookup_table(cx, a, false)),
    func("LOOKUP", 2, 3, 0b001, |cx, a| {
        let needle = cx.scalar(&a[0])?;
        given(&a[1..2])?;
        let (height, width) = dims(cx, &a[1])?;
        let (table, blank) = cx.searched(&a[1])?;
        cx.eng.tick(table.data.len() as u64)?;
        if let Some(result) = a.get(2) {
            let blank = if width == 1.0 { blank } else { 0 };
            let found = search_sorted(cx, &needle, &table.data, blank, true)?
                .ok_or(Stop::Err(ErrKind::NA))?;
            return match result {
                // It goes on behind the cells given.
                Value::Ref(r) => {
                    let (rows, cols) = (r.range.rows(), r.range.cols());
                    if rows > 1 && cols > 1 {
                        return Err(ErrKind::NA.into());
                    }
                    let mut at = CellRef::new(r.range.r1, r.range.c1);
                    if rows > 1 {
                        at.row += found as u32;
                    } else {
                        at.col += found as u32;
                    }
                    if at.row >= MAX_ROWS || at.col >= MAX_COLS {
                        return Err(super::open_question("beyond the end of the sheet"));
                    }
                    cx.eng.cell(r.sheet, at.row, at.col)
                }
                Value::Array(res) if res.cols > 1 && res.height() > 1 => Err(ErrKind::NA.into()),
                Value::Array(res) => {
                    let at = if res.cols == 1 {
                        (found < res.height()).then(|| res.far(found, 0))
                    } else {
                        res.data.get(found)
                    };
                    at.cloned().ok_or(Stop::Err(ErrKind::NA))
                }
                Value::Err(e) => Err((*e).into()),
                Value::Empty => Err(ErrKind::Value.into()),
                one if found == 0 => Ok(one.clone()),
                _ => Err(ErrKind::NA.into()),
            };
        }
        // One argument for both: search the first line, answer from the last.
        let wide = width > height;
        let n = if wide { table.cols } else { table.rows };
        let keys: Vec<Value> = (0..n)
            .map(|i| {
                if wide {
                    table.get(0, i).clone()
                } else {
                    table.get(i, 0).clone()
                }
            })
            .collect();
        let blank = if wide { 0 } else { blank };
        let found =
            search_sorted(cx, &needle, &keys, blank, true)?.ok_or(Stop::Err(ErrKind::NA))?;
        // The last line may be one that holds nothing.
        Ok(if wide && table.rows as f64 == height {
            table.get(table.rows - 1, found).clone()
        } else if !wide && table.cols as f64 == width {
            table.get(found, table.cols - 1).clone()
        } else {
            Value::Empty
        })
    }),
    func("MATCH", 2, 3, 0b101, |cx, a| {
        let needle = cx.scalar(&a[0])?;
        let Line {
            values: hay, blank, ..
        } = vector(cx, &a[1], ErrKind::NA)?;
        if matches!(&a[1], Value::Text(_)) && crate::formula::eval::to_num(&a[1]).is_err() {
            return Err(ErrKind::Value.into());
        }
        let kind = match a.get(2) {
            Some(Value::Empty) => 0,
            // Anything below 0 counts, however little.
            Some(v) => cx.num(v)?.partial_cmp(&0.0).map_or(0, |o| o as i64),
            None => 1,
        };
        cx.eng.tick(hay.data.len() as u64)?;
        let found = match kind {
            0 => search(
                cx,
                &needle,
                &hay.data,
                exact_or_wildcard(&needle),
                false,
                true,
            )?,
            1 => search_sorted(cx, &needle, &hay.data, blank, true)?,
            _ => search_sorted(cx, &needle, &hay.data, blank, false)?,
        };
        match found {
            Some(i) => Ok(Value::Num(i as f64 + 1.0)),
            None => Err(ErrKind::NA.into()),
        }
    }),
    func("XMATCH", 2, 4, 0b1101, |cx, a| {
        let needle = cx.scalar(&a[0])?;
        given(&a[1..2])?;
        let hay = vector(cx, &a[1], ErrKind::Value)?.values;
        match xsearch(cx, &needle, &hay.data, a.get(2), a.get(3))? {
            Some(i) => Ok(Value::Num(i as f64 + 1.0)),
            None => Err(ErrKind::NA.into()),
        }
    }),
    func_a("XLOOKUP", 3, 6, 0b110001, |cx, a| {
        let needle = cx.scalar(&a[0])?;
        given(&a[1..2])?;
        let Line {
            values: hay,
            by_col,
            ..
        } = vector(cx, &a[1], ErrKind::Value)?;
        // Both must be equally long.
        let (asked, given) = (dims(cx, &a[1])?, dims(cx, &a[2])?);
        let differ = if by_col {
            asked.0 != given.0
        } else {
            asked.1 != given.1
        };
        let one = asked == (1.0, 1.0);
        if differ && !one {
            return Err(ErrKind::Value.into());
        }
        let found = xsearch(cx, &needle, &hay.data, a.get(4), a.get(5))?;
        if differ && found.is_some() {
            // For a single cell all of the result belongs to it.
            return Ok(a[2].clone());
        }
        let Some(i) = found else {
            return match a.get(3) {
                Some(Value::Empty) | None => Err(ErrKind::NA.into()),
                Some(v) => Ok(v.clone()),
            };
        };
        match &a[2] {
            Value::Ref(area) => {
                let (rows, cols) = (area.range.rows(), area.range.cols());
                let i = i as u32;
                if by_col {
                    if i >= rows {
                        return Err(ErrKind::Value.into());
                    }
                    Ok(sub_ref(*area, i, 0, i, cols - 1))
                } else {
                    if i >= cols {
                        return Err(ErrKind::Value.into());
                    }
                    Ok(sub_ref(*area, 0, i, rows - 1, i))
                }
            }
            other => {
                let arr = cx.long(other)?;
                Ok(if by_col {
                    arr.part(i..i + 1, 0..arr.cols)
                } else {
                    arr.part(0..arr.height(), i..i + 1)
                }
                .or_single())
            }
        }
    }),
    func_a("INDEX", 2, 4, NONE, index),
    func_a("OFFSET", 3, 5, NONE, offset),
    func_a("TRIMRANGE", 1, 3, NONE, trim_range),
    // What Excel writes for `A1.:.A9`, `A1.:A9` and `A1:.A9`.
    func_a("_TRO_ALL", 1, 1, NONE, trim_range),
    func_a("_TRO_LEADING", 1, 1, NONE, |cx, a| {
        trim_range(cx, &[a[0].clone(), Value::Num(1.0), Value::Num(1.0)])
    }),
    func_a("_TRO_TRAILING", 1, 1, NONE, |cx, a| {
        trim_range(cx, &[a[0].clone(), Value::Num(2.0), Value::Num(2.0)])
    }),
    func_a("INDIRECT", 1, 2, NONE, indirect),
    func_a("ROW", 0, 1, NONE, |cx, a| row_or_column(cx, a, true)),
    func_a("COLUMN", 0, 1, NONE, |cx, a| row_or_column(cx, a, false)),
    func("ROWS", 1, 1, NONE, |cx, a| {
        Ok(Value::Num(dims(cx, &a[0])?.0))
    }),
    func("COLUMNS", 1, 1, NONE, |cx, a| {
        Ok(Value::Num(dims(cx, &a[0])?.1))
    }),
    func("AREAS", 1, 1, NONE, |_, a| match &a[0] {
        Value::Ref(_) => Ok(Value::Num(1.0)),
        Value::Refs(areas) => Ok(Value::Num(areas.len() as f64)),
        Value::Err(e) => Ok(Value::Err(*e)),
        _ => Err(ErrKind::Value.into()),
    }),
    func("ADDRESS", 2, 5, u32::MAX, |cx, a| {
        let row = cx.int(&a[0])?;
        let col = cx.int(&a[1])?;
        let abs = match a.get(2) {
            Some(Value::Empty) | None => 1,
            Some(v) => cx.int(v)?,
        };
        if !opt_bool(cx, a.get(3), true)? {
            return Err(Stop::Unknown(
                "a reference as rows and columns is written in the language of Excel".into(),
            ));
        }
        if !(1..=i64::from(MAX_ROWS)).contains(&row) || !(1..=i64::from(MAX_COLS)).contains(&col) {
            return Err(ErrKind::Value.into());
        }
        let (abs_row, abs_col) = match abs {
            1 => (true, true),
            2 => (true, false),
            3 => (false, true),
            4 => (false, false),
            _ => return Err(ErrKind::Value.into()),
        };
        let mut s = String::new();
        if let Some(sheet) = a.get(4) {
            let name = cx.text(sheet)?;
            if !name.is_empty() {
                s.push_str(&quote_place(&name));
            }
            s.push('!');
        }
        if abs_col {
            s.push('$');
        }
        s.push_str(&col_name(col as u32 - 1));
        if abs_row {
            s.push('$');
        }
        s.push_str(&row.to_string());
        txt(s)
    }),
    func_e("HYPERLINK", 1, 2, u32::MAX, |cx, a| {
        cx.scalar(a.get(1).unwrap_or(&a[0]))
    }),
    func("FORMULATEXT", 1, 1, NONE, |cx, a| match &a[0] {
        Value::Ref(r) => {
            let first = CellRef::new(r.range.r1, r.range.c1);
            match cx.eng.formula_at(r.sheet, first)? {
                Some(f) => {
                    let mut long = false;
                    f.walk(|e| {
                        if let Expr::Num(n) = e {
                            long |= format!("{:.14e}", n).parse() != Ok(*n);
                        }
                    });
                    if long {
                        return Err(super::open_question(
                            "for a formula with a number of more than 15 digits",
                        ));
                    }
                    txt(format!("={}", display(f)))
                }
                None => Err(ErrKind::NA.into()),
            }
        }
        Value::Err(e) => Ok(Value::Err(*e)),
        _ => Err(ErrKind::Value.into()),
    }),
];
