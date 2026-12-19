//! Looking values up and working with references.

use std::cmp::Ordering;
use std::sync::Arc;

use super::criteria::{Wild, has_wildcards};
use super::text::txt;
use super::{FuncDef, NONE, func, func_a, func_e};
use crate::addr::{MAX_COLS, MAX_ROWS, Range, col_name, quote_sheet};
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
pub fn search_sorted(cx: &Cx, needle: &Value, hay: &[Value], ascending: bool) -> R<Option<usize>> {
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
        let idx: Vec<usize> = (0..hay.len()).collect();
        let (mut low, mut high) = (0, idx.len());
        while low < high {
            let middle = low + (high - low - 1) / 2;
            let Some(mid) = (middle..high).find(|&i| kind(&hay[i]) == k) else {
                work += (high - middle) as u64 / 8;
                high = middle;
                continue;
            };
            work += (mid - middle) as u64 / 8;
            let (o, cost) = compare_counted(&hay[idx[mid]], needle);
            work += cost;
            match o {
                Ordering::Less => low = mid + 1,
                Ordering::Greater => high = middle,
                Ordering::Equal => {
                    // The last of those that follow and are the same.
                    let mut same = |i: usize| {
                        let (o, cost) = compare_counted(&hay[idx[i]], needle);
                        work += cost + 1;
                        o == Ordering::Equal
                    };
                    let mut at = mid;
                    while at + 1 < high && at - mid < 1000 && same(at + 1) {
                        at += 1;
                    }
                    if at - mid == 1000 {
                        at += idx[at + 1..high].partition_point(|&i| {
                            compare_counted(&hay[i], needle).0 == Ordering::Equal
                        });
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
    let pos = idx.partition_point(|&i| {
        let (o, cost) = compare_counted(&hay[i], needle);
        work += cost;
        if ascending {
            o != Ordering::Greater
        } else {
            o != Ordering::Less
        }
    });
    cx.eng.tick(work)?;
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
    let table = cx.array(&a[1])?;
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
        search_sorted(cx, &needle, &keys, true)?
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
fn vector(cx: &Cx, v: &Value) -> R<(Arc<Array>, bool)> {
    let a = cx.array(v)?;
    let by_col = match v {
        Value::Ref(r) => r.range.cols() == 1,
        _ => a.cols == 1,
    };
    if !by_col && a.rows != 1 && !matches!(v, Value::Ref(r) if r.range.rows() == 1) {
        return Err(ErrKind::NA.into());
    }
    Ok((a, by_col))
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
            // With regular expressions; how they treat case is not written down.
            3 => {
                return Err(Stop::Unknown(
                    "Heseb does not look for regular expressions here".into(),
                ));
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

fn sub_ref(area: AreaRef, r1: u32, c1: u32, r2: u32, c2: u32) -> Value {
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
        Value::Array(arr) => (arr.rows, arr.cols),
        _ => (1, 1),
    };
    // With one line and one number, the number counts along the line.
    if a.len() == 2 && rows == 1 && cols > 1 {
        col = row;
        row = None;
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
            let mut data = Vec::with_capacity((r2 - r1 + 1) * (c2 - c1 + 1));
            for r in r1..=r2 {
                for c in c1..=c2 {
                    data.push(arr.get(r, c).clone());
                }
            }
            Ok(Array {
                rows: r2 - r1 + 1,
                cols: c2 - c1 + 1,
                data,
            }
            .into_value())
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
        None => Range::cell(cx.cell),
        Some(Value::Ref(r)) => r.range,
        Some(Value::Err(e)) => return Ok(Value::Err(*e)),
        Some(_) => return Err(ErrKind::Value.into()),
    };
    if row {
        // Whole columns would give a million numbers; the first says enough.
        let n = if range.rows() == MAX_ROWS {
            1
        } else {
            range.rows() as usize
        };
        cx.eng.tick(n as u64)?;
        Ok(Array::column(
            (0..n)
                .map(|i| Value::Num(f64::from(range.r1) + i as f64 + 1.0))
                .collect(),
        )
        .into_value())
    } else {
        let n = if range.cols() == MAX_COLS {
            1
        } else {
            range.cols() as usize
        };
        Ok(Array::row(
            (0..n)
                .map(|i| Value::Num(f64::from(range.c1) + i as f64 + 1.0))
                .collect(),
        )
        .into_value())
    }
}

fn dims(cx: &Cx, v: &Value) -> R<(f64, f64)> {
    Ok(match v {
        Value::Ref(r) => (f64::from(r.range.rows()), f64::from(r.range.cols())),
        Value::Array(a) => (a.rows as f64, a.cols as f64),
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
        let table = cx.array(&a[1])?;
        cx.eng.tick(table.data.len() as u64)?;
        if let Some(result) = a.get(2) {
            let found =
                search_sorted(cx, &needle, &table.data, true)?.ok_or(Stop::Err(ErrKind::NA))?;
            let res = cx.array(result)?;
            return Ok(res.data.get(found).cloned().unwrap_or(Value::Empty));
        }
        // One argument for both: search the first line, answer from the last.
        let wide = table.cols > table.rows;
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
        let found = search_sorted(cx, &needle, &keys, true)?.ok_or(Stop::Err(ErrKind::NA))?;
        Ok(if wide {
            table.get(table.rows - 1, found).clone()
        } else {
            table.get(found, table.cols - 1).clone()
        })
    }),
    func("MATCH", 2, 3, 0b101, |cx, a| {
        let needle = cx.scalar(&a[0])?;
        let (hay, _) = vector(cx, &a[1])?;
        let kind = match a.get(2) {
            Some(Value::Empty) => 0,
            Some(v) => cx.int(v)?.signum(),
            None => 1,
        };
        cx.eng.tick(hay.data.len() as u64)?;
        let found = match kind {
            0 => search(cx, &needle, &hay.data, exact_or_wildcard(&needle), false)?,
            1 => search_sorted(cx, &needle, &hay.data, true)?,
            _ => search_sorted(cx, &needle, &hay.data, false)?,
        };
        match found {
            Some(i) => Ok(Value::Num(i as f64 + 1.0)),
            None => Err(ErrKind::NA.into()),
        }
    }),
    func("XMATCH", 2, 4, 0b1101, |cx, a| {
        let needle = cx.scalar(&a[0])?;
        let (hay, _) = vector(cx, &a[1])?;
        match xsearch(cx, &needle, &hay.data, a.get(2), a.get(3))? {
            Some(i) => Ok(Value::Num(i as f64 + 1.0)),
            None => Err(ErrKind::NA.into()),
        }
    }),
    func_a("XLOOKUP", 3, 6, 0b000001, |cx, a| {
        let needle = cx.scalar(&a[0])?;
        let (hay, by_col) = vector(cx, &a[1])?;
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
                let arr = cx.array(other)?;
                if by_col {
                    if i >= arr.rows {
                        return Err(ErrKind::Value.into());
                    }
                    Ok(
                        Array::row((0..arr.cols).map(|c| arr.get(i, c).clone()).collect())
                            .into_value(),
                    )
                } else {
                    if i >= arr.cols {
                        return Err(ErrKind::Value.into());
                    }
                    Ok(
                        Array::column((0..arr.rows).map(|r| arr.get(r, i).clone()).collect())
                            .into_value(),
                    )
                }
            }
        }
    }),
    func_a("INDEX", 2, 4, NONE, index),
    func_a("OFFSET", 3, 5, NONE, offset),
    func_a("TRIMRANGE", 1, 3, NONE, trim_range),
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
            let slot = cx.eng.sheets[r.sheet as usize].slot(r.range.r1, r.range.c1);
            match slot.and_then(|s| s.formula) {
                Some(f) => txt(format!("={}", display(&cx.eng.formulas[f as usize].expr))),
                None => Err(ErrKind::NA.into()),
            }
        }
        Value::Err(e) => Ok(Value::Err(*e)),
        _ => Err(ErrKind::Value.into()),
    }),
];
