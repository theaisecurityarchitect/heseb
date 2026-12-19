//! `GROUPBY` and `PIVOTBY`: the plain cases, with one function. What Microsoft
//! does not say, and what is only known from pictures of rarer layouts, is left
//! to Excel.

use std::cmp::Ordering;
use std::sync::Arc;

use super::shape::{lambda, opt_int, single, sort_cmp};
use super::{FuncDef, NONE, func_a, open_question};
use crate::formula::ast::{ErrKind, Expr};
use crate::formula::engine::{MAX_ARRAY_CELLS, R, Stop};
use crate::formula::eval::{Cx, to_bool};
use crate::formula::value::{Array, Lambda, Value, compare, sort_cost};

/// Whether an optional argument says nothing.
fn missing(v: Option<&Value>) -> bool {
    matches!(v, None | Some(Value::Empty))
}

/// Where the totals stand.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Totals {
    None,
    First,
    Last,
}

fn totals(cx: &Cx, v: Option<&Value>, levels: usize) -> R<Totals> {
    let depth = opt_int(cx, v, 1)?;
    if levels > 1 && (depth != 0 || missing(v)) {
        return Err(open_question("for totals over several levels"));
    }
    match depth {
        0 => Ok(Totals::None),
        1 => Ok(Totals::Last),
        -1 => Ok(Totals::First),
        _ => Err(ErrKind::Value.into()),
    }
}

/// The rows that count, and whether the first one holds headers.
struct Source {
    rows: Vec<usize>,
    headers: bool,
    /// Whether the headers are asked for, or come by themselves.
    show: bool,
}

/// Reads which rows count. `several` says that there are several levels.
fn source(
    cx: &Cx,
    values: &Array,
    headers: Option<&Value>,
    filter: Option<&Value>,
    several: bool,
) -> R<Source> {
    let (headers, show) = if missing(headers) {
        let found = |c: usize| {
            values.rows > 1
                && matches!(values.get(0, c), Value::Text(_))
                && matches!(values.get(1, c), Value::Num(_))
        };
        let first = found(0);
        if (1..values.cols).any(|c| found(c) != first) {
            return Err(open_question(
                "when only some of the columns look as if they had headers",
            ));
        }
        (first, first && several)
    } else {
        match opt_int(cx, headers, 0)? {
            0 => (false, false),
            1 => (true, false),
            2 => return Err(open_question("for headers it makes up")),
            3 => (true, true),
            _ => return Err(ErrKind::Value.into()),
        }
    };
    let mut rows: Vec<usize> = (usize::from(headers)..values.rows).collect();
    if let Some(v) = filter.filter(|v| !matches!(v, Value::Empty)) {
        let keep = cx.array(v)?;
        if keep.cols != 1 || keep.rows != values.rows {
            return Err(ErrKind::Value.into());
        }
        let mut kept = Vec::with_capacity(rows.len());
        for r in rows {
            if to_bool(&keep.data[r])? {
                kept.push(r);
            }
        }
        rows = kept;
    }
    if rows.is_empty() {
        return Err(open_question("when no row is left"));
    }
    Ok(Source {
        rows,
        headers,
        show,
    })
}

/// The rows in groups with the same keys, in the order of the keys. `down`
/// says for each column whether it goes from the last to the first.
fn groups(cx: &Cx, keys: &Array, rows: &[usize], down: &[bool]) -> R<Vec<Vec<usize>>> {
    cx.eng.tick(rows.len() as u64 * 4 * keys.cols as u64 + 1)?;
    for r in rows {
        for c in 0..keys.cols {
            match keys.get(*r, c) {
                Value::Empty => return Err(open_question("for empty cells among the groups")),
                Value::Err(_) => return Err(open_question("for errors among the groups")),
                _ => {}
            }
        }
    }
    for c in 0..keys.cols {
        cx.eng
            .tick(sort_cost(rows.iter().map(|r| keys.get(*r, c))))?;
    }
    let order = |a: usize, b: usize| {
        (0..keys.cols)
            .map(|c| {
                let o = sort_cmp(keys.get(a, c), keys.get(b, c));
                if down[c] { o.reverse() } else { o }
            })
            .find(|o| *o != Ordering::Equal)
            .unwrap_or(Ordering::Equal)
    };
    let mut sorted = rows.to_vec();
    sorted.sort_by(|a, b| order(*a, *b));
    let mut out: Vec<Vec<usize>> = Vec::new();
    for r in sorted {
        match out.last_mut() {
            Some(g) if order(g[0], r) == Ordering::Equal => {
                if (0..keys.cols).any(|c| keys.get(g[0], c) != keys.get(r, c)) {
                    return Err(open_question(
                        "for groups that only differ in upper and lower case",
                    ));
                }
                g.push(r);
            }
            _ => out.push(vec![r]),
        }
    }
    Ok(out)
}

/// What the function gives for some rows of a column.
fn combine(cx: &mut Cx, f: &Arc<Lambda>, values: &Array, col: usize, rows: &[usize]) -> R<Value> {
    cx.eng.tick(rows.len() as u64)?;
    let some = rows.iter().map(|r| values.get(*r, col).clone()).collect();
    let v = cx.apply_lambda(f, vec![Value::Array(Arc::new(Array::column(some)))])?;
    if matches!(&v, Value::Array(a) if a.data.len() > 1) {
        return Err(open_question("for a function that gives several values"));
    }
    single(cx, v)
}

/// The function, which takes the values of a group and nothing else.
fn function(v: &Value) -> R<Arc<Lambda>> {
    if matches!(v, Value::Array(_)) {
        return Err(Stop::Unknown(
            "Heseb calculates this with one function only".into(),
        ));
    }
    let f = lambda(v)?;
    let one = match &*f.body {
        Expr::Func(name) => super::lookup(name).is_some_and(|d| d.min <= 1),
        _ => f.params.len() == 1,
    };
    if !one {
        return Err(Stop::Unknown(
            "Heseb calculates this only with functions of one argument".into(),
        ));
    }
    Ok(f)
}

/// Puts groups in the order of one of their results.
fn by_result<T>(cx: &Cx, list: &mut [T], result: impl Fn(&T) -> &Value, down: bool) -> R<()> {
    if list
        .iter()
        .any(|g| !matches!(result(g), Value::Num(_) | Value::Text(_)))
    {
        return Err(open_question("for the order of such results"));
    }
    cx.eng.tick(sort_cost(list.iter().map(&result)))?;
    list.sort_by(|a, b| {
        let o = sort_cmp(result(a), result(b));
        if down { o.reverse() } else { o }
    });
    if list
        .windows(2)
        .any(|w| compare(result(&w[0]), result(&w[1])) == Ordering::Equal)
    {
        return Err(open_question("for the order of groups with equal results"));
    }
    Ok(())
}

/// Which columns go down, and the result to sort by, with its direction.
fn sorting(
    cx: &Cx,
    v: Option<&Value>,
    keys: usize,
    values: usize,
) -> R<(Vec<bool>, Option<(usize, bool)>)> {
    let mut down = vec![false; keys];
    let Some(v) = v.filter(|v| !matches!(v, Value::Empty)) else {
        return Ok((down, None));
    };
    let list = cx.array(v)?;
    let mut last = 0;
    for one in &list.data {
        let n = cx.int(one)?;
        let i = usize::try_from(n.unsigned_abs()).unwrap_or(usize::MAX);
        if i == 0 || i > keys + values {
            return Err(ErrKind::Value.into());
        }
        if i > keys {
            if keys > 1 || list.data.len() > 1 {
                return Err(open_question("for this order"));
            }
            return Ok((down, Some((i - keys - 1, n < 0))));
        }
        if i <= last {
            return Err(open_question("for this order"));
        }
        last = i;
        down[i - 1] = n < 0;
    }
    Ok((down, None))
}

fn finish(rows: Vec<Vec<Value>>) -> Value {
    Array {
        rows: rows.len(),
        cols: rows[0].len(),
        data: rows.into_iter().flatten().collect(),
    }
    .into_value()
}

fn bounded(rows: usize, cols: usize) -> R<()> {
    if rows.saturating_mul(cols) > MAX_ARRAY_CELLS {
        return Err(Stop::Unknown(
            "the array is larger than Heseb calculates with".into(),
        ));
    }
    Ok(())
}

fn group_by(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let (keys, values) = (cx.array(&a[0])?, cx.array(&a[1])?);
    let f = function(&a[2])?;
    if keys.rows != values.rows {
        return Err(ErrKind::Value.into());
    }
    let several = keys.cols > 1;
    if opt_int(cx, a.get(7), 0)? != 0 {
        return Err(open_question("for groups that do not lie in each other"));
    }
    let total = totals(cx, a.get(4), keys.cols)?;
    let src = source(cx, &values, a.get(3), a.get(6), several)?;
    let (down, by) = sorting(cx, a.get(5), keys.cols, values.cols)?;
    let groups = groups(cx, &keys, &src.rows, &down)?;
    bounded(groups.len() + 2, keys.cols + values.cols)?;
    let mut out: Vec<Vec<Value>> = Vec::with_capacity(groups.len() + 2);
    for g in &groups {
        let mut row: Vec<Value> = (0..keys.cols).map(|c| keys.get(g[0], c).clone()).collect();
        for c in 0..values.cols {
            row.push(combine(cx, &f, &values, c, g)?);
        }
        out.push(row);
    }
    if let Some((c, down)) = by {
        by_result(cx, &mut out, |row| &row[keys.cols + c], down)?;
    }
    if total != Totals::None {
        let mut row = vec![Value::text("Total")];
        for c in 0..values.cols {
            row.push(combine(cx, &f, &values, c, &src.rows)?);
        }
        let at = if total == Totals::First { 0 } else { out.len() };
        out.insert(at, row);
    }
    if src.headers && src.show {
        let empty = |of: &Array| (0..of.cols).any(|c| matches!(of.get(0, c), Value::Empty));
        if empty(&keys) || empty(&values) {
            return Err(open_question("for headers that are empty"));
        }
        let row = (0..keys.cols)
            .map(|c| keys.get(0, c).clone())
            .chain((0..values.cols).map(|c| values.get(0, c).clone()));
        out.insert(0, row.collect());
    }
    Ok(finish(out))
}

/// One line of a pivot: its label, its rows, and the result over all of them.
struct Line {
    label: Value,
    rows: Vec<usize>,
    all: Value,
}

/// The lines along one side, in their order.
fn lines(
    cx: &mut Cx,
    f: &Arc<Lambda>,
    keys: &Array,
    values: &Array,
    rows: &[usize],
    order: Option<&Value>,
) -> R<Vec<Line>> {
    let (down, by) = sorting(cx, order, 1, 1)?;
    let mut out = Vec::new();
    for g in groups(cx, keys, rows, &down)? {
        out.push(Line {
            label: keys.get(g[0], 0).clone(),
            all: combine(cx, f, values, 0, &g)?,
            rows: g,
        });
    }
    if let Some((_, down)) = by {
        by_result(cx, &mut out, |l| &l.all, down)?;
    }
    Ok(out)
}

fn pivot_by(cx: &mut Cx, a: &[Value]) -> R<Value> {
    if matches!(a[0], Value::Empty) || matches!(a[1], Value::Empty) {
        return Err(open_question("without rows or without columns"));
    }
    let (down, across, values) = (cx.array(&a[0])?, cx.array(&a[1])?, cx.array(&a[2])?);
    let f = function(&a[3])?;
    if down.rows != values.rows || across.rows != values.rows {
        return Err(ErrKind::Value.into());
    }
    if down.cols > 1 || across.cols > 1 || values.cols > 1 {
        return Err(open_question("for several levels or several values"));
    }
    if !(0..=4).contains(&opt_int(cx, a.get(10), 0)?) {
        return Err(open_question("for this last argument"));
    }
    let row_totals = totals(cx, a.get(5), 1)?;
    let col_totals = totals(cx, a.get(7), 1)?;
    let src = source(cx, &values, a.get(4), a.get(9), false)?;
    if src.show {
        return Err(open_question("for headers that are shown here"));
    }
    let rows = lines(cx, &f, &down, &values, &src.rows, a.get(6))?;
    let cols = lines(cx, &f, &across, &values, &src.rows, a.get(8))?;
    bounded(rows.len() + 2, cols.len() + 2)?;
    cx.eng.tick((rows.len() * cols.len()) as u64)?;
    // The column each row of the data belongs to.
    let mut column = vec![0usize; values.rows];
    for (i, c) in cols.iter().enumerate() {
        for r in &c.rows {
            column[*r] = i;
        }
    }
    let with = |mut row: Vec<Value>, all: Option<Value>| {
        if let Some(all) = all {
            let at = match col_totals {
                Totals::None => return row,
                Totals::First => 1,
                Totals::Last => row.len(),
            };
            row.insert(at, all);
        }
        row
    };
    let label = |v: &str| Value::text(v);
    let mut head = vec![label("")];
    head.extend(cols.iter().map(|c| c.label.clone()));
    let mut out = vec![with(head, Some(label("Total")))];
    for line in &rows {
        let mut cells: Vec<Vec<usize>> = vec![Vec::new(); cols.len()];
        for r in &line.rows {
            cells[column[*r]].push(*r);
        }
        let mut row = vec![line.label.clone()];
        for cell in &cells {
            row.push(if cell.is_empty() {
                label("")
            } else {
                combine(cx, &f, &values, 0, cell)?
            });
        }
        out.push(with(row, Some(line.all.clone())));
    }
    if row_totals != Totals::None {
        let mut row = vec![label("Total")];
        row.extend(cols.iter().map(|c| c.all.clone()));
        let all = combine(cx, &f, &values, 0, &src.rows)?;
        let at = if row_totals == Totals::First {
            1
        } else {
            out.len()
        };
        out.insert(at, with(row, Some(all)));
    }
    Ok(finish(out))
}

/// The functions of this module.
pub const FUNCS: &[FuncDef] = &[
    func_a("GROUPBY", 3, 8, NONE, group_by),
    func_a("PIVOTBY", 4, 11, NONE, pivot_by),
];
