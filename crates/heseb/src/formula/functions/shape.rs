//! Functions that build, cut and reorder arrays, and those that take a
//! `LAMBDA`.

use std::cmp::Ordering;
use std::sync::Arc;

use super::{FuncDef, MANY, NONE, func, func_a};
use crate::addr::{CellRef, Range};
use crate::formula::ast::ErrKind;
use crate::formula::engine::{MAX_ARRAY_CELLS, R, Stop};
use crate::formula::eval::{Cx, to_bool};
use crate::formula::value::{AreaRef, Array, Lambda, Value, compare, sort_cost};

fn grid(rows: usize, cols: usize, data: Vec<Value>) -> R<Value> {
    if rows == 0 || cols == 0 {
        return Err(ErrKind::Calc.into());
    }
    Ok(Array { rows, cols, data }.into_value())
}

fn too_large() -> Stop {
    Stop::Unknown("the array is larger than Heseb calculates with".into())
}

fn row_of(a: &Array, r: usize) -> Vec<Value> {
    (0..a.cols).map(|c| a.get(r, c).clone()).collect()
}

fn col_of(a: &Array, c: usize) -> Vec<Value> {
    (0..a.rows).map(|r| a.get(r, c).clone()).collect()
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

/// Orders values for sorting: numbers, texts, booleans, errors, empty last.
pub fn sort_cmp(a: &Value, b: &Value) -> Ordering {
    let rank = |v: &Value| match v {
        Value::Num(_) => 0,
        Value::Text(_) => 1,
        Value::Bool(_) => 2,
        Value::Err(_) => 3,
        _ => 4,
    };
    match rank(a).cmp(&rank(b)) {
        Ordering::Equal if rank(a) < 3 => compare(a, b),
        o => o,
    }
}

pub fn opt_int(cx: &Cx, v: Option<&Value>, default: i64) -> R<i64> {
    match v {
        Some(Value::Empty) | None => Ok(default),
        Some(v) => cx.int(v),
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
        Value::Err(e) => Err((*e).into()),
        _ => Err(ErrKind::Value.into()),
    }
}

/// The values of an argument one by one. Those of a range are handed on as
/// cells, so that a `LAMBDA` can ask where they stand.
struct Items {
    values: Arc<Array>,
    area: Option<AreaRef>,
}

impl Items {
    fn new(cx: &Cx, v: &Value) -> R<Self> {
        Ok(Self {
            values: cx.array(v)?,
            area: match v {
                Value::Ref(area) => Some(*area),
                _ => None,
            },
        })
    }

    fn len(&self) -> usize {
        self.values.data.len()
    }

    fn at(&self, i: usize) -> Value {
        let Some(AreaRef { sheet, range }) = self.area else {
            return self.values.data[i].clone();
        };
        let (r, c) = (i / self.values.cols, i % self.values.cols);
        Value::Ref(AreaRef {
            sheet,
            range: Range::cell(CellRef::new(range.r1 + r as u32, range.c1 + c as u32)),
        })
    }
}

/// A single value from the result of a `LAMBDA`.
pub fn single(cx: &Cx, v: Value) -> R<Value> {
    match &v {
        Value::Array(a) if a.data.len() > 1 => Ok(Value::Err(ErrKind::Calc)),
        _ => cx.scalar(&v),
    }
}

fn take_drop(cx: &mut Cx, a: &[Value], take: bool) -> R<Value> {
    let arr = cx.array(&a[0])?;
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
        Some(v) => Some(cx.int(v)?),
    };
    let cols = match a.get(2) {
        Some(Value::Empty) | None => None,
        Some(v) => Some(cx.int(v)?),
    };
    if take && (rows == Some(0) || cols == Some(0)) {
        return Err(ErrKind::Calc.into());
    }
    let (r1, r2) = pick(rows, arr.rows)?;
    let (c1, c2) = pick(cols, arr.cols)?;
    let mut data = Vec::new();
    for r in r1..r2 {
        for c in c1..c2 {
            data.push(arr.get(r, c).clone());
        }
    }
    grid(r2 - r1, c2 - c1, data)
}

fn choose(cx: &mut Cx, a: &[Value], rows: bool) -> R<Value> {
    let arr = cx.array(&a[0])?;
    let len = if rows { arr.rows } else { arr.cols };
    let mut picks = Vec::new();
    for arg in &a[1..] {
        let idx = cx.array(arg)?;
        for v in &idx.data {
            let n = cx.int(v)?;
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
        from_cols(picks.iter().map(|&c| col_of(&arr, c)).collect(), arr.rows)
    }
}

fn stack(cx: &mut Cx, a: &[Value], horizontal: bool) -> R<Value> {
    let mut parts = Vec::new();
    for arg in a {
        parts.push(cx.array(arg)?);
    }
    let pad = Value::Err(ErrKind::NA);
    if horizontal {
        let rows = parts.iter().map(|p| p.rows).max().unwrap_or(1);
        let cols: usize = parts.iter().map(|p| p.cols).sum();
        if rows.saturating_mul(cols) > MAX_ARRAY_CELLS {
            return Err(too_large());
        }
        cx.eng.tick((rows * cols) as u64)?;
        let mut data = Vec::with_capacity(rows * cols);
        for r in 0..rows {
            for p in &parts {
                for c in 0..p.cols {
                    data.push(if r < p.rows || p.rows == 1 && p.cols == 1 {
                        p.get(r.min(p.rows - 1), c).clone()
                    } else {
                        pad.clone()
                    });
                }
            }
        }
        grid(rows, cols, data)
    } else {
        let cols = parts.iter().map(|p| p.cols).max().unwrap_or(1);
        let rows: usize = parts.iter().map(|p| p.rows).sum();
        if rows.saturating_mul(cols) > MAX_ARRAY_CELLS {
            return Err(too_large());
        }
        cx.eng.tick((rows * cols) as u64)?;
        let mut data = Vec::with_capacity(rows * cols);
        for p in &parts {
            for r in 0..p.rows {
                for c in 0..cols {
                    data.push(if c < p.cols || p.rows == 1 && p.cols == 1 {
                        p.get(r, c.min(p.cols - 1)).clone()
                    } else {
                        pad.clone()
                    });
                }
            }
        }
        grid(rows, cols, data)
    }
}

fn flatten(cx: &mut Cx, a: &[Value], to_col: bool) -> R<Value> {
    let arr = cx.array(&a[0])?;
    let ignore = opt_int(cx, a.get(1), 0)?;
    let by_column = opt_bool(cx, a.get(2), false)?;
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
    let arr = cx.array(&a[0])?;
    if arr.rows != 1 && arr.cols != 1 {
        return Err(ErrKind::Value.into());
    }
    let n = cx.int(&a[1])?;
    if n < 1 {
        return Err(ErrKind::Num.into());
    }
    // One line that is not full is handed back as it is, not filled up.
    let n = (n as usize).min(arr.data.len());
    let pad = match a.get(2) {
        Some(v) => cx.scalar(v)?,
        None => Value::Err(ErrKind::NA),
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
    let arr = cx.array(&a[0])?;
    if let Value::Array(fs) = &a[1] {
        // With several functions Excel gives what each makes of the first
        // line, in the shape of the functions.
        if fs.data.len() > 100 {
            return Err(Stop::Unknown(
                "Heseb calculates this with up to 100 functions".into(),
            ));
        }
        let line = if rows {
            Array::row(row_of(&arr, 0))
        } else {
            Array::column(col_of(&arr, 0))
        };
        let line = Value::Array(Arc::new(line));
        let mut data = Vec::with_capacity(fs.data.len());
        for f in &fs.data {
            cx.eng.tick(arr.data.len() as u64)?;
            let v = {
                let f = lambda(f)?;
                cx.apply_lambda(&f, vec![line.clone()])?
            };
            data.push(single(cx, v)?);
        }
        return grid(fs.rows, fs.cols, data);
    }
    let f = lambda(&a[1])?;
    // Of a range each line is a range itself, for SUBTOTAL and ROW.
    let area = match &a[0] {
        Value::Ref(area) => Some(*area),
        _ => None,
    };
    let n = if rows { arr.rows } else { arr.cols };
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let line = if let Some(AreaRef { sheet, mut range }) = area {
            if rows {
                range.r1 += i as u32;
                range.r2 = range.r1;
            } else {
                range.c1 += i as u32;
                range.c2 = range.c1;
            }
            Value::Ref(AreaRef { sheet, range })
        } else if rows {
            Value::Array(Arc::new(Array::row(row_of(&arr, i))))
        } else {
            Value::Array(Arc::new(Array::column(col_of(&arr, i))))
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

pub const FUNCS: &[FuncDef] = &[
    func_a("TRANSPOSE", 1, 1, NONE, |cx, a| {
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
        let arr = cx.array(&a[0])?;
        let keep = cx.array(&a[1])?;
        let by_rows = keep.rows == arr.rows && keep.cols == 1;
        let by_cols = keep.cols == arr.cols && keep.rows == 1;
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
            let rows: Vec<Vec<Value>> = (0..arr.rows)
                .filter(|r| flags[*r])
                .map(|r| row_of(&arr, r))
                .collect();
            if rows.is_empty() {
                return empty();
            }
            from_rows(rows, arr.cols)
        } else {
            let cols: Vec<Vec<Value>> = (0..arr.cols)
                .filter(|c| flags[*c])
                .map(|c| col_of(&arr, c))
                .collect();
            if cols.is_empty() {
                return empty();
            }
            from_cols(cols, arr.rows)
        }
    }),
    func_a("SORT", 1, 4, NONE, |cx, a| {
        let arr = cx.array(&a[0])?;
        // Both may be lists, to sort by several lines.
        let list = |v: Option<&Value>| -> R<Vec<i64>> {
            match v {
                Some(Value::Empty) | None => Ok(vec![1]),
                Some(v) => cx.array(v)?.data.iter().map(|v| cx.int(v)).collect(),
            }
        };
        let (index, order) = (list(a.get(1))?, list(a.get(2))?);
        let by_col = opt_bool(cx, a.get(3), false)?;
        let width = if by_col { arr.rows } else { arr.cols };
        if index.iter().any(|i| *i < 1 || *i as usize > width)
            || order.iter().any(|o| !matches!(o, 1 | -1))
        {
            return Err(ErrKind::Value.into());
        }
        if order.len() != 1 && order.len() != index.len() {
            return Err(super::open_question(
                "for more or fewer directions than lines",
            ));
        }
        cx.eng.tick(arr.data.len() as u64 * 2)?;
        for i in &index {
            let k = *i as usize - 1;
            cx.eng.tick(if by_col {
                sort_cost((0..arr.cols).map(|c| arr.get(k, c)))
            } else {
                sort_cost((0..arr.rows).map(|r| arr.get(r, k)))
            })?;
        }
        let one = |x: &Value, y: &Value, order: i64| {
            let o = sort_cmp(x, y);
            if order == -1 && !matches!(x, Value::Empty) && !matches!(y, Value::Empty) {
                o.reverse()
            } else {
                o
            }
        };
        let cmp = |x: &Vec<Value>, y: &Vec<Value>| {
            index
                .iter()
                .zip(order.iter().cycle())
                .map(|(i, order)| one(&x[*i as usize - 1], &y[*i as usize - 1], *order))
                .find(|o| *o != Ordering::Equal)
                .unwrap_or(Ordering::Equal)
        };
        if by_col {
            let mut cols: Vec<Vec<Value>> = (0..arr.cols).map(|c| col_of(&arr, c)).collect();
            cols.sort_by(cmp);
            from_cols(cols, arr.rows)
        } else {
            let mut rows: Vec<Vec<Value>> = (0..arr.rows).map(|r| row_of(&arr, r)).collect();
            rows.sort_by(cmp);
            from_rows(rows, arr.cols)
        }
    }),
    func_a("SORTBY", 2, MANY, NONE, |cx, a| {
        let arr = cx.array(&a[0])?;
        let mut keys = Vec::new();
        let mut i = 1;
        while i < a.len() {
            let key = cx.array(&a[i])?;
            let order = opt_int(cx, a.get(i + 1), 1)?;
            if !matches!(order, 1 | -1) {
                return Err(ErrKind::Value.into());
            }
            keys.push((key, order));
            i += 2;
        }
        let by_rows = keys.iter().all(|(k, _)| k.cols == 1 && k.rows == arr.rows);
        let by_cols = keys.iter().all(|(k, _)| k.rows == 1 && k.cols == arr.cols);
        if !by_rows && !by_cols {
            return Err(ErrKind::Value.into());
        }
        let n = if by_rows { arr.rows } else { arr.cols };
        cx.eng.tick(arr.data.len() as u64 * 2)?;
        for (k, _) in &keys {
            cx.eng.tick(sort_cost(k.data.iter()))?;
        }
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by(|&x, &y| {
            for (k, dir) in &keys {
                let o = sort_cmp(&k.data[x], &k.data[y]);
                let o = if *dir == -1 { o.reverse() } else { o };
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
    }),
    func_a("UNIQUE", 1, 3, NONE, |cx, a| {
        let arr = cx.array(&a[0])?;
        let by_col = opt_bool(cx, a.get(1), false)?;
        let once = opt_bool(cx, a.get(2), false)?;
        let lines: Vec<Vec<Value>> = if by_col {
            (0..arr.cols).map(|c| col_of(&arr, c)).collect()
        } else {
            (0..arr.rows).map(|r| row_of(&arr, r)).collect()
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
            from_cols(kept, arr.rows)
        } else {
            from_rows(kept, arr.cols)
        }
    }),
    func_a("HSTACK", 1, MANY, NONE, |cx, a| stack(cx, a, true)),
    func_a("VSTACK", 1, MANY, NONE, |cx, a| stack(cx, a, false)),
    func_a("TAKE", 2, 3, NONE, |cx, a| take_drop(cx, a, true)),
    func_a("DROP", 2, 3, NONE, |cx, a| take_drop(cx, a, false)),
    func_a("CHOOSEROWS", 2, MANY, NONE, |cx, a| choose(cx, a, true)),
    func_a("CHOOSECOLS", 2, MANY, NONE, |cx, a| choose(cx, a, false)),
    func_a("TOCOL", 1, 3, NONE, |cx, a| flatten(cx, a, true)),
    func_a("TOROW", 1, 3, NONE, |cx, a| flatten(cx, a, false)),
    func_a("WRAPROWS", 2, 3, NONE, |cx, a| wrap(cx, a, true)),
    func_a("WRAPCOLS", 2, 3, NONE, |cx, a| wrap(cx, a, false)),
    func_a("EXPAND", 2, 4, NONE, |cx, a| {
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
        let f = lambda(&a[a.len() - 1])?;
        let mut arrays = Vec::new();
        for arg in &a[..a.len() - 1] {
            arrays.push(Items::new(cx, arg)?);
        }
        let (rows, cols) = (arrays[0].values.rows, arrays[0].values.cols);
        if arrays
            .iter()
            .any(|x| x.values.rows != rows || x.values.cols != cols)
        {
            return Err(ErrKind::Value.into());
        }
        let mut data = Vec::with_capacity(rows * cols);
        for i in 0..rows * cols {
            let v = cx.apply_lambda(&f, arrays.iter().map(|x| x.at(i)).collect())?;
            data.push(single(cx, v)?);
        }
        grid(rows, cols, data)
    }),
    func("REDUCE", 3, 3, NONE, |cx, a| {
        let items = Items::new(cx, &a[1])?;
        let f = lambda(&a[2])?;
        let mut acc = a[0].clone();
        for i in 0..items.len() {
            acc = cx.apply_lambda(&f, vec![acc, items.at(i)])?;
        }
        Ok(acc)
    }),
    func_a("SCAN", 3, 3, NONE, |cx, a| {
        let items = Items::new(cx, &a[1])?;
        let f = lambda(&a[2])?;
        let mut acc = a[0].clone();
        let mut data = Vec::with_capacity(items.len());
        for i in 0..items.len() {
            let next = cx.apply_lambda(&f, vec![acc, items.at(i)])?;
            acc = single(cx, next)?;
            data.push(acc.clone());
        }
        grid(items.values.rows, items.values.cols, data)
    }),
    func_a("BYROW", 2, 2, NONE, |cx, a| by_line(cx, a, true)),
    func_a("BYCOL", 2, 2, NONE, |cx, a| by_line(cx, a, false)),
    func_a("MAKEARRAY", 3, 3, NONE, |cx, a| {
        let rows = cx.int(&a[0])?;
        let cols = cx.int(&a[1])?;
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
