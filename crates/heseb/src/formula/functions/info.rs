//! Questions about values, and the logical functions that calculate all
//! their arguments.

use super::{ALL, FuncDef, MANY, NONE, func, func_e, open_question};
use crate::addr::{CellRef, Range};
use crate::formula::ast::ErrKind;
use crate::formula::engine::R;
use crate::formula::eval::Cx;
use crate::formula::value::{AreaRef, Value};

fn is(test: fn(&Value) -> bool) -> impl Fn(&mut Cx, &[Value]) -> R<Value> {
    move |cx, a| Ok(Value::Bool(test(&cx.scalar(&a[0])?)))
}

/// The truth values of the arguments: in ranges only booleans and numbers
/// count.
fn logicals(cx: &Cx, a: &[Value]) -> R<Vec<bool>> {
    let mut out = Vec::new();
    for arg in a {
        cx.each(arg, &mut |v, _| {
            match v {
                Value::Bool(b) => out.push(*b),
                Value::Num(n) => out.push(*n != 0.0),
                Value::Err(e) => return Err((*e).into()),
                // An argument left out is a FALSE.
                Value::Empty if matches!(arg, Value::Empty) => out.push(false),
                _ => {}
            }
            Ok(())
        })?;
    }
    if out.is_empty() {
        return Err(ErrKind::Value.into());
    }
    Ok(out)
}

/// Whether a number is odd without what is behind its point. Less than the
/// ten-thousandth part of a millionth may lack to a whole one.
fn odd(x: f64) -> bool {
    (x.abs() + 1.0 / 8_589_934_592.0).trunc() % 2.0 != 0.0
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
        Value::Ref(r) => {
            let first = CellRef::new(r.range.r1, r.range.c1);
            Ok(Value::Bool(cx.eng.formula_at(r.sheet, first)?.is_some()))
        }
        Value::Err(e) => Ok(Value::Err(*e)),
        _ => Err(ErrKind::Value.into()),
    }),
    func("ISEVEN", 1, 1, ALL, |cx, a| {
        Ok(Value::Bool(!odd(cx.num(&a[0])?)))
    }),
    func("ISODD", 1, 1, ALL, |cx, a| {
        Ok(Value::Bool(odd(cx.num(&a[0])?)))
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
    func("CELL", 1, 2, 1, |cx, a| {
        let what = cx.text(&a[0])?.to_ascii_lowercase();
        let of = match a.get(1) {
            Some(Value::Ref(r)) => *r,
            Some(Value::Refs(areas)) if !areas.is_empty() => areas[0],
            Some(Value::Err(e)) => return Err((*e).into()),
            Some(_) => return Err(ErrKind::Value.into()),
            None => return Err(open_question("when CELL is not told which cell")),
        };
        let first = Value::Ref(AreaRef {
            sheet: of.sheet,
            range: Range::cell(CellRef::new(of.range.r1, of.range.c1)),
        });
        match what.as_str() {
            "row" => Ok(Value::Num(f64::from(of.range.r1) + 1.0)),
            "col" => Ok(Value::Num(f64::from(of.range.c1) + 1.0)),
            "contents" => cx.scalar(&first),
            "type" => Ok(Value::text(match cx.scalar(&first)? {
                Value::Empty => "b",
                Value::Text(_) => "l",
                _ => "w",
            })),
            "address" if of.sheet == cx.home => {
                let at = CellRef::new(of.range.r1, of.range.c1).to_string();
                let letters = at.trim_end_matches(|c: char| c.is_ascii_digit());
                Ok(Value::text(format!("${letters}${}", &at[letters.len()..])))
            }
            _ => Err(open_question(
                "for this in CELL: it can be told of the row, the column, the contents, the type and the address on the same sheet",
            )),
        }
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
        _ => Err(ErrKind::NA.into()),
    }),
];
