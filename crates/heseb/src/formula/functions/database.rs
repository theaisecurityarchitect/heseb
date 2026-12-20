//! The database functions: a table, one of its columns, and a range with
//! conditions under the names of columns.

use std::collections::HashMap;
use std::sync::Arc;

use super::criteria::Criteria;
use super::stat::variance;
use super::{FuncDef, NONE, func};
use crate::formula::ast::ErrKind;
use crate::formula::engine::{R, Stop};
use crate::formula::eval::{Cx, finite, to_text};
use crate::formula::value::{Array, Value, length};

fn ok(n: f64) -> R<Value> {
    Ok(Value::Num(finite(n)?))
}

/// The columns of a table by the names in its first row.
fn headers(cx: &Cx, table: &Array) -> R<HashMap<String, usize>> {
    let mut out = HashMap::new();
    for c in 0..table.cols {
        let name = table.get(0, c);
        cx.eng.tick(10 + length(name))?;
        if let Ok(name) = to_text(name) {
            out.entry(name.trim().to_lowercase()).or_insert(c);
        }
    }
    Ok(out)
}

/// The values of the field in the rows that meet the conditions. Without a
/// field, `TRUE` for each such row.
fn chosen(cx: &Cx, a: &[Value]) -> R<Vec<Value>> {
    let table: Arc<Array> = cx.long(&a[0])?;
    if let Value::Err(e) = a[2] {
        return Err(e.into());
    }
    // An empty row among them, however many there are, lets all through.
    let conditions: Arc<Array> = cx.long(&a[2])?;
    let names = headers(cx, &table)?;
    let column = match cx.scalar(&a[1])? {
        Value::Empty => None,
        Value::Text(name) => Some(
            *names
                .get(&name.trim().to_lowercase())
                .ok_or(ErrKind::Value)?,
        ),
        other => {
            let n = crate::formula::eval::to_num(&other)?.trunc();
            if n < 1.0 || n > table.cols as f64 {
                return Err(ErrKind::Value.into());
            }
            Some(n as usize - 1)
        }
    };
    // Each row of conditions is one way to be chosen; all in it must hold.
    if conditions.height() < 2 {
        return Err(ErrKind::Value.into());
    }
    let mut ways: Vec<Vec<(usize, Criteria)>> = Vec::new();
    for r in 1..conditions.rows {
        let mut way = Vec::new();
        for c in 0..conditions.cols {
            let cell = conditions.get(r, c);
            cx.eng.tick(10 + length(cell))?;
            if matches!(cell, Value::Empty) {
                continue;
            }
            let name = conditions.get(0, c);
            cx.eng.tick(length(name))?;
            let name = to_text(name)?.trim().to_lowercase();
            let Some(&at) = names.get(&name) else {
                return Err(Stop::Unknown(
                    "a condition stands under a name that is no column, as calculated conditions do"
                        .into(),
                ));
            };
            way.push((at, Criteria::of_database(cell)));
        }
        ways.push(way);
    }
    let tests: usize = ways.iter().map(|w| w.len() + 1).sum();
    cx.eng.tick((table.rows * tests) as u64)?;
    let mut out = Vec::new();
    for r in 1..table.rows {
        let mut work = 0;
        let mut holds = |(c, t): &(usize, Criteria)| t.matches_counted(table.get(r, *c), &mut work);
        let fits = ways.iter().any(|w| w.iter().all(&mut holds));
        cx.eng.tick(work)?;
        if fits {
            let v = column.map_or(Value::Bool(true), |c| table.get(r, c).clone());
            if r + 1 == table.rows && table.more > 0 {
                cx.eng.tick(table.more as u64)?;
                out.extend(std::iter::repeat_n(v.clone(), table.more));
            }
            out.push(v);
        }
    }
    Ok(out)
}

fn numbers(cx: &Cx, a: &[Value]) -> R<Vec<f64>> {
    if matches!(cx.scalar(&a[1])?, Value::Empty) {
        return Err(ErrKind::Value.into());
    }
    let mut out = Vec::new();
    for v in chosen(cx, a)? {
        match v {
            Value::Num(n) => out.push(n),
            Value::Err(e) => return Err(e.into()),
            _ => {}
        }
    }
    Ok(out)
}

/// Whether the field is left out. An empty cell in its place is no field.
fn no_field(cx: &Cx, a: &[Value]) -> R<bool> {
    match (&a[1], cx.scalar(&a[1])?) {
        (Value::Empty, _) => Ok(true),
        (_, Value::Empty) => Err(ErrKind::Value.into()),
        _ => Ok(false),
    }
}

pub const FUNCS: &[FuncDef] = &[
    func("DSUM", 3, 3, NONE, |cx, a| {
        ok(numbers(cx, a)?.iter().sum::<f64>())
    }),
    func("DAVERAGE", 3, 3, NONE, |cx, a| {
        let v = numbers(cx, a)?;
        if v.is_empty() {
            return Err(ErrKind::Div0.into());
        }
        ok(v.iter().sum::<f64>() / v.len() as f64)
    }),
    func("DCOUNT", 3, 3, NONE, |cx, a| {
        let all = no_field(cx, a)?;
        let v = chosen(cx, a)?;
        ok(v.iter()
            .filter(|v| all || matches!(v, Value::Num(_)))
            .count() as f64)
    }),
    func("DCOUNTA", 3, 3, NONE, |cx, a| {
        no_field(cx, a)?;
        ok(chosen(cx, a)?
            .iter()
            .filter(|v| !matches!(v, Value::Empty))
            .count() as f64)
    }),
    func("DGET", 3, 3, NONE, |cx, a| {
        if matches!(cx.scalar(&a[1])?, Value::Empty) {
            return Err(ErrKind::Value.into());
        }
        let mut v = chosen(cx, a)?;
        match (v.pop(), v.is_empty()) {
            (None, _) => Err(ErrKind::Value.into()),
            (Some(_), false) => Err(ErrKind::Num.into()),
            (Some(Value::Empty), true) => ok(0.0),
            (Some(v), true) => Ok(v),
        }
    }),
    func("DMAX", 3, 3, NONE, |cx, a| {
        ok(numbers(cx, a)?.into_iter().reduce(f64::max).unwrap_or(0.0))
    }),
    func("DMIN", 3, 3, NONE, |cx, a| {
        ok(numbers(cx, a)?.into_iter().reduce(f64::min).unwrap_or(0.0))
    }),
    func("DPRODUCT", 3, 3, NONE, |cx, a| {
        let v = numbers(cx, a)?;
        ok(if v.is_empty() {
            0.0
        } else {
            v.iter().product()
        })
    }),
    func("DSTDEV", 3, 3, NONE, |cx, a| {
        ok(variance(&numbers(cx, a)?, true)?.sqrt())
    }),
    func("DSTDEVP", 3, 3, NONE, |cx, a| {
        ok(variance(&numbers(cx, a)?, false)?.sqrt())
    }),
    func("DVAR", 3, 3, NONE, |cx, a| {
        ok(variance(&numbers(cx, a)?, true)?)
    }),
    func("DVARP", 3, 3, NONE, |cx, a| {
        ok(variance(&numbers(cx, a)?, false)?)
    }),
];
