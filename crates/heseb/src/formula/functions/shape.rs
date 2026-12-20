//! Functions that build, cut and reorder arrays, and those that take a
//! `LAMBDA`.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::sync::Arc;

use super::{FuncDef, MANY, NONE, filled, func, func_a, func_e, given};
use crate::addr::{CellRef, Range};
use crate::formula::ast::ErrKind;
use crate::formula::engine::{MAX_ARRAY_CELLS, R, Stop};
use crate::formula::eval::{Cx, to_bool};
use crate::formula::order::{self, Asked};
use crate::formula::value::{AreaRef, Array, Lambda, Value, compare, sort_cost};

fn grid(rows: usize, cols: usize, data: Vec<Value>) -> R<Value> {
    if rows == 0 || cols == 0 {
        return Err(ErrKind::Calc.into());
    }
    Ok(Array::new(rows, cols, data).into_value())
}

fn too_large() -> Stop {
    Stop::Unknown("the array is larger than Heseb calculates with".into())
}

/// The last of these rows repeated so many times more.
fn and_more(v: Value, more: usize) -> Value {
    match v {
        v if more == 0 => v,
        Value::Array(a) => {
            let mut a = Arc::unwrap_or_clone(a);
            a.more += more;
            a.into_value()
        }
        one => Array {
            rows: 1,
            cols: 1,
            data: vec![one],
            more,
        }
        .into_value(),
    }
}

fn row_of(a: &Array, r: usize) -> Vec<Value> {
    (0..a.cols).map(|c| a.far(r, c).clone()).collect()
}

/// What comparing costs when so many lines are sorted by several keys.
fn compared(lines: usize, keys: usize) -> u64 {
    let steps = u64::from(lines.max(2).ilog2());
    (lines as u64)
        .saturating_mul(steps)
        .saturating_mul(keys as u64 - 1)
}

/// The written rows of a column.
fn col_of(a: &Array, c: usize) -> Vec<Value> {
    (0..a.rows).map(|r| a.get(r, c).clone()).collect()
}

fn blank(v: &[Value]) -> bool {
    v.iter().all(|v| matches!(v, Value::Empty))
}

fn from_rows(rows: Vec<Vec<Value>>, cols: usize) -> R<Value> {
    let n = rows.len();
    grid(n, cols, rows.into_iter().flatten().collect())
}

fn from_cols(cols: Vec<Vec<Value>>, rows: usize) -> R<Value> {
    let n = cols.len();
    let mut data = Vec::with_capacity(rows * n);
    for r in 0..rows {
        for col in &cols {
            data.push(col[r].clone());
        }
    }
    grid(rows, n, data)
}

/// The same for a result that hangs on the order: where Excel may see it in
/// another way that is noted.
pub fn sort_for(a: &Value, b: &Value) -> Ordering {
    let o = sort_cmp(a, b);
    order::check(a, b, o, Asked::First);
    o
}

/// Orders values for sorting: numbers, texts, booleans, errors by
/// their number, empty last.
pub fn sort_cmp(a: &Value, b: &Value) -> Ordering {
    let rank = |v: &Value| match v {
        Value::Num(_) => 0,
        Value::Text(_) => 1,
        Value::Bool(_) => 2,
        Value::Err(_) => 3,
        _ => 4,
    };
    match (a, b) {
        (Value::Err(a), Value::Err(b)) => a.code().cmp(&b.code()),
        _ => match rank(a).cmp(&rank(b)) {
            Ordering::Equal if rank(a) < 3 => compare(a, b),
            o => o,
        },
    }
}

pub fn opt_int(cx: &Cx, v: Option<&Value>, default: i64) -> R<i64> {
    match v {
        Some(Value::Empty) | None => Ok(default),
        Some(v) => cx.int_cut(v),
    }
}

fn opt_bool(cx: &Cx, v: Option<&Value>, default: bool) -> R<bool> {
    match v {
        Some(Value::Empty) | None => Ok(default),
        Some(v) => cx.boolean(v),
    }
}

pub fn lambda(v: &Value) -> R<Arc<Lambda>> {
    match v {
        Value::Lambda(l) => Ok(Arc::clone(l)),
        _ => Err(ErrKind::Value.into()),
    }
}

/// What stands in place of a function and is none, as far as it is a list:
/// Excel gives an error for each of its values.
fn no_functions(cx: &Cx, v: &Value) -> R<Option<Value>> {
    let (rows, cols) = match v {
        Value::Array(a) if a.data.iter().any(|v| matches!(v, Value::Lambda(_))) => return Ok(None),
        Value::Array(a) => (a.height(), a.cols),
        Value::Ref(r) => (r.range.rows() as usize, r.range.cols() as usize),
        _ => return Ok(None),
    };
    let cells = rows.saturating_mul(cols);
    if cells > MAX_ARRAY_CELLS {
        return Err(too_large());
    }
    cx.eng.tick(cells as u64)?;
    Ok(Some(
        Array::filled(rows, cols, Value::Err(ErrKind::Value)).or_single(),
    ))
}

/// The values of an argument one by one. Those of a range are handed on as
/// cells, so that a `LAMBDA` can ask where they stand.
struct Items {
    values: Option<Arc<Array>>,
    area: Option<AreaRef>,
    rows: usize,
    cols: usize,
}

impl Items {
    fn new(cx: &Cx, v: &Value) -> R<Self> {
        if let Value::Places(p) = v {
            return Ok(Self {
                rows: p.rows,
                cols: p.cols,
                values: Some(Arc::new(Array::new(p.rows, p.cols, p.data.clone()))),
                area: None,
            });
        }
        if let Value::Ref(area) = v {
            let (rows, cols) = (area.range.rows() as usize, area.range.cols() as usize);
            if rows.saturating_mul(cols) > MAX_ARRAY_CELLS {
                return Err(too_large());
            }
            // What fills these cells must be known before they are read.
            cx.eng.visit(*area, &mut |_, _, _| Ok(()))?;
            return Ok(Self {
                values: None,
                area: Some(*area),
                rows,
                cols,
            });
        }
        let values = cx.array(v)?;
        cx.hold(&values)?;
        Ok(Self {
            rows: values.rows,
            cols: values.cols,
            values: Some(values),
            area: None,
        })
    }

    fn len(&self) -> usize {
        self.rows * self.cols
    }

    fn at(&self, i: usize) -> Value {
        let (Some(AreaRef { sheet, range }), None) = (self.area, &self.values) else {
            return self
                .values
                .as_ref()
                .map_or(Value::Empty, |v| v.data[i].clone());
        };
        let (r, c) = (i / self.cols, i % self.cols);
        Value::Ref(AreaRef {
            sheet,
            range: Range::cell(CellRef::new(range.r1 + r as u32, range.c1 + c as u32)),
        })
    }
}

/// A single value from the result of a `LAMBDA`. Where it gives several, all
/// of what was to be made is an error; a function is one in its place only.
fn single(cx: &Cx, v: Value) -> R<Value> {
    match &v {
        Value::Array(a) if a.several() => Err(ErrKind::Calc.into()),
        Value::Ref(a) if a.range.area() > 1 => Err(ErrKind::Calc.into()),
        Value::Refs(_) => Err(ErrKind::Calc.into()),
        // Many functions that each hold arrays would be too much to keep.
        Value::Lambda(l)
            if l.scope
                .iter()
                .any(|(_, v)| matches!(v, Value::Array(_) | Value::Lambda(_))) =>
        {
            Err(super::open_question("for functions as results"))
        }
        Value::Lambda(_) => Ok(v),
        _ => cx.scalar(&v),
    }
}

fn take_drop(cx: &mut Cx, a: &[Value], take: bool) -> R<Value> {
    given(&a[..1])?;
    let (height, width) = super::lookup::dims(cx, &a[0])?;
    let pick = |n: Option<i64>, len: usize| -> R<(usize, usize)> {
        let Some(n) = n else {
            return Ok((0, len));
        };
        let k = (n.unsigned_abs() as usize).min(len);
        Ok(match (take, n >= 0) {
            (true, true) => (0, k),
            (true, false) => (len - k, len),
            (false, true) => (k, len),
            (false, false) => (0, len - k),
        })
    };
    let rows = match a.get(1) {
        Some(Value::Empty) | None => None,
        Some(v) => Some(cx.int_cut(v)?),
    };
    let cols = match a.get(2) {
        Some(Value::Empty) | None => None,
        Some(v) => Some(cx.int_cut(v)?),
    };
    if take && (rows == Some(0) || cols == Some(0)) {
        return Err(ErrKind::Calc.into());
    }
    let (r1, r2) = pick(rows, height as usize)?;
    let (c1, c2) = pick(cols, width as usize)?;
    if r1 == r2 || c1 == c2 {
        return Err(ErrKind::Calc.into());
    }
    if let Value::Ref(area) = &a[0] {
        // Cells stay cells, for who asks where they are.
        return Ok(super::lookup::sub_ref(
            *area,
            r1 as u32,
            c1 as u32,
            r2 as u32 - 1,
            c2 as u32 - 1,
        ));
    }
    Ok(cx.long(&a[0])?.part(r1..r2, c1..c2).into_value())
}

fn choose(cx: &mut Cx, a: &[Value], rows: bool) -> R<Value> {
    given(&a[..1])?;
    let arr = cx.long(&a[0])?;
    let len = if rows { arr.height() } else { arr.cols };
    let mut picks = Vec::new();
    for arg in &a[1..] {
        let idx = cx.array(arg)?;
        if idx.rows > 1 && idx.cols > 1 {
            return Err(ErrKind::Value.into());
        }
        if picks.len() + idx.data.len() > MAX_ARRAY_CELLS {
            return Err(too_large());
        }
        for v in &idx.data {
            let n = cx.int_cut(v)?;
            let i = if n > 0 { n - 1 } else { len as i64 + n };
            if n == 0 || i < 0 || i as usize >= len {
                return Err(ErrKind::Value.into());
            }
            picks.push(i as usize);
        }
    }
    if picks
        .len()
        .saturating_mul(if rows { arr.cols } else { arr.rows })
        > MAX_ARRAY_CELLS
    {
        return Err(too_large());
    }
    if rows {
        from_rows(picks.iter().map(|&r| row_of(&arr, r)).collect(), arr.cols)
    } else {
        let cols = picks.iter().map(|&c| col_of(&arr, c)).collect();
        from_cols(cols, arr.rows).map(|v| and_more(v, arr.more))
    }
}

fn stack(cx: &mut Cx, a: &[Value], horizontal: bool) -> R<Value> {
    given(a)?;
    let mut parts = Vec::new();
    for arg in a {
        for part in cx.layers(arg)? {
            cx.hold(&part)?;
            parts.push(part);
        }
    }
    if !horizontal {
        let before_last = parts.len().saturating_sub(1);
        let cells = parts[..before_last].iter().fold(0usize, |n, p| {
            n.saturating_add(p.height().saturating_mul(p.cols))
        });
        if cells > MAX_ARRAY_CELLS {
            return Err(too_large());
        }
        for p in &mut parts[..before_last] {
            *p = cx.whole(Arc::clone(p))?;
        }
    }
    // The last rows may go on.
    let mut more = match parts.last() {
        Some(p) if !horizontal => p.more,
        _ => 0,
    };
    let pad = Value::Err(ErrKind::NA);
    if horizontal {
        let height = parts.iter().map(|p| p.height()).max().unwrap_or(1);
        // Up to where they all repeat their last row or are over.
        let rows = parts
            .iter()
            .map(|p| match p.height() {
                h if h < height => h + 1,
                _ => p.rows,
            })
            .max()
            .unwrap_or(1);
        more = height - rows;
        let cols: usize = parts.iter().map(|p| p.cols).sum();
        if rows.saturating_mul(cols) > MAX_ARRAY_CELLS {
            return Err(too_large());
        }
        cx.eng.tick((rows * cols) as u64)?;
        let mut data = Vec::with_capacity(rows * cols);
        for r in 0..rows {
            for p in &parts {
                for c in 0..p.cols {
                    data.push(if r < p.height() {
                        p.far(r, c).clone()
                    } else {
                        pad.clone()
                    });
                }
            }
        }
        grid(rows, cols, data).map(|v| and_more(v, more))
    } else {
        let cols = parts.iter().map(|p| p.cols).max().unwrap_or(1);
        let rows: usize = parts.iter().map(|p| p.rows).sum();
        if rows + more > crate::addr::MAX_ROWS as usize {
            return Err(super::open_question("for more rows than a sheet has"));
        }
        if rows.saturating_mul(cols) > MAX_ARRAY_CELLS {
            return Err(too_large());
        }
        cx.eng.tick((rows * cols) as u64)?;
        let mut data = Vec::with_capacity(rows * cols);
        for p in &parts {
            for r in 0..p.rows {
                for c in 0..cols {
                    data.push(if c < p.cols {
                        p.get(r, c).clone()
                    } else {
                        pad.clone()
                    });
                }
            }
        }
        grid(rows, cols, data).map(|v| and_more(v, more))
    }
}

fn flatten(cx: &mut Cx, a: &[Value], to_col: bool) -> R<Value> {
    given(&a[..1])?;
    let ignore = opt_int(cx, a.get(1), 0)?;
    if !(0..=3).contains(&ignore) {
        return Err(ErrKind::Value.into());
    }
    let by_column = opt_bool(cx, a.get(2), false)?;
    let mut arr = match &a[0] {
        Value::Refs(areas) if areas.len() > 1 => {
            // One sheet after the other.
            if by_column {
                return Err(super::open_question("for several sheets by column"));
            }
            let all = stack(cx, &a[..1], false)?;
            cx.long(&all)?
        }
        v => cx.long(v)?,
    };
    // Rows of nothing at the end are passed over like any other.
    if !(matches!(ignore, 1 | 3) && blank(arr.last_row())) {
        arr = cx.whole(arr)?;
    }
    let mut out = Vec::with_capacity(arr.data.len());
    let mut push = |v: &Value| {
        let skip = match v {
            Value::Empty => ignore == 1 || ignore == 3,
            Value::Err(_) => ignore == 2 || ignore == 3,
            _ => false,
        };
        if !skip {
            out.push(v.clone());
        }
    };
    if by_column {
        for c in 0..arr.cols {
            for r in 0..arr.rows {
                push(arr.get(r, c));
            }
        }
    } else {
        arr.data.iter().for_each(&mut push);
    }
    let n = out.len();
    if to_col {
        grid(n, 1, out)
    } else {
        grid(1, n, out)
    }
}

fn wrap(cx: &mut Cx, a: &[Value], by_rows: bool) -> R<Value> {
    given(&a[..1])?;
    filled(cx, &a[..1])?;
    let arr = cx.array(&a[0])?;
    if arr.rows != 1 && arr.cols != 1 {
        return Err(ErrKind::Value.into());
    }
    let n = cx.int_cut(&a[1])?;
    if !(1..=0x7FFF_FFFF).contains(&n) {
        return Err(ErrKind::Num.into());
    }
    // One line that is not full is handed back as it is, not filled up.
    let n = (n as usize).min(arr.data.len());
    let pad = match a.get(2) {
        Some(Value::Empty) | None => Value::Err(ErrKind::NA),
        Some(v) => cx.scalar(v)?,
    };
    let lines = arr.data.len().div_ceil(n);
    let at = |line: usize, i: usize| {
        arr.data
            .get(line * n + i)
            .cloned()
            .unwrap_or_else(|| pad.clone())
    };
    let mut data = Vec::with_capacity(lines * n);
    if by_rows {
        for l in 0..lines {
            for i in 0..n {
                data.push(at(l, i));
            }
        }
        grid(lines, n, data)
    } else {
        for i in 0..n {
            for l in 0..lines {
                data.push(at(l, i));
            }
        }
        grid(n, lines, data)
    }
}

fn by_line(cx: &mut Cx, a: &[Value], rows: bool) -> R<Value> {
    given(&a[..1])?;
    let arr = cx.long(&a[0])?;
    if let Some(v) = no_functions(cx, &a[1])? {
        return Ok(v);
    }
    if let Value::Array(fs) = &a[1] {
        // With several functions Excel gives what each makes of the first
        // line, in the shape of the functions.
        if fs.height().saturating_mul(fs.cols) > 100 {
            return Err(Stop::Unknown(
                "Heseb calculates this with up to 100 functions".into(),
            ));
        }
        let line = if rows {
            Array::row(row_of(&arr, 0))
        } else {
            arr.part(0..arr.height(), 0..1)
        };
        let line = Value::Array(Arc::new(line));
        let mut data = Vec::with_capacity(fs.data.len());
        for f in &fs.data {
            cx.eng.tick(arr.data.len() as u64)?;
            let Value::Lambda(f) = f else {
                data.push(Value::Err(ErrKind::Value));
                continue;
            };
            let v = cx.apply_lambda(f, vec![line.clone()])?;
            data.push(match single(cx, v) {
                Err(Stop::Err(e)) => Value::Err(e),
                v => v?,
            });
        }
        return grid(fs.rows, fs.cols, data).map(|v| and_more(v, fs.more));
    }
    let f = lambda(&a[1])?;
    // Of a range each line is a range itself, for SUBTOTAL and ROW.
    let area = match &a[0] {
        Value::Ref(area) => Some(*area),
        _ => None,
    };
    let n = if rows { arr.height() } else { arr.cols };
    let mut out = Vec::with_capacity(n);
    // Rows that repeat the last one are one line handed on.
    let mut same: Option<Value> = None;
    for i in 0..n {
        let line = if let Some(line) = same.clone() {
            line
        } else if let Some(AreaRef { sheet, mut range }) = area {
            if rows {
                range.r1 += i as u32;
                range.r2 = range.r1;
            } else {
                range.c1 += i as u32;
                range.c2 = range.c1;
            }
            Value::Ref(AreaRef { sheet, range })
        } else if rows {
            cx.eng.tick(arr.cols as u64 / 4)?;
            let line = Value::Array(Arc::new(Array::row(row_of(&arr, i))));
            if i + 1 >= arr.rows {
                same = Some(line.clone());
            }
            line
        } else {
            Value::Array(Arc::new(arr.part(0..arr.height(), i..i + 1)))
        };
        let v = cx.apply_lambda(&f, vec![line])?;
        out.push(single(cx, v)?);
    }
    if rows {
        grid(n, 1, out)
    } else {
        grid(1, n, out)
    }
}

/// Where one of these arguments is an array of one value instead of a value,
/// Excel gives the first value of the result only.
fn corner(cx: &mut Cx, a: &[Value], flags: &[usize]) -> R<Option<Value>> {
    let single = |v: &Value| matches!(v, Value::Array(a) if !a.several());
    if !flags.iter().any(|i| a.get(*i).is_some_and(single)) {
        return Ok(None);
    }
    let mut plain = a.to_vec();
    for i in flags {
        if plain.get(*i).is_some_and(single) {
            plain[*i] = cx.first(&plain[*i])?;
        }
    }
    let name = match flags {
        [3] => "SORT",
        [1, 2] => "UNIQUE",
        _ => "SORTBY",
    };
    let all = cx.call_function(name, &plain)?;
    cx.first(&all).map(Some)
}

pub const FUNCS: &[FuncDef] = &[
    func_a("TRANSPOSE", 1, 1, NONE, |cx, a| {
        if !matches!(&a[0], Value::Array(_)) && super::lookup::dims(cx, &a[0])? == (1.0, 1.0) {
            return cx.scalar(&a[0]);
        }
        let arr = cx.array(&a[0])?;
        cx.eng.tick(arr.data.len() as u64)?;
        let mut data = Vec::with_capacity(arr.data.len());
        for c in 0..arr.cols {
            for r in 0..arr.rows {
                data.push(arr.get(r, c).clone());
            }
        }
        grid(arr.cols, arr.rows, data)
    }),
    func_a("FILTER", 2, 3, NONE, |cx, a| {
        given(&a[..1])?;
        let (arr, keep) = (cx.long(&a[0])?, cx.long(&a[1])?);
        let by_rows = keep.height() == arr.height() && keep.cols == 1;
        let by_cols = keep.cols == arr.cols && keep.height() == 1;
        if !by_rows && !by_cols {
            return Err(ErrKind::Value.into());
        }
        cx.eng.tick(arr.data.len() as u64)?;
        let mut flags = Vec::with_capacity(keep.data.len());
        for v in &keep.data {
            flags.push(to_bool(v)?);
        }
        let empty = || match a.get(2) {
            Some(v) => Ok(v.clone()),
            None => Err(ErrKind::Calc.into()),
        };
        if by_rows {
            let written = arr.rows.max(keep.rows);
            let last = flags.len() - 1;
            let kept = flags.iter().filter(|f| **f).count()
                + if flags[last] {
                    written - flags.len()
                } else {
                    0
                };
            let cells = kept.saturating_mul(arr.cols);
            if cells > MAX_ARRAY_CELLS.max(arr.data.len()) {
                return Err(too_large());
            }
            cx.eng.tick(cells as u64)?;
            let rows: Vec<Vec<Value>> = (0..written)
                .filter(|r| flags[(*r).min(last)])
                .map(|r| row_of(&arr, r))
                .collect();
            if rows.is_empty() {
                return empty();
            }
            let more = if flags[last] {
                arr.height() - written
            } else {
                0
            };
            from_rows(rows, arr.cols).map(|v| and_more(v, more))
        } else {
            let cols: Vec<Vec<Value>> = (0..arr.cols)
                .filter(|c| flags[*c])
                .map(|c| col_of(&arr, c))
                .collect();
            if cols.is_empty() {
                return empty();
            }
            from_cols(cols, arr.rows).map(|v| and_more(v, arr.more))
        }
    }),
    func_a("SORT", 1, 4, NONE, |cx, a| {
        if let Some(one) = corner(cx, a, &[3])? {
            return Ok(one);
        }
        let mut arr = cx.long(&a[0])?;
        // Both may be lists, to sort by several lines.
        let list = |v: Option<&Value>| -> R<Vec<i64>> {
            match v {
                Some(Value::Empty) | None => Ok(vec![1]),
                Some(v) => cx.array(v)?.data.iter().map(|v| cx.int(v)).collect(),
            }
        };
        let (index, order) = (list(a.get(1))?, list(a.get(2))?);
        let by_col = opt_bool(cx, a.get(3), false)?;
        let width = if by_col { arr.height() } else { arr.cols };
        // Excel takes no more keys than there are columns.
        if index.len() > width
            || index.iter().any(|i| *i < 1 || *i as usize > width)
            || order.iter().any(|o| !matches!(o, 1 | -1))
        {
            return Err(ErrKind::Value.into());
        }
        if order.len() != 1 && order.len() != index.len() {
            return Err(ErrKind::Value.into());
        }
        // A line counts where it is named first.
        let mut seen = HashSet::new();
        let (index, order): (Vec<i64>, Vec<i64>) = index
            .iter()
            .zip(order.iter().cycle())
            .filter(|(i, _)| seen.insert(**i))
            .map(|(i, o)| (*i, *o))
            .unzip();
        // Rows with nothing to sort by come last, as they stand.
        let stays = |i: &i64| matches!(arr.last_row()[*i as usize - 1], Value::Empty);
        if !by_col && arr.more > 0 && !index.iter().all(stays) {
            arr = cx.whole(arr)?;
        }
        cx.eng.tick(arr.data.len() as u64 * 2)?;
        cx.eng.tick(compared(
            if by_col { arr.cols } else { arr.rows },
            index.len(),
        ))?;
        let line = |i: i64| {
            let i = i as usize - 1;
            if by_col { i.min(arr.rows - 1) } else { i }
        };
        for i in &index {
            let k = line(*i);
            cx.eng.tick(if by_col {
                sort_cost((0..arr.cols).map(|c| arr.get(k, c)))
            } else {
                sort_cost((0..arr.rows).map(|r| arr.get(r, k)))
            })?;
        }
        let one = |x: &Value, y: &Value, order: i64| {
            let o = sort_for(x, y);
            if order == -1 && !matches!(x, Value::Empty) && !matches!(y, Value::Empty) {
                o.reverse()
            } else {
                o
            }
        };
        let cmp = |x: &Vec<Value>, y: &Vec<Value>| {
            index
                .iter()
                .zip(&order)
                .map(|(i, order)| one(&x[line(*i)], &y[line(*i)], *order))
                .find(|o| *o != Ordering::Equal)
                .unwrap_or(Ordering::Equal)
        };
        if by_col {
            let mut cols: Vec<Vec<Value>> = (0..arr.cols).map(|c| col_of(&arr, c)).collect();
            cols.sort_by(cmp);
            from_cols(cols, arr.rows).map(|v| and_more(v, arr.more))
        } else {
            let mut rows: Vec<Vec<Value>> = (0..arr.rows).map(|r| row_of(&arr, r)).collect();
            rows.sort_by(cmp);
            from_rows(rows, arr.cols).map(|v| and_more(v, arr.more))
        }
    }),
    func_a("SORTBY", 2, MANY, NONE, |cx, a| {
        let orders: Vec<usize> = (2..a.len()).step_by(2).collect();
        if let Some(one) = corner(cx, a, &orders)? {
            return Ok(one);
        }
        let mut arr = cx.long(&a[0])?;
        let mut keys = Vec::new();
        let mut i = 1;
        while i < a.len() {
            let key = cx.long(&a[i])?;
            cx.hold(&key)?;
            let order = match a.get(i + 1) {
                Some(Value::Empty) | None => 1,
                Some(v) => cx.int(v)?,
            };
            if !matches!(order, 1 | -1) {
                return Err(ErrKind::Value.into());
            }
            keys.push((key, order));
            i += 2;
        }
        let by_rows = keys
            .iter()
            .all(|(k, _)| k.cols == 1 && k.height() == arr.height());
        let by_cols = keys
            .iter()
            .all(|(k, _)| k.height() == 1 && k.cols == arr.cols);
        if !by_rows && !by_cols {
            return Err(ErrKind::Value.into());
        }
        if by_rows {
            // Rows with nothing to sort by come last, as they stand.
            if keys.iter().all(|(k, _)| k.more > 0 && blank(k.last_row())) {
                let all = keys.iter().map(|(k, _)| k.rows).chain([arr.rows]);
                let rows = all.max().unwrap_or(1);
                arr = cx.stretch(&arr, rows)?;
                cx.room(rows.saturating_mul(keys.len()))?;
                for (k, _) in &mut keys {
                    *k = cx.stretch(k, rows)?;
                }
            } else {
                arr = cx.whole(arr)?;
                cx.room(arr.rows.saturating_mul(keys.len()))?;
                for (k, _) in &mut keys {
                    *k = cx.whole(Arc::clone(k))?;
                }
            }
        }
        let n = if by_rows { arr.rows } else { arr.cols };
        cx.eng.tick(arr.data.len() as u64 * 2)?;
        cx.eng.tick(compared(n, keys.len()))?;
        for (k, _) in &keys {
            cx.eng.tick(sort_cost(k.data.iter()))?;
        }
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by(|&x, &y| {
            for (k, dir) in &keys {
                let o = sort_for(&k.data[x], &k.data[y]);
                let empty = blank(&k.data[x..=x]) || blank(&k.data[y..=y]);
                let o = if *dir == -1 && !empty { o.reverse() } else { o };
                if o != Ordering::Equal {
                    return o;
                }
            }
            Ordering::Equal
        });
        if by_rows {
            from_rows(order.iter().map(|&r| row_of(&arr, r)).collect(), arr.cols)
        } else {
            from_cols(order.iter().map(|&c| col_of(&arr, c)).collect(), arr.rows)
        }
        .map(|v| and_more(v, arr.more))
    }),
    func_a("UNIQUE", 1, 3, NONE, |cx, a| {
        if let Some(one) = corner(cx, a, &[1, 2])? {
            return Ok(one);
        }
        let arr = cx.long(&a[0])?;
        let by_col = opt_bool(cx, a.get(1), false)?;
        let once = opt_bool(cx, a.get(2), false)?;
        let lines: Vec<Vec<Value>> = if by_col {
            (0..arr.cols).map(|c| col_of(&arr, c)).collect()
        } else {
            // Of rows that are the same two say as much as all.
            (0..arr.rows + arr.more.min(1))
                .map(|r| row_of(&arr, r))
                .collect()
        };
        // Sort the indexes so that equal lines are neighbours, then keep the
        // first of each run in its original place.
        let line_cmp = |x: &Vec<Value>, y: &Vec<Value>| {
            for (p, q) in x.iter().zip(y) {
                let o = sort_cmp(p, q);
                if o != Ordering::Equal {
                    return o;
                }
            }
            Ordering::Equal
        };
        cx.eng
            .tick(arr.data.len() as u64 * 2 + sort_cost(arr.data.iter()))?;
        order::check_list(arr.data.iter());
        let mut idx: Vec<usize> = (0..lines.len()).collect();
        idx.sort_by(|&x, &y| line_cmp(&lines[x], &lines[y]).then(x.cmp(&y)));
        let mut keep = vec![false; lines.len()];
        let mut i = 0;
        while i < idx.len() {
            let mut j = i + 1;
            while j < idx.len() && line_cmp(&lines[idx[i]], &lines[idx[j]]) == Ordering::Equal {
                j += 1;
            }
            if !once || j - i == 1 {
                keep[idx[i]] = true;
            }
            i = j;
        }
        let kept: Vec<Vec<Value>> = lines
            .into_iter()
            .zip(keep)
            .filter(|(_, k)| *k)
            .map(|(l, _)| l)
            .collect();
        if kept.is_empty() {
            return Err(ErrKind::Calc.into());
        }
        if by_col {
            from_cols(kept, arr.rows).map(|v| and_more(v, arr.more))
        } else {
            from_rows(kept, arr.cols)
        }
    }),
    func_a("HSTACK", 1, MANY, NONE, |cx, a| stack(cx, a, true)),
    func_a("VSTACK", 1, MANY, NONE, |cx, a| stack(cx, a, false)),
    func_a("TAKE", 2, 3, 0b110, |cx, a| take_drop(cx, a, true)),
    func_a("DROP", 2, 3, 0b110, |cx, a| take_drop(cx, a, false)),
    func_a("CHOOSEROWS", 2, MANY, NONE, |cx, a| choose(cx, a, true)),
    func_a("CHOOSECOLS", 2, MANY, NONE, |cx, a| choose(cx, a, false)),
    func_a("TOCOL", 1, 3, 0b110, |cx, a| flatten(cx, a, true)),
    func_a("TOROW", 1, 3, 0b110, |cx, a| flatten(cx, a, false)),
    FuncDef {
        array: true,
        ..func_e("WRAPROWS", 2, 3, 0b110, |cx, a| wrap(cx, a, true))
    },
    FuncDef {
        array: true,
        ..func_e("WRAPCOLS", 2, 3, 0b110, |cx, a| wrap(cx, a, false))
    },
    func_a("EXPAND", 2, 4, 0b0110, |cx, a| {
        if let Value::Err(e) = &a[0] {
            return Err((*e).into());
        }
        if matches!(a.get(3), Some(Value::Array(_))) {
            return Err(ErrKind::Value.into());
        }
        let arr = cx.array(&a[0])?;
        let rows = opt_int(cx, a.get(1), arr.rows as i64)?;
        let cols = opt_int(cx, a.get(2), arr.cols as i64)?;
        let pad = match a.get(3) {
            Some(v) => cx.scalar(v)?,
            None => Value::Err(ErrKind::NA),
        };
        if rows < arr.rows as i64 || cols < arr.cols as i64 {
            return Err(ErrKind::Value.into());
        }
        if (rows as u64).saturating_mul(cols as u64) > MAX_ARRAY_CELLS as u64 {
            return Err(too_large());
        }
        let (rows, cols) = (rows as usize, cols as usize);
        cx.eng.tick((rows * cols) as u64)?;
        let mut data = Vec::with_capacity(rows * cols);
        for r in 0..rows {
            for c in 0..cols {
                data.push(if r < arr.rows && c < arr.cols {
                    arr.get(r, c).clone()
                } else {
                    pad.clone()
                });
            }
        }
        grid(rows, cols, data)
    }),
    func_a("MAP", 2, MANY, NONE, |cx, a| {
        let last = a.len() - 1;
        let f = lambda(&a[last])?;
        given(&a[..1])?;
        // Only the first list may be a single value.
        if a[1..last]
            .iter()
            .any(|v| !matches!(v, Value::Array(_) | Value::Ref(_) | Value::Places(_)))
        {
            return Err(ErrKind::Value.into());
        }
        let mut arrays = Vec::new();
        for arg in &a[..last] {
            arrays.push(Items::new(cx, arg)?);
        }
        let rows = arrays.iter().map(|x| x.rows).max().unwrap_or(1);
        let cols = arrays.iter().map(|x| x.cols).max().unwrap_or(1);
        if rows.saturating_mul(cols) > MAX_ARRAY_CELLS {
            return Err(too_large());
        }
        cx.eng.tick((rows * cols) as u64)?;
        let mut data = Vec::with_capacity(rows * cols);
        for (r, c) in (0..rows).flat_map(|r| (0..cols).map(move |c| (r, c))) {
            // Where one of the lists is over, there is nothing to ask.
            if arrays.iter().any(|x| r >= x.rows || c >= x.cols) {
                data.push(Value::Err(ErrKind::NA));
                continue;
            }
            let each = arrays.iter().map(|x| x.at(r * x.cols + c)).collect();
            let v = cx.apply_lambda(&f, each)?;
            data.push(single(cx, v)?);
        }
        grid(rows, cols, data)
    }),
    func("REDUCE", 3, 3, NONE, |cx, a| {
        given(&a[1..2])?;
        if let Some(v) = no_functions(cx, &a[2])? {
            return Ok(v);
        }
        let items = Items::new(cx, &a[1])?;
        let f = lambda(&a[2])?;
        // Without a start the first value is it.
        let (mut acc, from) = match &a[0] {
            Value::Empty => (cx.deref(items.at(0))?, 1),
            v => (v.clone(), 0),
        };
        for i in from..items.len() {
            acc = cx.apply_lambda(&f, vec![acc, items.at(i)])?;
        }
        Ok(acc)
    }),
    func_a("SCAN", 3, 3, NONE, |cx, a| {
        given(&a[1..2])?;
        if let Some(v) = no_functions(cx, &a[2])? {
            return Ok(v);
        }
        let items = Items::new(cx, &a[1])?;
        let f = lambda(&a[2])?;
        let mut data = Vec::with_capacity(items.len());
        // Without a start the first value is it.
        let mut acc = match &a[0] {
            Value::Empty => {
                let first = cx.deref(items.at(0))?;
                data.push(first.clone());
                first
            }
            v => v.clone(),
        };
        for i in data.len()..items.len() {
            let next = cx.apply_lambda(&f, vec![acc, items.at(i)])?;
            acc = single(cx, next)?;
            data.push(acc.clone());
        }
        grid(items.rows, items.cols, data)
    }),
    func_a("BYROW", 2, 2, NONE, |cx, a| by_line(cx, a, true)),
    func_a("BYCOL", 2, 2, NONE, |cx, a| by_line(cx, a, false)),
    func_a("MAKEARRAY", 3, 3, 0b011, |cx, a| {
        let (rows, cols) = (cx.num(&a[0])?, cx.num(&a[1])?);
        if rows.fract() != 0.0 || cols.fract() != 0.0 {
            return Err(ErrKind::Value.into());
        }
        let (rows, cols) = (cx.int(&a[0])?, cx.int(&a[1])?);
        let f = lambda(&a[2])?;
        if rows < 1 || cols < 1 {
            return Err(ErrKind::Value.into());
        }
        if (rows as u64).saturating_mul(cols as u64) > MAX_ARRAY_CELLS as u64 {
            return Err(too_large());
        }
        let (rows, cols) = (rows as usize, cols as usize);
        let mut data = Vec::with_capacity(rows * cols);
        for r in 0..rows {
            for c in 0..cols {
                let v = cx.apply_lambda(
                    &f,
                    vec![Value::Num(r as f64 + 1.0), Value::Num(c as f64 + 1.0)],
                )?;
                data.push(single(cx, v)?);
            }
        }
        grid(rows, cols, data)
    }),
];
