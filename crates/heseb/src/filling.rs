//! Data filled into descriptions and instructions, by the words all sister
//! projects share: `data`, `let`, `components`, `{{ }}`, `each`, `if` and
//! `use`. What they mean is the matter of the crate `medu-template`.

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::BTreeSet;
use std::io::Read;

use medu_template as template;
use serde_json::Value;

use crate::build::Limits;
use crate::decode::{MAX_PROBLEMS, Problem, segment};

/// A problem with a template, as Heseb reports its own.
pub(crate) fn problem(p: template::Problem) -> Problem {
    Problem {
        path: p.path,
        message: p.message,
        hint: p.hint,
    }
}

pub(crate) fn problems(all: Vec<template::Problem>) -> Vec<Problem> {
    all.into_iter().take(MAX_PROBLEMS).map(problem).collect()
}

/// The bounds for filling.
pub(crate) fn bounds(limits: &Limits) -> template::Limits {
    template::Limits {
        max_bytes: limits.input_bytes,
        ..template::Limits::default()
    }
}

/// Whether a description asks for data anywhere: in a text, or to repeat or
/// to leave out a part.
pub(crate) fn asks(v: &Value) -> bool {
    if v.get("let").is_some() || v.get("components").is_some() {
        return true;
    }
    let mut stack = vec![v];
    while let Some(v) = stack.pop() {
        match v {
            Value::String(s) if s.contains("{{") => return true,
            Value::Array(list) => {
                let directive = |v: &Value| {
                    matches!(
                        v.get("type").and_then(Value::as_str),
                        Some("each" | "if" | "use")
                    )
                };
                if list.iter().any(directive) {
                    return true;
                }
                stack.extend(list);
            }
            Value::Object(map) => stack.extend(map.values()),
            _ => {}
        }
    }
    false
}

/// The names of the data that tables take their rows from.
pub(crate) fn used(v: &Value) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut stack = vec![v];
    while let Some(v) = stack.pop() {
        match v {
            Value::Array(list) => stack.extend(list),
            Value::Object(map) => {
                if let Some(Value::String(s)) = map.get("from") {
                    out.insert(s.clone());
                }
                stack.extend(map.values());
            }
            _ => {}
        }
    }
    out
}

/// The text of data that is filled in. It is needed as a whole.
pub(crate) fn text_of(
    data: &mut dyn Read,
    beside: usize,
    limits: &Limits,
) -> Result<String, crate::Error> {
    let room = limits.template_bytes.saturating_sub(beside);
    let mut bytes = Vec::new();
    data.take(room as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| crate::Error::Input(format!("the data handed over cannot be read: {e}")))?;
    if bytes.len() > room {
        return Err(too_long(limits.template_bytes));
    }
    String::from_utf8(bytes)
        .map_err(|_| crate::Error::Input("the data handed over is not UTF-8 text".into()))
}

pub(crate) fn too_long(room: usize) -> crate::Error {
    crate::Error::Invalid(vec![Problem {
        path: "/data".into(),
        message: format!(
            "a description with placeholders and its data may have {room} bytes together"
        ),
        hint: Some(
            "larger data can fill tables by \"from\" in a description without placeholders".into(),
        ),
    }])
}

/// What fills: a new workbook, or changes to an existing one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum For {
    Workbook,
    Changes,
}

/// Put before a text from the data that begins as a formula does, until it
/// is known where it has ended up. It is no character, so no text holds it.
const MARK: char = '\u{fdd0}';

/// Where in a formula a text ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot {
    /// In a text, between double quotes.
    Text,
    /// In the name of a sheet, between single quotes.
    Sheet,
    /// Anywhere else.
    Open,
}

fn spot(before: &str) -> Spot {
    let mut spot = Spot::Open;
    let mut brackets = 0usize;
    let mut chars = before.chars();
    while let Some(c) = chars.next() {
        match (spot, c) {
            (Spot::Text, '"') | (Spot::Sheet, '\'') => spot = Spot::Open,
            (Spot::Text | Spot::Sheet, _) => {}
            // The name of a column, in which quotes are like other signs.
            (Spot::Open, '[') => brackets += 1,
            (Spot::Open, ']') => brackets = brackets.saturating_sub(1),
            (Spot::Open, '\'') if brackets > 0 => {
                chars.next();
            }
            (Spot::Open, '"') if brackets == 0 => spot = Spot::Text,
            (Spot::Open, '\'') => spot = Spot::Sheet,
            (Spot::Open, _) => {}
        }
    }
    spot
}

/// Keeps a text from the data a text, wherever a formula may stand.
fn guard<'i>(at: &template::Insertion<'i>, marked: &Cell<bool>) -> Result<Cow<'i, str>, String> {
    let formula = matches!(at.key, "formula" | "total_formula" | "refers");
    if formula || at.before.trim_start().starts_with('=') {
        return match spot(at.before) {
            Spot::Text => Ok(at.text.replace('"', "\"\"").into()),
            Spot::Sheet => Ok(at.text.replace('\'', "''").into()),
            Spot::Open => Err(
                "a text from the data may stand in a formula only between quotation marks, as in =\"Dear {{name}}\"; numbers may stand anywhere"
                    .into(),
            ),
        };
    }
    if at.text.contains(MARK)
        || at.before.trim().is_empty() && at.text.trim_start().starts_with('=')
    {
        marked.set(true);
        return Ok(format!("{MARK}{}", at.text.replace(MARK, "")).into());
    }
    Ok(at.text.into())
}

/// Takes the marks out again. A text from the data that begins with `=` stays
/// a text in a cell; elsewhere it might be read as a formula.
fn unmark(v: &mut Value, path: &mut Vec<String>, cells: bool, out: &mut Vec<Problem>) {
    match v {
        Value::String(s) if s.contains(MARK) => {
            *s = s.replace(MARK, "");
            let text = path.last().is_some_and(|k| k == "text");
            if !cells && !text && s.trim_start().starts_with('=') && out.len() < MAX_PROBLEMS {
                out.push(Problem {
                    path: path.iter().map(|k| format!("/{}", segment(k))).collect(),
                    message:
                        "a text from the data begins with \"=\" and would be read as a formula here"
                            .into(),
                    hint: Some(
                        "formulas are written in the description; the data gives texts and numbers"
                            .into(),
                    ),
                });
            }
        }
        Value::Array(list) => {
            for (i, v) in list.iter_mut().enumerate() {
                path.push(i.to_string());
                unmark(v, path, cells, out);
                path.pop();
            }
        }
        Value::Object(map) => {
            for (k, v) in map {
                path.push(k.clone());
                unmark(v, path, cells || k == "rows" || k == "cells", out);
                path.pop();
            }
        }
        _ => {}
    }
}

/// Fills a description or instructions. `more` is laid over its own data.
pub(crate) fn expand(
    doc: &mut Value,
    more: Option<&Value>,
    limits: &Limits,
    kind: For,
) -> Result<Value, Vec<Problem>> {
    let names = kind == For::Workbook;
    if names {
        match doc.get_mut("names") {
            // A short name is a formula as well; written out it is seen as one.
            Some(Value::Object(map)) => {
                for v in map.values_mut() {
                    if v.as_str().is_some_and(|s| s.contains("{{")) {
                        *v = serde_json::json!({ "refers": v.take() });
                    }
                }
            }
            Some(Value::String(s)) if s.contains("{{") => {
                return Err(vec![Problem {
                    path: "/names".into(),
                    message: "names are written in the description; the data gives only what they stand for".into(),
                    hint: Some("such as \"names\": { \"TaxRate\": \"{{tax}}\" }".into()),
                }]);
            }
            _ => {}
        }
    }
    let marked = Cell::new(false);
    // An object stands for a cell with a link, or for a whole sheet. Those
    // are written in the description; the data gives what they hold.
    let rules = template::Rules {
        guard: Some(&|at| guard(at, &marked)),
        objects: Some(&|_| false),
        ..template::Rules::default()
    };
    let (mut filled, _) =
        template::expand_by(doc, more, &bounds(limits), rules).map_err(problems)?;
    if names {
        if let Some(Value::Object(map)) = filled.get_mut("names") {
            for v in map.values_mut() {
                let short = v
                    .as_object_mut()
                    .filter(|o| o.len() == 1)
                    .and_then(|o| o.get_mut("refers"))
                    .filter(|r| r.is_number())
                    .map(Value::take);
                if let Some(short) = short {
                    *v = short;
                }
            }
        }
    }
    if marked.get() {
        let mut out = Vec::new();
        // In changes a formula is always said to be one.
        unmark(&mut filled, &mut Vec::new(), kind == For::Changes, &mut out);
        if !out.is_empty() {
            return Err(out);
        }
    }
    Ok(filled)
}

/// What the schema says of the words for filling.
pub(crate) fn schema(root: &mut Value) {
    let Some(Value::Object(properties)) = root.get_mut("properties") else {
        return;
    };
    properties.insert(
        "let".into(),
        serde_json::json!({
            "description": "Values calculated once from the data, by name: { \"total\": \"sum(items.*.price)\" }.",
            "type": "object", "additionalProperties": { "type": "string" }
        }),
    );
    properties.insert(
        "components".into(),
        serde_json::json!({
            "description": "Pieces written once and used many times by { \"type\": \"use\", \"component\": \"name\", \"with\": { } }.",
            "type": "object", "additionalProperties": {
                "type": "object",
                "properties": { "params": { "type": "object" }, "content": { "type": "array" } },
                "additionalProperties": false
            }
        }),
    );
}

/// The sentence that tells of templates in the description of a schema.
pub(crate) const ABOUT: &str = "With \"data\", any text may hold placeholders such as {{customer.name}} or {{total | currency:EUR}}; a text that is nothing else takes the kind of the value, so it may stand where a number is expected. Any list may hold { \"type\": \"each\", \"in\": \"items\", \"as\": \"it\", \"content\": [ ] } and { \"type\": \"if\", \"test\": \"total > 50\", \"content\": [ ], \"else\": [ ] }. This schema describes what comes out once they are filled.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_in_a_formula() {
        for (before, want) in [
            ("=", Spot::Open),
            ("=\"a", Spot::Text),
            ("=\"a\"", Spot::Open),
            ("=\"a \"\"", Spot::Text),
            ("=\"it's ", Spot::Text),
            ("='My ", Spot::Sheet),
            ("='It''s ", Spot::Sheet),
            ("='a\"b'!A1&", Spot::Open),
            ("=T[a\"b]&", Spot::Open),
            ("=T[a'[b'\"]&\"", Spot::Text),
            ("=T[[#All],[a\"]]&\"", Spot::Text),
        ] {
            assert_eq!(spot(before), want, "{before}");
        }
    }
}
