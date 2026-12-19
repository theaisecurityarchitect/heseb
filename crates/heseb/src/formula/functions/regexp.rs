//! The functions that take regular expressions.

use std::sync::Arc;

use super::text::{MAX_TEXT, txt};
use super::{ALL, FuncDef, func, func_a};
use crate::formula::ast::ErrKind;
use crate::formula::engine::{R, Stop};
use crate::formula::eval::Cx;
use crate::formula::regex::{Found, Regex, Template, Unsure, all};
use crate::formula::value::{Array, Value};

/// The steps one search may take. PCRE2 gives up at about as many.
const MAX_STEPS: u64 = 10_000_000;

fn left_to_excel(u: Unsure) -> Stop {
    Stop::Unknown(u.0)
}

/// An optional number, 0 if it is left out.
fn option(cx: &Cx, v: Option<&Value>) -> R<i64> {
    match v {
        None | Some(Value::Empty) => Ok(0),
        Some(v) => cx.int(v),
    }
}

/// The text and the pattern, read.
fn read(cx: &Cx, a: &[Value], case: usize) -> R<(Vec<char>, Arc<Regex>)> {
    let (text, pattern) = (cx.text(&a[0])?, cx.text(&a[1])?);
    let fold = match option(cx, a.get(case))? {
        0 => false,
        1 => true,
        _ => return Err(ErrKind::Value.into()),
    };
    prepared(cx, &text, &pattern, fold)
}

/// Whether the pattern finds something in a text.
pub fn test(cx: &Cx, text: &str, pattern: &str, fold: bool) -> R<bool> {
    let (text, re) = prepared(cx, text, pattern, fold)?;
    Ok(counted(cx, |s| re.find(&text, 0, false, s))?.is_some())
}

fn prepared(cx: &Cx, text: &str, pattern: &str, fold: bool) -> R<(Vec<char>, Arc<Regex>)> {
    cx.eng.tick(text.len() as u64 + pattern.len() as u64 / 8)?;
    let text = text.chars().collect();
    // Most often the same pattern is used for many cells.
    if let Some((p, f, re)) = &*cx.eng.pattern.borrow() {
        if *f == fold && *p == pattern {
            return Ok((text, Arc::clone(re)));
        }
    }
    cx.eng.tick(pattern.len() as u64 * 4)?;
    let re = Arc::new(Regex::new(pattern, fold).map_err(left_to_excel)?);
    cx.eng.tick(re.size() * 4)?;
    *cx.eng.pattern.borrow_mut() = Some((pattern.to_string(), fold, Arc::clone(&re)));
    Ok((text, re))
}

/// Runs a search and counts its steps.
fn counted<T>(cx: &Cx, search: impl FnOnce(&mut u64) -> Result<T, Unsure>) -> R<T> {
    let mut steps = MAX_STEPS;
    let found = search(&mut steps);
    cx.eng.tick((MAX_STEPS - steps) / 4)?;
    found.map_err(left_to_excel)
}

fn piece(text: &[char], (a, b): (usize, usize)) -> Value {
    Value::from(text[a..b].iter().collect::<String>())
}

fn extract(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let mode = option(cx, a.get(2))?;
    if !(0..=2).contains(&mode) {
        return Err(ErrKind::Value.into());
    }
    let (text, re) = read(cx, a, 3)?;
    let data: Vec<Value> = if mode == 1 {
        let found = counted(cx, |s| all(&re, &text, s))?;
        found
            .iter()
            .filter_map(|f| f[0])
            .map(|at| piece(&text, at))
            .collect()
    } else {
        match counted(cx, |s| re.find(&text, 0, false, s))? {
            None => Vec::new(),
            Some(f) if f[0].is_some_and(|(a, b)| a == b) => {
                return Err(super::open_question("for a match that is empty"));
            }
            Some(f) if mode == 0 => f[0].iter().map(|at| piece(&text, *at)).collect(),
            Some(f) => {
                if f.len() == 1 || f.contains(&None) {
                    return Err(super::open_question("for a group that matched nothing"));
                }
                f[1..]
                    .iter()
                    .flatten()
                    .map(|at| piece(&text, *at))
                    .collect()
            }
        }
    };
    if data.is_empty() {
        return Err(ErrKind::NA.into());
    }
    Ok(Array {
        rows: 1,
        cols: data.len(),
        data,
        more: 0,
    }
    .into_value())
}

fn replace(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let which = option(cx, a.get(3))?;
    let (text, re) = read(cx, a, 4)?;
    let with = Template::new(&cx.text(&a[2])?, &re).map_err(left_to_excel)?;
    let found = counted(cx, |s| all(&re, &text, s))?;
    if found.is_empty() {
        return txt(text.into_iter().collect());
    }
    let chosen: &[Found] = if which == 0 {
        &found
    } else {
        let i = match usize::try_from(which.unsigned_abs()) {
            Ok(n) if which > 0 => n.checked_sub(1),
            Ok(n) => found.len().checked_sub(n),
            Err(_) => None,
        };
        match i.and_then(|i| found.get(i)) {
            Some(f) => std::slice::from_ref(f),
            None => {
                return Err(super::open_question("when there are fewer matches"));
            }
        }
    };
    let mut out = Vec::with_capacity(text.len());
    let mut from = 0;
    let mut open = false;
    for f in chosen {
        if open {
            return Err(super::open_question(
                "when the case is not set back with \\E at the end of the replacement",
            ));
        }
        let (start, end) = f[0].unwrap_or((from, from));
        let before = out.len();
        out.extend_from_slice(&text[from..start]);
        open = with
            .write(&text, f, &mut out, MAX_TEXT)
            .map_err(left_to_excel)?;
        cx.eng.tick((out.len() - before) as u64 + with.size())?;
        from = end;
        // Too long for a cell whatever follows.
        if out.len() > MAX_TEXT {
            return Err(ErrKind::Value.into());
        }
    }
    cx.eng.tick(out.len() as u64)?;
    out.extend_from_slice(&text[from..]);
    txt(out.into_iter().collect())
}

/// The functions of this module.
pub const FUNCS: &[FuncDef] = &[
    func("REGEXTEST", 2, 3, ALL, |cx, a| {
        let (text, re) = read(cx, a, 2)?;
        let found = counted(cx, |s| re.find(&text, 0, false, s))?;
        Ok(Value::Bool(found.is_some()))
    }),
    func_a("REGEXEXTRACT", 2, 4, ALL, extract),
    func("REGEXREPLACE", 3, 5, ALL, replace),
];
