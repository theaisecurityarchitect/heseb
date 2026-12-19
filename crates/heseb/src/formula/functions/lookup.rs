//! Looking values up and working with references.

use std::cmp::Ordering;
use std::sync::Arc;

use super::criteria::{Wild, has_wildcards};
use super::text::txt;
use super::{FuncDef, NONE, func, func_a, func_e};
use crate::addr::{CellRef, MAX_COLS, MAX_ROWS, Range, col_name, quote_sheet};
use crate::formula::ast::{ErrKind, Expr, display};
use crate::formula::engine::{R, Stop};
use crate::formula::eval::Cx;
use crate::formula::value::{AreaRef, Array, Value, compare_counted, length, long};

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

/// Finds `needle` in `hay`, which need not be sorted.
pub fn search(
    cx: &Cx,
    needle: &Value,
    hay: &[Value],
    mode: Mode,
    reverse: bool,
) -> R<Option<usize>> {
    let needle = match needle {
        Value::Empty => &Value::Num(0.0),
        other => other,
    };
    let k = kind(needle);
    let order: Box<dyn Iterator<Item = usize>> = if reverse {
        Box::new((0..hay.len()).rev())
    } else {
        Box::new(0..hay.len())
    };
    if mode == Mode::Wildcard {
        if let Value::Text(p) = needle {
            let pattern: Vec<char> = p.chars().take(255).flat_map(char::to_lowercase).collect();
            let pattern = Wild::new(&pattern);
            for i in order {
                if let Value::Text(t) = &hay[i] {
                    let text: Vec<char> = t.chars().flat_map(char::to_lowercase).collect();
                    let (fits, turns) = pattern.fits(&text);
                    cx.eng.tick((length(&hay[i]) + long(turns)) / 8)?;
                    if fits {
                        return Ok(Some(i));
                    }
                }
            }
            return Ok(None);
        }
    }
    let order_of = |a: &Value, b: &Value| -> R<Ordering> {
        let (o, work) = compare_counted(a, b);
        if work > 0 {
            cx.eng.tick(work)?;
        }
        Ok(o)
    };
    let mut best: Option<usize> = None;
    for i in order {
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
            let (o, cost) = compare_counted(&hay[mid], needle);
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
    let idx: Vec<usize> = (0..hay.len()).filter(|&i| kind(&hay[i]) == k).collect();
    // Of equal values, and of those that are not sorted, it is not known
    // which one Excel takes.
    for pair in idx.windows(2) {
        let (o, cost) = compare_counted(&hay[pair[0]], &hay[pair[1]]);
        work += cost + 1;
        if o == Ordering::Less {
            return Err(super::open_question(
                "for values that are not sorted downwards",
            ));
        }
    }
    let pos = idx.partition_point(|&i| {
        let (o, cost) = compare_counted(&hay[i], needle);
        work += cost;
        o != Ordering::Less
    });
    cx.eng.tick(work)?;
    if pos > 1 && compare_counted(&hay[idx[pos - 2]], &hay[idx[pos - 1]]).0 == Ordering::Equal {
        return Err(super::open_question("for equal values sorted downwards"));
    }
    Ok(pos.checked_sub(1).map(|p| idx[p]))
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
    if index as usize > full_width {
        return Err(ErrKind::Ref.into());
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
        search(cx, &needle, &keys, exact_or_wildcard(&needle), false)?
    };
    let i = found.ok_or(Stop::Err(ErrKind::NA))?;
    let j = index as usize - 1;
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

fn vector(cx: &Cx, v: &Value) -> R<Line> {
    let (a, blank) = cx.searched(v)?;
    let by_col = match v {
        Value::Ref(r) => r.range.cols() == 1,
        _ => a.cols == 1,
    };
    if !by_col && a.rows != 1 && !matches!(v, Value::Ref(r) if r.range.rows() == 1) {
        return Err(ErrKind::NA.into());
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

/// The first or the last text in which a regular expression finds something.
fn search_pattern(cx: &Cx, needle: &Value, hay: &[Value], backwards: bool) -> R<Option<usize>> {
    let pattern = cx.text(needle)?;
    let mut found = [None, None];
    // Whether case counts here is written nowhere.
    for (fold, found) in [false, true].into_iter().zip(&mut found) {
        let place = |i: usize| if backwards { hay.len() - 1 - i } else { i };
        for i in (0..hay.len()).map(place) {
            let text = match &hay[i] {
                Value::Text(t) => t,
                Value::Empty => continue,
                _ => {
                    return Err(super::open_question(
                        "for a regular expression and values that are no texts",
                    ));
                }
            };
            if super::regexp::test(cx, text, &pattern, fold)? {
                *found = Some(i);
                break;
            }
        }
    }
    if found[0] != found[1] {
        return Err(super::open_question(
            "for a regular expression where upper and lower case count",
        ));
    }
    Ok(found[0])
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
                    None => search_pattern(cx, needle, hay, false),
                    Some(v) => match cx.int(v)? {
                        1 => search_pattern(cx, needle, hay, false),
                        -1 => search_pattern(cx, needle, hay, true),
                        _ => Err(super::open_question(
                            "for a regular expression in this order",
                        )),
                    },
                };
            }
            n => match_mode(n)?,
        },
    };
    let order = match order {
        None => 1,
        Some(Value::Empty) => return Err(super::unclear()),
        Some(v) => cx.int(v)?,
    };
    if !matches!(order, 1 | -1 | 2 | -2) {
        return Err(ErrKind::Value.into());
    }
    cx.eng.tick(hay.len() as u64)?;
    // Here nothing is looked for as nothing, not as zero.
    let nothing = matches!(needle, Value::Empty);
    let no_text = |v: &Value| matches!(v, Value::Text(t) if t.is_empty());
    if nothing || no_text(needle) {
        let is = |v: &Value| matches!(v, Value::Empty) || no_text(v);
        let found = if order < 0 {
            hay.iter().rposition(is)
        } else {
            hay.iter().position(is)
        };
        return match found {
            None if mode == Mode::Exact => Ok(None),
            // Both are found only as themselves; whether one stands for the
            // other is not known.
            Some(i) if mode == Mode::Exact && order.abs() == 1 && no_text(&hay[i]) != nothing => {
                Ok(Some(i))
            }
            _ => Err(super::open_question("for a search for nothing")),
        };
    }
    if order.abs() == 2 {
        // Halving only finds what a look at each would in sorted values.
        let wanted = if order > 0 {
            Ordering::Less
        } else {
            Ordering::Greater
        };
        for pair in hay.windows(2) {
            let (o, work) = compare_counted(&pair[0], &pair[1]);
            cx.eng.tick(work)?;
            if o != wanted || kind(&pair[0]) != kind(&pair[1]) {
                return Err(super::open_question(
                    "for a search by halves in values that are not sorted or not different",
                ));
            }
        }
    }
    search(cx, needle, hay, mode, order == -1)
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
    let many = |v: &Value| match v {
        Value::Ref(r) => r.range.area() > 1,
        Value::Array(a) => a.several(),
        _ => false,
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
                Ok(v) if many(&v) => Err(super::open_question("for lists of whole lines")),
                Ok(v) => cx.deref(v),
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
        row = None;
    }
    if a.len() == 2 && rows > 1 && cols > 1 && row != Some(0) && matches!(source, Value::Ref(_)) {
        return Err(super::open_question(
            "for INDEX with a row but no column in several columns; write 0 for all columns",
        ));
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
            Ok(arr.part(r1..r2 + 1, c1..c2 + 1).into_value())
        }
        other => Ok(other),
    }
}

fn offset(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let base = match &a[0] {
        Value::Ref(r) => *r,
        Value::Err(e) => return Ok(Value::Err(*e)),
        _ => return Err(ErrKind::Value.into()),
    };
    let rows = cx.int(&a[1])?;
    let cols = cx.int(&a[2])?;
    let size = |i: usize, d: u32| -> R<i64> {
        match a.get(i) {
            Some(Value::Empty) | None => Ok(i64::from(d)),
            Some(v) => cx.int(v),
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
        .into_value())
    } else {
        let n = range.cols() as usize;
        Ok(Array::row(
            (0..n)
                .map(|i| Value::Num(f64::from(range.c1) + i as f64 + 1.0))
                .collect(),
        )
        .into_value())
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
    let area = match &a[0] {
        Value::Ref(r) => *r,
        Value::Err(e) => return Err((*e).into()),
        _ => return Err(ErrKind::Value.into()),
    };
    let mode = |v: Option<&Value>| -> R<(bool, bool)> {
        let n = match v {
            Some(Value::Empty) | None => 3,
            Some(v) => cx.int(v)?,
        };
        if !(0..=3).contains(&n) {
            return Err(ErrKind::Value.into());
        }
        Ok((n & 1 == 1, n & 2 == 2))
    };
    let (rows, cols) = (mode(a.get(1))?, mode(a.get(2))?);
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
        let (height, width) = dims(cx, &a[1])?;
        let (table, blank) = cx.searched(&a[1])?;
        cx.eng.tick(table.data.len() as u64)?;
        if let Some(result) = a.get(2) {
            let blank = if width == 1.0 { blank } else { 0 };
            let found = search_sorted(cx, &needle, &table.data, blank, true)?
                .ok_or(Stop::Err(ErrKind::NA))?;
            let res = cx.long(result)?;
            let at = if res.cols == 1 {
                (found < res.height()).then(|| res.far(found, 0))
            } else {
                res.data.get(found)
            };
            return Ok(at.cloned().unwrap_or(Value::Empty));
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
        } = vector(cx, &a[1])?;
        let kind = match a.get(2) {
            Some(Value::Empty) => 0,
            Some(v) => cx.int(v)?.signum(),
            None => 1,
        };
        cx.eng.tick(hay.data.len() as u64)?;
        let found = match kind {
            0 => search(cx, &needle, &hay.data, exact_or_wildcard(&needle), false)?,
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
        let hay = vector(cx, &a[1])?.values;
        match xsearch(cx, &needle, &hay.data, a.get(2), a.get(3))? {
            Some(i) => Ok(Value::Num(i as f64 + 1.0)),
            None => Err(ErrKind::NA.into()),
        }
    }),
    func_a("XLOOKUP", 3, 6, 0b000001, |cx, a| {
        let needle = cx.scalar(&a[0])?;
        let Line {
            values: hay,
            by_col,
            ..
        } = vector(cx, &a[1])?;
        // Both must be equally long.
        let (asked, given) = (dims(cx, &a[1])?, dims(cx, &a[2])?);
        if if by_col {
            asked.0 != given.0
        } else {
            asked.1 != given.1
        } {
            return Err(ErrKind::Value.into());
        }
        let found = xsearch(cx, &needle, &hay.data, a.get(4), a.get(5))?;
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
                .into_value())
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
    func_a("INDIRECT", 1, 2, NONE, |cx, a| {
        let text = cx.text(&a[0])?;
        if !opt_bool(cx, a.get(1), true)? {
            return Err(Stop::Unknown(
                "Heseb does not read references written as R1C1".into(),
            ));
        }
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
    }),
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
                "Heseb does not write references as R1C1".into(),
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
            if name.contains(['[', ']']) {
                return Err(super::open_question("for the name of another workbook"));
            }
            s.push_str(&quote_sheet(&name));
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
