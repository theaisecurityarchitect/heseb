//! `GROUPBY` and `PIVOTBY`. The layouts are those of results that Excel itself
//! stored in workbooks; what Microsoft does not say and no such workbook shows
//! is left to Excel.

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

/// Which totals there are, and whether they stand before what they sum up.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Totals {
    /// 0 for none, 1 for the grand total, 2 for subtotals as well.
    depth: usize,
    first: bool,
}

/// Reads which totals are asked for. `valued` says that the groups go by
/// their results, `rows` that they are the rows of a pivot.
fn totals(cx: &Cx, v: Option<&Value>, levels: usize, valued: bool, rows: bool) -> R<Totals> {
    let depth = match (missing(v), levels > 1 && valued) {
        (true, false) => 1,
        // Sorted by results, the rows of a pivot get their subtotals unasked.
        (true, true) if rows && levels == 2 => 2,
        (true, true) => return Err(open_question("for the totals of groups in this order")),
        (false, _) => opt_int(cx, v, 1)?,
    };
    let first = depth < 0;
    let depth = usize::try_from(depth.unsigned_abs()).unwrap_or(usize::MAX);
    if depth > levels.max(1) {
        return Err(ErrKind::Value.into());
    }
    if depth > 1 && levels > 2 {
        return Err(open_question("for subtotals over more than two levels"));
    }
    Ok(Totals { depth, first })
}

/// The rows that count, and whether the first one holds headers.
struct Source {
    rows: Vec<usize>,
    headers: bool,
    /// Whether the headers are asked for, or come by themselves.
    show: bool,
}

/// Reads which rows count. `several` says that there are several functions;
/// then Excel shows headers it finds by itself.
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

/// Some rows of a column, as the functions get them.
fn part(cx: &Cx, values: &Array, col: usize, rows: &[usize]) -> R<Value> {
    cx.eng.tick(rows.len() as u64)?;
    let some = rows.iter().map(|r| values.get(*r, col).clone()).collect();
    Ok(Value::Array(Arc::new(Array::column(some))))
}

/// One of the functions.
struct Function {
    call: Arc<Lambda>,
    /// The name of a function of Excel, which stands above its results.
    name: Option<String>,
    /// Whether it also takes what its values are a part of, as PERCENTOF.
    shares: bool,
}

impl Function {
    fn new(v: &Value) -> R<Self> {
        let call = lambda(v)?;
        let (name, takes) = match &*call.body {
            Expr::Func(name) => {
                let one = super::lookup(name).is_some_and(|d| d.min <= 1);
                let takes = match name.as_str() {
                    "PERCENTOF" => 2,
                    _ if one => 1,
                    _ => 0,
                };
                (Some(name.to_string()), takes)
            }
            _ => (None, call.params.len()),
        };
        if !(1..=2).contains(&takes) {
            return Err(Stop::Unknown(
                "Heseb calculates this only with functions of one or two arguments".into(),
            ));
        }
        Ok(Function {
            call,
            name,
            shares: takes == 2,
        })
    }

    /// What it gives for some values out of `whole`.
    fn of(&self, cx: &mut Cx, some: Value, whole: Option<&Value>) -> R<Value> {
        let mut args = vec![some];
        if self.shares {
            let whole = whole.ok_or_else(|| open_question("for shares here"))?;
            if let Value::Array(a) = whole {
                cx.eng.tick(a.data.len() as u64)?;
            }
            args.push(whole.clone());
        }
        let v = cx.apply_lambda(&self.call, args)?;
        if matches!(&v, Value::Array(a) if a.several()) {
            return Err(open_question("for a function that gives several values"));
        }
        single(cx, v)
    }

    /// Whether the order of the values shows in what it gives.
    fn joins(&self) -> bool {
        matches!(self.name.as_deref(), Some("ARRAYTOTEXT" | "CONCAT"))
    }
}

/// The functions, and whether their results stand below each other.
fn functions(v: &Value) -> R<(Vec<Function>, bool)> {
    let Value::Array(a) = v else {
        return Ok((vec![Function::new(v)?], false));
    };
    if a.rows > 1 && a.cols > 1 {
        return Err(open_question("for functions with names of their own"));
    }
    if a.height().saturating_mul(a.cols) > 100 {
        return Err(Stop::Unknown(
            "Heseb calculates this with up to 100 functions".into(),
        ));
    }
    let list: Vec<Function> = a.data.iter().map(Function::new).collect::<R<_>>()?;
    if a.more > 0 {
        return Err(open_question("for functions over empty rows"));
    }
    if list.len() > 1 && list.iter().any(|f| f.name.is_none()) {
        return Err(open_question("for the name of a LAMBDA among several"));
    }
    Ok((list, a.rows > 1))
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
            if list.data.len() > 1 {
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
        more: 0,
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

/// One line of the result along a side: a group, or a total.
struct Line {
    labels: Vec<Value>,
    rows: Vec<usize>,
    /// Which group of the level above it belongs to; 0 with one level.
    parent: usize,
}

/// What is asked for along one side.
struct Ask<'a> {
    keys: &'a Array,
    order: Option<&'a Value>,
    totals: Option<&'a Value>,
    /// Whether these are the rows of a pivot.
    rows: bool,
    /// Whether an order by results is known: the other side has totals, or
    /// there is none.
    sure: bool,
}

/// What is counted.
struct Data<'a> {
    values: &'a Array,
    functions: &'a [Function],
    rows: &'a [usize],
}

/// The lines along one side, in their order.
fn lines(cx: &mut Cx, ask: &Ask, data: &Data) -> R<Vec<Line>> {
    let keys = ask.keys;
    let (down, by) = sorting(cx, ask.order, keys.cols, data.values.cols)?;
    let totals = totals(cx, ask.totals, keys.cols, by.is_some(), ask.rows)?;
    let mut leaves = groups(cx, keys, data.rows, &down)?;
    if let Some((col, down)) = by {
        // Excel was seen not to sort within the groups with totals above
        // them, and where the other side had no totals.
        if !ask.sure || (keys.cols > 1 && (totals.first || totals.depth < 2)) {
            return Err(open_question("for groups in this order with these totals"));
        }
        leaves = by_results(cx, keys, data, leaves, col, down)?;
    }
    if totals.depth > 0 && leaves.len() > 1 && data.functions.iter().any(Function::joins) {
        return Err(open_question("for the order of texts in a total"));
    }
    let blank = |first: Value| {
        let mut labels = vec![Value::text(""); keys.cols];
        labels[0] = first;
        labels
    };
    let mut out: Vec<Line> = Vec::with_capacity(leaves.len() + 2);
    let mut parent = 0;
    let mut begin = 0;
    for i in 0..leaves.len() {
        let g = &leaves[i];
        out.push(Line {
            labels: (0..keys.cols).map(|c| keys.get(g[0], c).clone()).collect(),
            rows: g.clone(),
            parent,
        });
        let same = |next: &Vec<usize>| {
            keys.cols > 1 && (0..keys.cols - 1).all(|c| keys.get(next[0], c) == keys.get(g[0], c))
        };
        if keys.cols == 1 || leaves.get(i + 1).is_some_and(same) {
            continue;
        }
        if totals.depth > 1 {
            let mut rows = leaves[begin..=i].concat();
            rows.sort_unstable();
            let at = if totals.first {
                out.len() - (i + 1 - begin)
            } else {
                out.len()
            };
            let labels = blank(keys.get(g[0], 0).clone());
            out.insert(
                at,
                Line {
                    labels,
                    rows,
                    parent,
                },
            );
        }
        begin = i + 1;
        parent += 1;
    }
    if totals.depth > 0 {
        let name = ["Total", "Grand Total"][totals.depth - 1];
        let at = if totals.first { 0 } else { out.len() };
        let all = Line {
            labels: blank(Value::text(name)),
            rows: data.rows.to_vec(),
            parent: 0,
        };
        out.insert(at, all);
    }
    cx.eng.tick(out.len() as u64 * keys.cols as u64)?;
    Ok(out)
}

/// Puts the groups of each level in the order of their results, those of a
/// level below within them.
fn by_results(
    cx: &mut Cx,
    keys: &Array,
    data: &Data,
    leaves: Vec<Vec<usize>>,
    col: usize,
    down: bool,
) -> R<Vec<Vec<usize>>> {
    let [f] = data.functions else {
        return Err(open_question("for the order by one of several functions"));
    };
    let whole = part(cx, data.values, col, data.rows)?;
    let mut sets = vec![leaves];
    for level in 0..keys.cols {
        let mut next = Vec::new();
        for set in sets {
            cx.eng.tick(set.len() as u64)?;
            let mut runs: Vec<(Vec<Vec<usize>>, Value)> = Vec::new();
            for g in set {
                match runs.last_mut() {
                    Some((run, _)) if keys.get(run[0][0], level) == keys.get(g[0], level) => {
                        run.push(g);
                    }
                    _ => runs.push((vec![g], Value::Empty)),
                }
            }
            for (run, result) in &mut runs {
                let mut rows = run.concat();
                rows.sort_unstable();
                let some = part(cx, data.values, col, &rows)?;
                *result = f.of(cx, some, Some(&whole))?;
            }
            by_result(cx, &mut runs, |r| &r.1, down)?;
            next.extend(runs.into_iter().map(|r| r.0));
        }
        sets = next;
    }
    Ok(sets.into_iter().flatten().collect())
}

/// What a share is a share of.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Whole {
    Column,
    Row,
    All,
    ParentColumn,
    ParentRow,
}

/// The header of a column of the data.
fn header(of: &Array, col: usize) -> R<Value> {
    match of.get(0, col) {
        Value::Empty => Err(open_question("for headers that are empty")),
        v => Ok(v.clone()),
    }
}

/// Where the rows of the data go along the columns: for each row the lines.
fn along(lines: &[Line], height: usize, by: impl Fn(usize, &Line) -> usize) -> Vec<Vec<u32>> {
    let mut out = vec![Vec::new(); height];
    for (i, line) in lines.iter().enumerate() {
        for r in &line.rows {
            out[*r].push(by(i, line) as u32);
        }
    }
    out
}

/// The rows of a line, sorted into the lines along the other side.
fn cut(cx: &Cx, rows: &[usize], along: &[Vec<u32>], count: usize) -> R<Vec<Vec<usize>>> {
    cx.eng.tick((rows.len() * 3 + count) as u64)?;
    let mut out = vec![Vec::new(); count];
    for r in rows {
        for i in &along[*r] {
            out[*i as usize].push(*r);
        }
    }
    Ok(out)
}

/// The whole of both functions: rows of groups, columns of groups or none of
/// them, and for each crossing every column of values with every function.
struct Table<'a> {
    down: Option<Ask<'a>>,
    across: Option<Ask<'a>>,
    values: &'a Array,
    functions: &'a Value,
    headers: Option<&'a Value>,
    filter: Option<&'a Value>,
    whole: Whole,
}

fn table(cx: &mut Cx, t: &Table) -> R<Value> {
    let values = t.values;
    let (functions, stacked) = functions(t.functions)?;
    let (fs, vs) = (functions.len(), values.cols);
    for side in [&t.down, &t.across].into_iter().flatten() {
        if side.keys.rows != values.rows {
            return Err(ErrKind::Value.into());
        }
    }
    if fs > 1 && vs > 1 {
        return Err(open_question("for several functions over several columns"));
    }
    if stacked && t.across.is_some() {
        return Err(open_question("for functions below each other here"));
    }
    let src = source(cx, values, t.headers, t.filter, fs > 1)?;
    if stacked && src.headers && missing(t.headers) {
        return Err(open_question("for headers with functions below each other"));
    }
    let data = Data {
        values,
        functions: &functions,
        rows: &src.rows,
    };
    let sums = |side: &Option<Ask>| match side {
        Some(s) => Ok(missing(s.totals) || opt_int(cx, s.totals, 1)? != 0),
        None => Ok::<bool, Stop>(false),
    };
    let (sums_down, sums_across) = (sums(&t.down)?, sums(&t.across)?);
    if sums_across && fs * vs > 1 {
        return Err(open_question("for totals over several columns of values"));
    }
    if stacked && sums_down {
        return Err(open_question("for totals of functions below each other"));
    }
    let shares = functions.iter().any(|f| f.shares);
    if shares && t.across.is_some() {
        if matches!(t.whole, Whole::ParentColumn | Whole::ParentRow) && (sums_down || sums_across) {
            return Err(open_question("for shares of a parent among totals"));
        }
        for side in [&t.down, &t.across].into_iter().flatten() {
            if sorting(cx, side.order, side.keys.cols, vs)?.1.is_some() {
                return Err(open_question("for the order of groups by their shares"));
            }
        }
    }
    let one = |labels: usize| {
        vec![Line {
            labels: vec![Value::text(""); labels],
            rows: src.rows.clone(),
            parent: 0,
        }]
    };
    let rows = match &t.down {
        Some(ask) => lines(cx, ask, &data)?,
        None => one(0),
    };
    let cols = match &t.across {
        Some(ask) => lines(cx, ask, &data)?,
        None => one(0),
    };
    let left = t.down.as_ref().map_or(0, |d| d.keys.cols) + usize::from(stacked);
    let levels = t.across.as_ref().map_or(0, |a| a.keys.cols);
    let wide = if stacked { vs } else { fs * vs };
    bounded(
        rows.len() * if stacked { fs } else { 1 } + levels + 3,
        left + cols.len() * wide,
    )?;
    let blank = || Value::text("");
    let mut out: Vec<Vec<Value>> = Vec::new();

    // The headers.
    let heads = src.headers && src.show;
    let width = left + cols.len() * wide;
    if let Some(across) = t.across.as_ref().filter(|_| heads) {
        if levels > 1 {
            return Err(open_question("for headers over several levels of columns"));
        }
        let mut row = vec![blank(); width];
        row[left] = header(across.keys, 0)?;
        out.push(row);
    }
    for level in 0..levels {
        let mut row = vec![blank(); left];
        for c in &cols {
            row.extend((0..wide).map(|_| c.labels[level].clone()));
        }
        out.push(row);
    }
    if fs > 1 && !stacked {
        let mut row = vec![blank(); left];
        for _ in &cols {
            let name = |f: &Function| Value::text(f.name.as_deref().unwrap_or_default());
            row.extend(functions.iter().map(name));
        }
        out.push(row);
    }
    if heads {
        let Some(down) = &t.down else {
            return Err(open_question("for headers without rows"));
        };
        let mut row = Vec::with_capacity(width);
        for c in 0..down.keys.cols {
            row.push(header(down.keys, c)?);
        }
        row.resize(left, blank());
        for _ in &cols {
            for v in 0..vs {
                let name = header(values, v)?;
                row.extend((0..wide / vs).map(|_| name.clone()));
            }
        }
        out.push(row);
    }

    // The results.
    let place = along(&cols, values.rows, |i, _| i);
    let parents = cols.iter().map(|c| c.parent + 1).max().unwrap_or(1);
    let parent_place = match t.whole {
        Whole::ParentColumn => along(&cols, values.rows, |_, c| c.parent),
        _ => Vec::new(),
    };
    // The wholes of the columns, for each column of values.
    let mut whole_of: Vec<Value> = Vec::new();
    if shares {
        for (i, c) in cols.iter().enumerate() {
            for v in 0..vs {
                whole_of.push(match t.whole {
                    Whole::Column => part(cx, values, v, &c.rows)?,
                    // The same for every column.
                    Whole::All if i > 0 => whole_of[v].clone(),
                    Whole::All => part(cx, values, v, &src.rows)?,
                    _ => Value::Empty,
                });
            }
        }
    }
    // The groups above the rows, whose lines stand together.
    let mut above: Vec<Vec<usize>> = Vec::new();
    if shares && t.whole == Whole::ParentRow {
        above.resize(rows.iter().map(|r| r.parent + 1).max().unwrap_or(1), vec![]);
        for line in &rows {
            above[line.parent].extend(&line.rows);
        }
        above.iter_mut().for_each(|rows| rows.sort_unstable());
    }
    let mut last: Option<(usize, Vec<Vec<usize>>)> = None;
    for line in &rows {
        let cells = cut(cx, &line.rows, &place, cols.len())?;
        let mut wholes: Vec<Vec<usize>> = Vec::new();
        if shares && t.whole == Whole::ParentColumn {
            wholes = cut(cx, &line.rows, &parent_place, parents)?;
        }
        if !above.is_empty() && last.as_ref().is_none_or(|l| l.0 != line.parent) {
            let sets = cut(cx, &above[line.parent], &place, cols.len())?;
            last = Some((line.parent, sets));
        }
        let mut results: Vec<Vec<Value>> = vec![Vec::with_capacity(cols.len() * vs); fs];
        for (c, cell) in cells.iter().enumerate() {
            for v in 0..vs {
                if cell.is_empty() {
                    results.iter_mut().for_each(|r| r.push(blank()));
                    continue;
                }
                let whole = match t.whole {
                    _ if !shares => None,
                    Whole::Column | Whole::All => Some(whole_of[c * vs + v].clone()),
                    Whole::Row => Some(part(cx, values, v, &line.rows)?),
                    Whole::ParentColumn => Some(part(cx, values, v, &wholes[cols[c].parent])?),
                    Whole::ParentRow => match &last {
                        Some((_, sets)) => Some(part(cx, values, v, &sets[c])?),
                        None => None,
                    },
                };
                let some = part(cx, values, v, cell)?;
                for (f, r) in functions.iter().zip(&mut results) {
                    r.push(f.of(cx, some.clone(), whole.as_ref())?);
                }
            }
        }
        if stacked {
            for (f, r) in functions.iter().zip(results) {
                let mut row = line.labels.clone();
                row.push(Value::text(f.name.as_deref().unwrap_or_default()));
                row.extend(r);
                out.push(row);
            }
        } else {
            // Either one function or one column of values.
            let mut row = line.labels.clone();
            for i in 0..cols.len() * vs {
                row.extend(results.iter().map(|r| r[i].clone()));
            }
            out.push(row);
        }
    }
    Ok(finish(out))
}

fn group_by(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let (keys, values) = (cx.array(&a[0])?, cx.array(&a[1])?);
    if opt_int(cx, a.get(7), 0)? != 0 {
        return Err(open_question("for groups that do not lie in each other"));
    }
    let down = Ask {
        keys: &keys,
        order: a.get(5),
        totals: a.get(4),
        rows: false,
        sure: true,
    };
    table(
        cx,
        &Table {
            down: Some(down),
            across: None,
            values: &values,
            functions: &a[2],
            headers: a.get(3),
            filter: a.get(6),
            whole: Whole::All,
        },
    )
}

fn pivot_by(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let side = |cx: &Cx, v: &Value| match v {
        Value::Empty => Ok::<_, Stop>(None),
        v => cx.array(v).map(Some),
    };
    let (down, across) = (side(cx, &a[0])?, side(cx, &a[1])?);
    if down.is_none() && across.is_none() {
        return Err(open_question("without rows and without columns"));
    }
    let values = cx.array(&a[2])?;
    let whole = match opt_int(cx, a.get(10), 0)? {
        0 => Whole::Column,
        1 => Whole::Row,
        2 => Whole::All,
        3 => Whole::ParentColumn,
        4 => Whole::ParentRow,
        _ => return Err(open_question("for this last argument")),
    };
    if (down.is_none() || across.is_none()) && !matches!(whole, Whole::Column | Whole::All) {
        return Err(open_question("for this last argument with one side only"));
    }
    let sums = |v: Option<&Value>| Ok::<_, Stop>(missing(v) || opt_int(cx, v, 1)? != 0);
    let (down_sums, across_sums) = (sums(a.get(5))?, sums(a.get(7))?);
    let table_of = Table {
        down: down.as_deref().map(|keys| Ask {
            keys,
            order: a.get(6),
            totals: a.get(5),
            rows: true,
            sure: across.is_none() || across_sums,
        }),
        across: across.as_deref().map(|keys| Ask {
            keys,
            order: a.get(8),
            totals: a.get(7),
            rows: false,
            sure: down.is_none() || down_sums,
        }),
        values: &values,
        functions: &a[3],
        headers: a.get(4),
        filter: a.get(9),
        whole,
    };
    table(cx, &table_of)
}

/// The functions of this module.
pub const FUNCS: &[FuncDef] = &[
    func_a("GROUPBY", 3, 8, NONE, group_by),
    func_a("PIVOTBY", 4, 11, NONE, pivot_by),
];
