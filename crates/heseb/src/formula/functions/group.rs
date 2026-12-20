//! `GROUPBY` and `PIVOTBY`. What Microsoft does not say was asked from Excel
//! itself, with several hundred formulas.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::Arc;

use super::shape::{lambda, sort_cmp, sort_for};
use super::{FuncDef, func_a, open_question};
use crate::formula::ast::{ErrKind, Expr};
use crate::formula::engine::{MAX_ARRAY_CELLS, R, Stop};
use crate::formula::eval::{Cx, to_bool};
use crate::formula::order;
use crate::formula::value::{Array, Lambda, Value, sort_cost};

/// Whether an optional argument says nothing.
fn missing(v: Option<&Value>) -> bool {
    matches!(v, None | Some(Value::Empty))
}

fn no_value() -> Stop {
    ErrKind::Value.into()
}

/// A whole number that chooses something. Parts of one are no choice.
fn chosen(cx: &Cx, v: Option<&Value>, default: i64) -> R<i64> {
    match v.filter(|v| !matches!(v, Value::Empty)) {
        None => Ok(default),
        Some(v) if cx.num(v)?.fract() != 0.0 => Err(no_value()),
        Some(v) => cx.int(v),
    }
}

/// Which totals there are, and whether they stand before what they sum up.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Totals {
    /// 0 for none, 1 for the grand total, and one more for the subtotals of
    /// each level from the outermost on.
    depth: usize,
    first: bool,
}

/// Reads which totals are asked for. `valued` says that the groups go by
/// their results: then all subtotals come unasked. `flat` says that the groups
/// do not lie in each other, and then there are none.
fn totals(cx: &Cx, v: Option<&Value>, levels: usize, valued: bool, flat: bool) -> R<Totals> {
    let unasked = if valued && !flat { levels as i64 } else { 1 };
    let depth = chosen(cx, v, unasked)?;
    let first = depth < 0;
    let depth = usize::try_from(depth.unsigned_abs()).unwrap_or(usize::MAX);
    if depth > if flat { 1 } else { levels.max(1) } {
        return Err(no_value());
    }
    Ok(Totals { depth, first })
}

/// What stands above the columns.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Heads {
    None,
    /// The first row of the data.
    Own,
    /// Names such as "Row Field 1".
    Made,
}

/// The rows that count, and what stands above the result.
struct Source {
    rows: Vec<usize>,
    heads: Heads,
}

/// Reads which rows count. `named` says that the functions have names above
/// their results; then headers that are found show as well.
fn source(
    cx: &Cx,
    values: &Array,
    headers: Option<&Value>,
    filter: Option<&Value>,
    named: bool,
) -> R<Source> {
    let (first, heads) = if missing(headers) {
        // A text above other values is a header. Above texts it is one of
        // them, and above some of both it is nothing.
        cx.eng.tick(values.rows as u64)?;
        let below = (1..values.rows).map(|r| values.get(r, 0));
        let header = match values.get(0, 0) {
            Value::Text(_) => {
                let (mut texts, mut others) = (false, false);
                for v in below {
                    match v {
                        Value::Text(_) => texts = true,
                        _ => others = true,
                    }
                }
                if texts == others {
                    return Err(no_value());
                }
                others
            }
            _ => false,
        };
        (
            header,
            if header && named {
                Heads::Own
            } else {
                Heads::None
            },
        )
    } else {
        match chosen(cx, headers, 0)? {
            0 => (false, Heads::None),
            1 => (true, Heads::None),
            2 => (false, Heads::Made),
            3 => (true, Heads::Own),
            _ => return Err(no_value()),
        }
    };
    let mut rows: Vec<usize> = (usize::from(first)..values.rows).collect();
    if let Some(v) = filter.filter(|v| !matches!(v, Value::Empty)) {
        let keep = cx.array(v)?;
        // The filter may leave out the headers.
        let off = match (keep.cols, keep.rows) {
            (1, 1) => None,
            (1, n) if n == values.rows => Some(0),
            (1, n) if first && n + 1 == values.rows => Some(1),
            _ => return Err(no_value()),
        };
        let mut kept = Vec::with_capacity(rows.len());
        for r in rows {
            let at = off.map_or(0, |off| r - off);
            if to_bool(&keep.data[at]).map_err(|_| ErrKind::Value)? {
                kept.push(r);
            }
        }
        rows = kept;
    }
    if rows.is_empty() {
        return Err(no_value());
    }
    Ok(Source { rows, heads })
}

/// Rows with the same keys.
#[derive(Clone)]
struct Group {
    labels: Vec<Value>,
    rows: Vec<usize>,
}

/// The rows in groups with the same keys, in the order of the keys.
fn groups(cx: &Cx, keys: &Array, rows: &[usize], order: &Order, flat: bool) -> R<Vec<Group>> {
    cx.eng.tick(rows.len() as u64 * 4 * keys.cols as u64 + 1)?;
    for c in 0..keys.cols {
        cx.eng
            .tick(sort_cost(rows.iter().map(|r| keys.get(*r, c))))?;
        order::check_list(rows.iter().map(|r| keys.get(*r, c)));
        let blank = |v: &Value| matches!(v, Value::Text(t) if t.is_empty());
        let has = |f: &dyn Fn(&Value) -> bool| rows.iter().any(|r| f(keys.get(*r, c)));
        if has(&blank) && has(&|v| matches!(v, Value::Empty)) {
            return Err(open_question(
                "for empty cells beside empty texts among the groups",
            ));
        }
    }
    // Whether a column goes from the last to the first.
    let down = |c: usize| order.columns.iter().any(|(d, down)| *d == c && *down);
    let compare = |a: usize, b: usize| {
        (0..keys.cols)
            .map(|c| {
                let (a, b) = (keys.get(a, c), keys.get(b, c));
                let o = sort_for(a, b);
                // Empty cells stay last.
                let empty = matches!(a, Value::Empty) || matches!(b, Value::Empty);
                if !flat && down(c) && !empty {
                    o.reverse()
                } else {
                    o
                }
            })
            .find(|o| *o != Ordering::Equal)
            .unwrap_or(Ordering::Equal)
    };
    let mut sorted = rows.to_vec();
    sorted.sort_by(|a, b| compare(*a, *b));
    let mut out: Vec<Group> = Vec::new();
    let mut before: Option<usize> = None;
    for r in sorted {
        let same = |c: usize| {
            before.is_some_and(|b| sort_cmp(keys.get(b, c), keys.get(r, c)) == Ordering::Equal)
        };
        let shared = (0..keys.cols).take_while(|c| same(*c)).count();
        before = Some(r);
        if shared == keys.cols {
            if let Some(g) = out.last_mut() {
                g.rows.push(r);
            }
            continue;
        }
        // Upper and lower case count as the same; the first one shows, also
        // in the groups below it.
        let labels: Vec<Value> = (0..keys.cols)
            .map(|c| match out.last() {
                Some(g) if c < shared => g.labels[c].clone(),
                _ => keys.get(r, c).clone(),
            })
            .collect();
        out.push(Group {
            labels,
            rows: vec![r],
        });
    }
    if flat {
        // By the columns named, in that order; the others stay as they are.
        out.sort_by(|a, b| {
            order
                .columns
                .iter()
                .map(|(c, down)| {
                    let o = sort_for(&a.labels[*c], &b.labels[*c]);
                    if *down { o.reverse() } else { o }
                })
                .find(|o| *o != Ordering::Equal)
                .unwrap_or(Ordering::Equal)
        });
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
    /// What stands above its results where there are several.
    name: Value,
    /// Whether it is a `LAMBDA`, which has no name of its own.
    own: bool,
    /// Whether it takes a single argument. `LARGE` does not.
    fits: bool,
    /// Whether it also takes what its values are a part of, as PERCENTOF.
    shares: bool,
}

impl Function {
    fn new(v: &Value) -> R<Self> {
        if let Value::Err(e) = v {
            return Err((*e).into());
        }
        let call = lambda(v)?;
        let mut fits = true;
        let (name, takes) = match &*call.body {
            Expr::Func(name) => {
                let takes = if name == "PERCENTOF" { 2 } else { 1 };
                if let Some(d) = super::lookup(name) {
                    if d.max == 0 {
                        return Err(no_value());
                    }
                    fits = usize::from(d.min) <= takes;
                }
                (Some(name.to_string()), takes)
            }
            _ => (None, call.params.iter().filter(|p| !p.1).count()),
        };
        if !(1..=2).contains(&takes) {
            return Err(no_value());
        }
        Ok(Function {
            call,
            own: name.is_none(),
            name: Value::text(name.as_deref().unwrap_or("CUSTOM")),
            shares: takes == 2,
            fits,
        })
    }

    /// What it gives for some values out of `whole`.
    fn of(&self, cx: &mut Cx, some: Value, whole: Option<&Value>) -> R<Value> {
        if !self.fits {
            return Ok(Value::Err(ErrKind::Value));
        }
        let mut args = vec![some];
        if self.shares {
            let whole = whole.ok_or_else(|| open_question("for shares here"))?;
            if let Value::Array(a) = whole {
                cx.eng.tick(a.data.len() as u64)?;
            }
            args.push(whole.clone());
        }
        match cx.apply_lambda(&self.call, args)? {
            // Arrays are none even with a single value.
            Value::Array(_) | Value::Lambda(_) | Value::Ref(_) | Value::Refs(_) => {
                Ok(Value::Err(ErrKind::Value))
            }
            v => Ok(v),
        }
    }
}

/// The functions and how they stand.
struct Functions {
    list: Vec<Function>,
    /// Whether their results stand below each other.
    stacked: bool,
    /// Whether their names show.
    named: bool,
}

fn functions(v: &Value) -> R<Functions> {
    let a = match v {
        Value::Array(a) if a.several() => a,
        v => {
            return Ok(Functions {
                list: vec![Function::new(v)?],
                stacked: false,
                named: false,
            });
        }
    };
    if a.height().max(a.cols) > 100 {
        return Err(Stop::Unknown(
            "Heseb calculates this with up to 100 functions".into(),
        ));
    }
    if a.more > 0 {
        return Err(open_question("for functions over empty rows"));
    }
    let is = |r: usize, c: usize| matches!(a.get(r, c), Value::Lambda(_));
    let line = |stacked: bool, at: usize| -> Vec<&Value> {
        if stacked {
            (0..a.rows).map(|r| a.get(r, at)).collect()
        } else {
            (0..a.cols).map(|c| a.get(at, c)).collect()
        }
    };
    let all = |v: &[&Value]| v.iter().all(|v| matches!(v, Value::Lambda(_)));
    let any = |v: &[&Value]| v.iter().any(|v| matches!(v, Value::Lambda(_)));
    // The functions, or the functions and beside them their names.
    let (stacked, names) = if a.cols == 1 && (1..a.rows).all(|r| is(r, 0)) {
        (true, None)
    } else if a.rows == 1 && (1..a.cols).all(|c| is(0, c)) {
        (false, None)
    } else if a.rows > 1 && all(&line(false, 0)) && !any(&line(false, 1)) {
        (false, Some(line(false, 1)))
    } else if a.cols > 1 && all(&line(true, 0)) && !any(&line(true, 1)) {
        (true, Some(line(true, 1)))
    } else {
        return Err(no_value());
    };
    let mut list: Vec<Function> = line(stacked, 0)
        .into_iter()
        .map(Function::new)
        .collect::<R<_>>()?;
    if let Some(names) = names {
        for (f, name) in list.iter_mut().zip(names) {
            if matches!(name, Value::Empty | Value::Err(_)) {
                return Err(open_question("for functions with such names"));
            }
            f.name = name.clone();
        }
    } else if list.iter().filter(|f| f.own).count() > 1 {
        for (i, f) in list.iter_mut().filter(|f| f.own).enumerate() {
            f.name = Value::text(format!("CUSTOM{}", i + 1));
        }
    }
    Ok(Functions {
        list,
        stacked,
        named: true,
    })
}

/// In which order the groups stand.
struct Order {
    /// The columns of keys to sort by, and whether from the last to the first.
    columns: Vec<(usize, bool)>,
    /// The result to sort by instead.
    result: Option<(usize, bool)>,
}

/// Reads the order for so many columns of keys and of results.
fn sorting(cx: &Cx, v: Option<&Value>, keys: usize, results: usize) -> R<Order> {
    let mut out = Order {
        columns: Vec::new(),
        result: None,
    };
    let Some(v) = v.filter(|v| !matches!(v, Value::Empty)) else {
        return Ok(out);
    };
    let list = cx.array(v)?;
    if list.rows > 1 && list.cols > 1 {
        return Err(no_value());
    }
    if matches!(v, Value::Text(_) | Value::Bool(_)) {
        return Err(no_value());
    }
    for one in &list.data {
        let n = chosen(cx, Some(one), 0)?;
        let i = usize::try_from(n.unsigned_abs()).unwrap_or(usize::MAX);
        if i == 0 || i > keys + results {
            return Err(no_value());
        }
        if i > keys {
            if list.data.len() > 1 {
                return Err(no_value());
            }
            out.result = Some((i - keys - 1, n < 0));
        } else if out.columns.iter().any(|(c, _)| *c == i - 1) {
            return Err(no_value());
        } else {
            out.columns.push((i - 1, n < 0));
        }
    }
    Ok(out)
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
    /// Which of the groups one level above it lies in.
    parent: usize,
    /// Whether it is the total of everything.
    total: bool,
}

/// What is asked for along one side.
struct Ask<'a> {
    keys: &'a Array,
    order: Option<&'a Value>,
    totals: Option<&'a Value>,
    /// Whether the groups go by their results where that is asked for.
    by_result: bool,
    /// Whether these are the columns of a pivot. Those go by their first
    /// result only, and on the levels that have totals.
    across: bool,
    flat: bool,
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

/// What the results by which one side is sorted are shares of.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Base {
    All,
    Itself,
    Parent,
}

/// What is counted.
struct Data<'a> {
    values: &'a Array,
    functions: &'a Functions,
    /// Which function is for which column of values.
    units: &'a [(usize, usize)],
    rows: &'a [usize],
    base: Base,
}

impl Data<'_> {
    /// How many results there are to sort by.
    fn results(&self, across: bool) -> usize {
        if across || self.functions.stacked {
            1
        } else {
            self.units.len()
        }
    }

    /// Puts groups next to each other in the order of their results. Those
    /// with the same result stay as they are.
    fn sort<T>(
        &self,
        cx: &mut Cx,
        list: Vec<T>,
        rows: impl Fn(&T) -> Vec<usize>,
        by: (usize, bool),
        all: &Value,
    ) -> R<Vec<T>> {
        let (f, v) = self.units[by.0];
        let mut parent = Vec::new();
        if self.base == Base::Parent && self.functions.list[f].shares {
            parent = list.iter().flat_map(&rows).collect();
            parent.sort_unstable();
        }
        let parent = part(cx, self.values, v, &parent)?;
        let mut out: Vec<(T, Value)> = Vec::with_capacity(list.len());
        for g in list {
            let some = part(cx, self.values, v, &rows(&g))?;
            let whole = match self.base {
                Base::All => all.clone(),
                Base::Itself => some.clone(),
                Base::Parent => parent.clone(),
            };
            let result = self.functions.list[f].of(cx, some, Some(&whole))?;
            out.push((g, result));
        }
        cx.eng.tick(sort_cost(out.iter().map(|g| &g.1)))?;
        out.sort_by(|a, b| {
            let o = sort_for(&a.1, &b.1);
            if by.1 { o.reverse() } else { o }
        });
        Ok(out.into_iter().map(|g| g.0).collect())
    }
}

/// The rows of several groups together.
fn joined(list: &[Group]) -> Vec<usize> {
    let mut rows: Vec<usize> = list.iter().flat_map(|g| g.rows.iter().copied()).collect();
    rows.sort_unstable();
    rows
}

/// The groups that share their first labels, up to a level.
fn runs(list: Vec<Group>, level: usize) -> Vec<Vec<Group>> {
    let mut out: Vec<Vec<Group>> = Vec::new();
    for g in list {
        match out.last_mut() {
            Some(run) if run[0].labels[level] == g.labels[level] => run.push(g),
            _ => out.push(vec![g]),
        }
    }
    out
}

/// The lines along one side, in their order, and the groups they lie in. The
/// first of these is everything.
struct Side {
    lines: Vec<Line>,
    parents: Vec<Vec<usize>>,
}

/// How the groups of a side are put in order and added up.
struct How {
    totals: Totals,
    by: Option<(usize, bool)>,
    /// All values of the column to sort by.
    all: Value,
    across: bool,
}

impl Side {
    /// A side without groups.
    fn whole(rows: &[usize]) -> Self {
        Side {
            lines: vec![Line {
                labels: Vec::new(),
                rows: rows.to_vec(),
                parent: 0,
                total: false,
            }],
            parents: vec![rows.to_vec()],
        }
    }

    fn new(cx: &mut Cx, ask: &Ask, data: &Data) -> R<Self> {
        let levels = ask.keys.cols;
        if levels > 64 {
            return Err(Stop::Unknown(
                "Heseb calculates this with up to 64 levels of groups".into(),
            ));
        }
        let order = sorting(cx, ask.order, levels, data.results(ask.across))?;
        let totals = totals(cx, ask.totals, levels, order.result.is_some(), ask.flat)?;
        let mut leaves = groups(cx, ask.keys, data.rows, &order, ask.flat)?;
        let mut side = Side {
            lines: Vec::with_capacity(leaves.len() + 2),
            parents: vec![data.rows.to_vec()],
        };
        let by = order.result.filter(|_| ask.by_result);
        if ask.flat {
            if let Some(by) = by {
                // Where the results are the same, the first groups of the
                // level above lead, then the second ones, and so on.
                let mut place = 0usize;
                let mut before: Option<Vec<Value>> = None;
                let mut placed: Vec<(usize, Group)> = Vec::with_capacity(leaves.len());
                for g in leaves {
                    let above = &g.labels[..levels - 1];
                    if before.as_deref() == Some(above) {
                        place += 1;
                    } else {
                        place = 0;
                        before = Some(above.to_vec());
                    }
                    placed.push((place, g));
                }
                placed.sort_by_key(|(place, _)| *place);
                leaves = placed.into_iter().map(|(_, g)| g).collect();
                let all = part(cx, data.values, data.units[by.0].1, data.rows)?;
                leaves = data.sort(cx, leaves, |g| g.rows.clone(), by, &all)?;
            }
            side.lines.extend(leaves.into_iter().map(|g| Line {
                labels: g.labels,
                rows: g.rows,
                parent: 0,
                total: false,
            }));
        } else {
            let all = match by {
                Some(by) => part(cx, data.values, data.units[by.0].1, data.rows)?,
                None => Value::Empty,
            };
            side.level(
                cx,
                data,
                leaves,
                0,
                0,
                &How {
                    totals,
                    by,
                    all,
                    across: ask.across,
                },
            )?;
        }
        if totals.depth > 0 {
            let name = if totals.depth > 1 {
                "Grand Total"
            } else {
                "Total"
            };
            let mut labels = vec![Value::text(""); levels];
            labels[0] = Value::text(name);
            let all = Line {
                labels,
                rows: data.rows.to_vec(),
                parent: 0,
                total: true,
            };
            let at = if totals.first { 0 } else { side.lines.len() };
            side.lines.insert(at, all);
        }
        cx.eng.tick(side.lines.len() as u64 * levels as u64)?;
        Ok(side)
    }

    /// The groups of one level within one of the level above.
    fn level(
        &mut self,
        cx: &mut Cx,
        data: &Data,
        list: Vec<Group>,
        level: usize,
        parent: usize,
        how: &How,
    ) -> R<()> {
        let totals = how.totals;
        cx.eng.tick(list.len() as u64 + 1)?;
        let levels = list[0].labels.len();
        let mut runs = runs(list, level);
        let sorts = !how.across || level + 1 == levels || totals.depth > level + 1;
        if let Some(by) = how.by.filter(|_| sorts) {
            runs = data.sort(cx, runs, |run| joined(run), by, &how.all)?;
        }
        for run in runs {
            if level + 1 == levels {
                // The last level has one group for each label.
                self.lines.extend(run.into_iter().map(|g| Line {
                    labels: g.labels,
                    rows: g.rows,
                    parent,
                    total: false,
                }));
                continue;
            }
            let rows = joined(&run);
            cx.eng.tick(rows.len() as u64)?;
            let total = (totals.depth > level + 1).then(|| Line {
                labels: (0..levels)
                    .map(|c| {
                        if c <= level {
                            run[0].labels[c].clone()
                        } else {
                            Value::text("")
                        }
                    })
                    .collect(),
                rows: rows.clone(),
                parent,
                total: false,
            });
            self.parents.push(rows);
            let id = self.parents.len() - 1;
            let at = self.lines.len();
            self.level(cx, data, run, level + 1, id, how)?;
            if let Some(total) = total {
                let at = if totals.first { at } else { self.lines.len() };
                self.lines.insert(at, total);
            }
        }
        Ok(())
    }
}

/// The headers of the columns of some data, as they are or made up.
fn header(of: &Array, col: usize, heads: Heads, made: &str) -> Value {
    if heads == Heads::Made {
        return Value::text(format!("{made} {}", col + 1));
    }
    of.get(0, col).clone()
}

/// Where the rows of the data go along sets of them: for each row the sets.
fn along<'a>(sets: impl Iterator<Item = &'a [usize]>, height: usize) -> Vec<Vec<u32>> {
    let mut out = vec![Vec::new(); height];
    for (i, rows) in sets.enumerate() {
        for r in rows {
            out[*r].push(i as u32);
        }
    }
    out
}

/// The rows of a line, sorted into the sets along the other side.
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
/// them, and for each crossing the results.
struct Table<'a> {
    down: Option<Ask<'a>>,
    across: Option<Ask<'a>>,
    values: &'a Array,
    functions: &'a Value,
    headers: Option<&'a Value>,
    filter: Option<&'a Value>,
    whole: Whole,
    /// Whether there are values at all. Without them only the groups show.
    valued: bool,
}

/// The groups alone, for where no values are given.
fn labels(t: &Table, rows: &Side, cols: &Side, heads: Heads) -> R<Value> {
    let mut out: Vec<Vec<Value>> = Vec::new();
    let blank = || Value::text("");
    let wide = match (&t.down, &t.across) {
        (None, None) => return Err(no_value()),
        (Some(_), None) => 0,
        (_, Some(_)) if heads == Heads::None => cols.lines.len(),
        (_, Some(_)) => return Err(open_question("for headers without values")),
    };
    let left = t.down.as_ref().map_or(0, |d| d.keys.cols);
    bounded(rows.lines.len() + cols.lines.len(), left + wide)?;
    for level in 0..t.across.as_ref().map_or(0, |a| a.keys.cols) {
        let mut row = vec![blank(); left];
        row.extend(cols.lines.iter().map(|c| c.labels[level].clone()));
        out.push(row);
    }
    if let Some(down) = &t.down {
        if heads != Heads::None {
            let names = (0..left).map(|c| header(down.keys, c, heads, "Row Field"));
            out.push(names.collect());
        }
        for line in &rows.lines {
            let mut row = line.labels.clone();
            row.resize(left + wide, blank());
            out.push(row);
        }
    }
    Ok(finish(out))
}

/// As many places without values as there are keys.
fn no_values(keys: [Option<&Array>; 2]) -> R<Arc<Array>> {
    let rows = keys.into_iter().flatten().map(|k| k.rows).next();
    let rows = rows.ok_or_else(no_value)?;
    Ok(Arc::new(Array::column(vec![Value::Empty; rows])))
}

fn table(cx: &mut Cx, t: &Table) -> R<Value> {
    let values = t.values;
    let functions = functions(t.functions)?;
    let (fs, vs) = (functions.list.len(), values.cols);
    for side in [&t.down, &t.across].into_iter().flatten() {
        if side.keys.rows != values.rows {
            return Err(no_value());
        }
    }
    // Every function for the one column, the one function for every column, or
    // each for its own.
    let units: Vec<(usize, usize)> = match (fs, vs) {
        (_, 1) => (0..fs).map(|f| (f, 0)).collect(),
        (1, _) => (0..vs).map(|v| (0, v)).collect(),
        _ if fs == vs => (0..fs).map(|i| (i, i)).collect(),
        _ => return Err(no_value()),
    };
    let stacked = functions.stacked;
    let src = source(cx, values, t.headers, t.filter, fs > 1 && !stacked)?;
    let data = |base: Base| Data {
        values,
        functions: &functions,
        units: &units,
        rows: &src.rows,
        base,
    };
    // Totals of several columns under one function stay empty.
    let bare = fs == 1 && vs > 1;
    if bare && stacked && (t.down.is_some() || src.heads != Heads::None) {
        return Err(Stop::Unknown(
            "Excel puts the results of one function beside its name in wrong places where there are several columns of values; write VSTACK instead of HSTACK here".into(),
        ));
    }
    let subtotals = |ask: &Ask| {
        ask.totals.is_some_and(|v| {
            !matches!(v, Value::Num(n) if n.abs() <= 1.0) && !matches!(v, Value::Empty)
        })
    };
    if bare && t.across.as_ref().is_some_and(subtotals) {
        return Err(Stop::Unknown(
            "Excel puts subtotals of several columns under one function in wrong places".into(),
        ));
    }
    let rows = match &t.down {
        Some(ask) => {
            let base = match t.whole {
                Whole::Column | Whole::All => Base::All,
                Whole::Row | Whole::ParentColumn => Base::Itself,
                Whole::ParentRow => Base::Parent,
            };
            Side::new(cx, ask, &data(base))?
        }
        None => Side::whole(&src.rows),
    };
    let cols = match &t.across {
        Some(ask) => {
            let base = match t.whole {
                Whole::Row | Whole::All => Base::All,
                Whole::Column | Whole::ParentRow => Base::Itself,
                Whole::ParentColumn => Base::Parent,
            };
            Side::new(cx, ask, &data(base))?
        }
        None => Side::whole(&src.rows),
    };
    // Without rows of groups, the headers of stacked values stand beside them.
    let beside = stacked && t.down.is_none() && vs > 1 && src.heads != Heads::None;
    let left =
        t.down.as_ref().map_or(0, |d| d.keys.cols) + usize::from(stacked) + usize::from(beside);
    let levels = t.across.as_ref().map_or(0, |a| a.keys.cols);
    let (wide, high) = if stacked {
        (1, units.len())
    } else {
        (units.len(), 1)
    };
    if !t.valued {
        return labels(t, &rows, &cols, src.heads);
    }
    let width = left + cols.lines.len() * wide;
    bounded(rows.lines.len() * high + levels + 3, width)?;
    let blank = || Value::text("");
    let mut out: Vec<Vec<Value>> = Vec::new();

    // The headers.
    if let Some(across) = t.across.as_ref().filter(|_| src.heads != Heads::None) {
        let mut row = vec![blank(); width];
        let mut names = Vec::with_capacity(levels);
        for c in 0..levels {
            let name = cx.text(&header(across.keys, c, src.heads, "Column Field"))?;
            if !name.is_empty() {
                names.push(name.to_string());
            }
        }
        row[left] = Value::text(names.join("; "));
        out.push(row);
    }
    for level in 0..levels {
        let mut row = vec![blank(); left];
        for c in &cols.lines {
            row.extend((0..wide).map(|_| c.labels[level].clone()));
        }
        out.push(row);
    }
    if functions.named && !stacked {
        let mut row = vec![blank(); left];
        for _ in &cols.lines {
            row.extend(units.iter().map(|(f, _)| functions.list[*f].name.clone()));
        }
        out.push(row);
    }
    if src.heads != Heads::None && !beside {
        let mut row = Vec::with_capacity(width);
        if let Some(down) = &t.down {
            for c in 0..down.keys.cols {
                row.push(header(down.keys, c, src.heads, "Row Field"));
            }
        }
        row.resize(left, blank());
        let names: Vec<Value> = units[..wide]
            .iter()
            .map(|(_, v)| header(values, *v, src.heads, "Value"))
            .collect();
        for _ in &cols.lines {
            row.extend(names.iter().cloned());
        }
        out.push(row);
    }

    // The results.
    let place = along(cols.lines.iter().map(|c| c.rows.as_slice()), values.rows);
    let shares = functions.list.iter().any(|f| f.shares);
    let parent_place = match t.whole {
        Whole::ParentColumn if shares => along(cols.parents.iter().map(Vec::as_slice), values.rows),
        _ => Vec::new(),
    };
    // The wholes of the columns, for each column of values.
    let mut whole_of: Vec<Value> = Vec::new();
    if shares && matches!(t.whole, Whole::Column | Whole::All) {
        for (i, c) in cols.lines.iter().enumerate() {
            for v in 0..vs {
                whole_of.push(match t.whole {
                    Whole::Column => part(cx, values, v, &c.rows)?,
                    // The same for every column.
                    _ if i > 0 => whole_of[v].clone(),
                    _ => part(cx, values, v, &src.rows)?,
                });
            }
        }
    }
    // The groups above the rows, cut into the columns once for all of theirs.
    let mut above: BTreeMap<usize, Vec<Vec<usize>>> = BTreeMap::new();
    for line in &rows.lines {
        let cells = cut(cx, &line.rows, &place, cols.lines.len())?;
        let mut wholes: Vec<Vec<usize>> = Vec::new();
        if !parent_place.is_empty() {
            wholes = cut(cx, &line.rows, &parent_place, cols.parents.len())?;
        }
        if shares && t.whole == Whole::ParentRow && !above.contains_key(&line.parent) {
            let sets = cut(cx, &rows.parents[line.parent], &place, cols.lines.len())?;
            above.insert(line.parent, sets);
        }
        let mut results: Vec<Vec<Value>> = vec![Vec::with_capacity(width); high];
        for (c, cell) in cells.iter().enumerate() {
            let total = bare
                && if stacked {
                    line.total
                } else {
                    cols.lines[c].total
                };
            for (i, (f, v)) in units.iter().enumerate() {
                let to = &mut results[if stacked { i } else { 0 }];
                if cell.is_empty() || total {
                    to.push(blank());
                    continue;
                }
                let f = &functions.list[*f];
                let whole = match t.whole {
                    _ if !f.shares => None,
                    Whole::Column | Whole::All => Some(whole_of[c * vs + v].clone()),
                    Whole::Row => Some(part(cx, values, *v, &line.rows)?),
                    Whole::ParentColumn => {
                        // A total is the whole of itself.
                        Some(part(cx, values, *v, &wholes[cols.lines[c].parent])?)
                    }
                    Whole::ParentRow => Some(part(cx, values, *v, &above[&line.parent][c])?),
                };
                let some = part(cx, values, *v, cell)?;
                to.push(f.of(cx, some, whole.as_ref())?);
            }
        }
        for (i, r) in results.into_iter().enumerate() {
            let mut row = line.labels.clone();
            if stacked {
                row.push(functions.list[units[i].0].name.clone());
            }
            if beside {
                row.push(header(values, units[i].1, src.heads, "Value"));
            }
            row.extend(r);
            out.push(row);
        }
    }
    Ok(finish(out))
}

/// Errors that stand where a list should.
fn no_errors(lists: &[Value]) -> R<()> {
    match lists.iter().find(|v| v.is_err()) {
        Some(Value::Err(e)) => Err((*e).into()),
        _ => Ok(()),
    }
}

fn group_by(cx: &mut Cx, a: &[Value]) -> R<Value> {
    no_errors(&a[..2])?;
    let flat = match chosen(cx, a.get(7), 0)? {
        0 => false,
        1 => true,
        _ => return Err(no_value()),
    };
    let keys = match &a[0] {
        // There is nothing to put in order or to add up.
        Value::Empty if !missing(a.get(4)) || !missing(a.get(5)) => return Err(no_value()),
        Value::Empty => None,
        v => Some(cx.array(v)?),
    };
    let valued = !matches!(a[1], Value::Empty);
    let values = if valued {
        cx.array(&a[1])?
    } else {
        no_values([keys.as_deref(), None])?
    };
    let down = keys.as_deref().map(|keys| Ask {
        keys,
        order: a.get(5),
        totals: a.get(4),
        by_result: valued,
        across: false,
        flat,
    });
    table(
        cx,
        &Table {
            down,
            across: None,
            values: &values,
            functions: &a[2],
            headers: a.get(3),
            filter: a.get(6),
            whole: Whole::All,
            valued,
        },
    )
}

fn pivot_by(cx: &mut Cx, a: &[Value]) -> R<Value> {
    no_errors(&a[..3])?;
    let side = |cx: &Cx, v: &Value| match v {
        Value::Empty => Ok::<_, Stop>(None),
        v => cx.array(v).map(Some),
    };
    let (down, across) = (side(cx, &a[0])?, side(cx, &a[1])?);
    // There is nothing to put in order or to add up on a side without groups.
    let asks = |i: usize| !missing(a.get(i)) || !missing(a.get(i + 1));
    if down.is_none() && asks(5) || across.is_none() && asks(7) {
        return Err(no_value());
    }
    let valued = !matches!(a[2], Value::Empty);
    let values = if valued {
        cx.array(&a[2])?
    } else {
        no_values([down.as_deref(), across.as_deref()])?
    };
    let whole = match chosen(cx, a.get(10), 0)? {
        0 => Whole::Column,
        1 => Whole::Row,
        2 => Whole::All,
        3 => Whole::ParentColumn,
        4 => Whole::ParentRow,
        _ => return Err(no_value()),
    };
    // The rows go by their totals, and only where there are some.
    let sums = across.is_none() || chosen(cx, a.get(7), 1)? != 0;
    let table_of = Table {
        down: down.as_deref().map(|keys| Ask {
            keys,
            order: a.get(6),
            totals: a.get(5),
            by_result: sums && valued,
            across: false,
            flat: false,
        }),
        across: across.as_deref().map(|keys| Ask {
            keys,
            order: a.get(8),
            totals: a.get(7),
            by_result: valued,
            across: true,
            flat: false,
        }),
        values: &values,
        functions: &a[3],
        headers: a.get(4),
        filter: a.get(9),
        whole,
        valued,
    };
    table(cx, &table_of)
}

/// The functions of this module.
pub const FUNCS: &[FuncDef] = &[
    func_a("GROUPBY", 3, 8, 0b1001_1000, group_by),
    func_a("PIVOTBY", 4, 11, 0b100_1011_0000, pivot_by),
];
