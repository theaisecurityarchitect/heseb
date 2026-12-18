//! Questions about values, and the logical functions that calculate all
//! their arguments.

use super::{ALL, FuncDef, MANY, NONE, func, func_e};
use crate::formula::ast::ErrKind;
use crate::formula::engine::R;
use crate::formula::eval::{Cx, to_bool};
use crate::formula::value::Value;

fn is(test: fn(&Value) -> bool) -> impl Fn(&mut Cx, &[Value]) -> R<Value> {
    move |cx, a| Ok(Value::Bool(test(&cx.scalar(&a[0])?)))
}

/// The truth values of the arguments: in ranges only booleans and numbers
/// count.
fn logicals(cx: &Cx, a: &[Value]) -> R<Vec<bool>> {
    let mut out = Vec::new();
    for arg in a {
        cx.each(arg, &mut |v, from_range| {
            match v {
                Value::Bool(b) => out.push(*b),
                Value::Num(n) => out.push(*n != 0.0),
                Value::Err(e) => return Err((*e).into()),
                Value::Empty => {}
                Value::Text(_) if from_range => {}
                other => out.push(to_bool(other)?),
            }
            Ok(())
        })?;
    }
    if out.is_empty() {
        return Err(ErrKind::Value.into());
    }
    Ok(out)
}

pub const FUNCS: &[FuncDef] = &[
    func("AND", 1, MANY, NONE, |cx, a| {
        Ok(Value::Bool(logicals(cx, a)?.iter().all(|b| *b)))
    }),
    func("OR", 1, MANY, NONE, |cx, a| {
        Ok(Value::Bool(logicals(cx, a)?.iter().any(|b| *b)))
    }),
    func("XOR", 1, MANY, NONE, |cx, a| {
        Ok(Value::Bool(
            logicals(cx, a)?.iter().filter(|b| **b).count() % 2 == 1,
        ))
    }),
    func("NOT", 1, 1, ALL, |cx, a| {
        Ok(Value::Bool(!cx.boolean(&a[0])?))
    }),
    func("TRUE", 0, 0, ALL, |_, _| Ok(Value::Bool(true))),
    func("FALSE", 0, 0, ALL, |_, _| Ok(Value::Bool(false))),
    func("NA", 0, 0, ALL, |_, _| Ok(Value::Err(ErrKind::NA))),
    func_e("ISBLANK", 1, 1, ALL, |cx, a| {
        is(|v| matches!(v, Value::Empty))(cx, a)
    }),
    func_e("ISNUMBER", 1, 1, ALL, |cx, a| {
        is(|v| matches!(v, Value::Num(_)))(cx, a)
    }),
    func_e("ISTEXT", 1, 1, ALL, |cx, a| {
        is(|v| matches!(v, Value::Text(_)))(cx, a)
    }),
    func_e("ISNONTEXT", 1, 1, ALL, |cx, a| {
        is(|v| !matches!(v, Value::Text(_)))(cx, a)
    }),
    func_e("ISLOGICAL", 1, 1, ALL, |cx, a| {
        is(|v| matches!(v, Value::Bool(_)))(cx, a)
    }),
    func_e("ISERROR", 1, 1, ALL, |cx, a| is(Value::is_err)(cx, a)),
    func_e("ISERR", 1, 1, ALL, |cx, a| {
        is(|v| matches!(v, Value::Err(e) if *e != ErrKind::NA))(cx, a)
    }),
    func_e("ISNA", 1, 1, ALL, |cx, a| {
        is(|v| matches!(v, Value::Err(ErrKind::NA)))(cx, a)
    }),
    func_e("ISREF", 1, 1, NONE, |_, a| {
        Ok(Value::Bool(matches!(a[0], Value::Ref(_) | Value::Refs(_))))
    }),
    func_e("ISFORMULA", 1, 1, NONE, |cx, a| match &a[0] {
        Value::Ref(r) => Ok(Value::Bool(
            cx.eng.sheets[r.sheet as usize]
                .slot(r.range.r1, r.range.c1)
                .is_some_and(|s| s.formula.is_some()),
        )),
        Value::Err(e) => Ok(Value::Err(*e)),
        _ => Err(ErrKind::Value.into()),
    }),
    func_e("ISOMITTED", 1, 1, NONE, |_, a| {
        Ok(Value::Bool(matches!(a[0], Value::Empty)))
    }),
    func("ISEVEN", 1, 1, ALL, |cx, a| {
        Ok(Value::Bool(cx.num(&a[0])?.trunc() % 2.0 == 0.0))
    }),
    func("ISODD", 1, 1, ALL, |cx, a| {
        Ok(Value::Bool(cx.num(&a[0])?.trunc() % 2.0 != 0.0))
    }),
    func_e("ERROR.TYPE", 1, 1, ALL, |cx, a| match cx.scalar(&a[0])? {
        Value::Err(e) => Ok(Value::Num(f64::from(e.code()))),
        _ => Err(ErrKind::NA.into()),
    }),
    func_e("TYPE", 1, 1, NONE, |cx, a| {
        Ok(Value::Num(match &a[0] {
            Value::Array(_) => 64.0,
            Value::Ref(r) if r.range.area() > 1 => 64.0,
            Value::Refs(_) => 16.0,
            other => match cx.scalar(other)? {
                Value::Num(_) | Value::Empty => 1.0,
                Value::Text(_) => 2.0,
                Value::Bool(_) => 4.0,
                Value::Err(_) => 16.0,
                _ => 128.0,
            },
        }))
    }),
    func("N", 1, 1, ALL, |cx, a| {
        Ok(Value::Num(match cx.scalar(&a[0])? {
            Value::Num(n) => n,
            Value::Bool(b) => f64::from(u8::from(b)),
            _ => 0.0,
        }))
    }),
    func("SHEET", 0, 1, NONE, |cx, a| match a.first() {
        None => Ok(Value::Num(f64::from(cx.sheet) + 1.0)),
        Some(Value::Ref(r)) => Ok(Value::Num(f64::from(r.sheet) + 1.0)),
        Some(Value::Text(name)) => match cx.eng.sheet_by_name(name) {
            Some(i) => Ok(Value::Num(f64::from(i) + 1.0)),
            None => Err(ErrKind::NA.into()),
        },
        Some(Value::Err(e)) => Ok(Value::Err(*e)),
        _ => Err(ErrKind::NA.into()),
    }),
    func("SHEETS", 0, 1, NONE, |cx, a| match a.first() {
        None => Ok(Value::Num(cx.eng.sheets.len() as f64)),
        Some(Value::Ref(_)) => Ok(Value::Num(1.0)),
        Some(Value::Refs(areas)) => {
            let mut sheets: Vec<u32> = areas.iter().map(|x| x.sheet).collect();
            sheets.sort_unstable();
            sheets.dedup();
            Ok(Value::Num(sheets.len() as f64))
        }
        Some(Value::Err(e)) => Ok(Value::Err(*e)),
        _ => Err(ErrKind::Value.into()),
    }),
];
