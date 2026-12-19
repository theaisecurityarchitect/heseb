//! The database functions: a table, one of its columns, and a range with
//! conditions under the names of columns.

use std::sync::Arc;

use super::criteria::Criteria;
use super::stat::variance;
use super::{FuncDef, NONE, func};
use crate::formula::ast::ErrKind;
use crate::formula::engine::{R, Stop};
use crate::formula::eval::{Cx, finite, to_text};
use crate::formula::value::{Array, Value};

fn ok(n: f64) -> R<Value> {
    Ok(Value::Num(finite(n)?))
}

fn same_name(a: &Value, b: &str) -> bool {
    to_text(a).is_ok_and(|a| a.trim().to_lowercase() == b.trim().to_lowercase())
}

/// The values of the field in the rows that meet the conditions. Without a
/// field, `TRUE` for each such row.
fn chosen(cx: &Cx, a: &[Value]) -> R<Vec<Value>> {
    let table: Arc<Array> = cx.array(&a[0])?;
    let conditions: Arc<Array> = cx.array(&a[2])?;
    let column = match cx.scalar(&a[1])? {
        Value::Empty => None,
        Value::Text(name) => Some(
            (0..table.cols)
                .find(|c| same_name(table.get(0, *c), &name))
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
    if conditions.rows < 2 {
        return Err(ErrKind::Value.into());
    }
    let mut ways: Vec<Vec<(usize, Criteria)>> = Vec::new();
    for r in 1..conditions.rows {
        let mut way = Vec::new();
        for c in 0..conditions.cols {
            let cell = conditions.get(r, c);
            if matches!(cell, Value::Empty) {
                continue;
            }
            let name = to_text(conditions.get(0, c))?;
            let at = (0..table.cols).find(|k| same_name(table.get(0, *k), &name));
            let Some(at) = at else {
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
        let cost = ways.iter().flatten().map(|(c, t)| t.cost(table.get(r, *c)));
        cx.eng.tick(cost.sum())?;
        let fits = ways
            .iter()
            .any(|w| w.iter().all(|(c, t)| t.matches(table.get(r, *c))));
        if fits {
            out.push(column.map_or(Value::Bool(true), |c| table.get(r, c).clone()));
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
        let all = matches!(cx.scalar(&a[1])?, Value::Empty);
        let v = chosen(cx, a)?;
        ok(v.iter()
            .filter(|v| all || matches!(v, Value::Num(_)))
            .count() as f64)
    }),
    func("DCOUNTA", 3, 3, NONE, |cx, a| {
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
