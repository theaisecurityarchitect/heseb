//! Looks into a workbook that somebody made for one of the tasks, and says
//! what is missing: `cargo run --example score -- <task> <file.xlsx>`. With
//! `given <task> <file>` it writes the file that belongs to the task.

use std::collections::BTreeMap;
use std::io::{Cursor, Read};
use std::process::ExitCode;

use heseb::Limits;
use heseb::xml::{Reader, Token, attr, local};
use serde_json::{Value, json};

const TASKS: &str = include_str!("tasks.json");
/// How far a result may be off: some round on the way, some do not.
const NEAR: f64 = 0.02;

/// A cell with a number.
struct Cell {
    sheet: String,
    at: String,
    number: f64,
    formula: bool,
}

/// What stands in a workbook.
#[derive(Default)]
struct Seen {
    words: String,
    cells: Vec<Cell>,
    parts: BTreeMap<&'static str, u64>,
    charts: Vec<String>,
}

/// The tasks.
pub fn tasks() -> Vec<Value> {
    let all: Value = serde_json::from_str(TASKS).expect("the tasks are JSON");
    all["tasks"].as_array().expect("a list").clone()
}

/// The file to lay beside a task, if there is one.
pub fn given(task: &Value) -> Result<Option<Vec<u8>>, String> {
    let given = &task["given"];
    let text = match (given["text"].as_str(), given["example"].as_str()) {
        (Some(t), _) => t,
        (_, Some(name)) => heseb::parts::example(name)?,
        _ => return Ok(None),
    };
    if given["workbook"] != true {
        return Ok(Some(text.as_bytes().to_vec()));
    }
    let done = heseb::render(text, &Limits::default()).map_err(|e| e.to_string())?;
    Ok(Some(done.xlsx))
}

fn look(xlsx: &[u8]) -> Result<Seen, String> {
    let held = heseb::edit::inspect(xlsx, &Limits::default()).map_err(|e| e.to_string())?;
    let mut sheets: Vec<String> = Vec::new();
    for s in held["sheets"].as_array().into_iter().flatten() {
        sheets.push(s["name"].as_str().unwrap_or_default().to_owned());
    }
    let mut seen = Seen::default();
    seen.parts.insert("sheets", sheets.len() as u64);
    let mut zip = zip::ZipArchive::new(Cursor::new(xlsx)).map_err(|e| e.to_string())?;
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).map_err(|e| e.to_string())?;
        let name = file.name().map_err(|e| e.to_string())?.into_owned();
        if !name.ends_with(".xml") || file.size() > 50_000_000 {
            continue;
        }
        let mut text = String::new();
        file.read_to_string(&mut text).map_err(|e| e.to_string())?;
        let part = name.trim_start_matches("xl/");
        // Heseb numbers the files as the sheets stand.
        let number = part
            .strip_prefix("worksheets/sheet")
            .and_then(|n| n.strip_suffix(".xml")?.parse::<usize>().ok());
        let sheet = number.and_then(|n| sheets.get(n.wrapping_sub(1)));
        if part.starts_with("tables/") {
            *seen.parts.entry("tables").or_default() += 1;
        } else if part.starts_with("pivotTables/") {
            *seen.parts.entry("pivots").or_default() += 1;
        }
        let words = sheet.is_some()
            || ["sharedStrings", "charts/", "drawings/"]
                .iter()
                .any(|p| part.starts_with(p));
        if words {
            read(&text, sheet, &mut seen).map_err(|e| format!("{name}: {e}"))?;
        }
    }
    Ok(seen)
}

/// Reads one file of the workbook.
fn read(text: &str, sheet: Option<&String>, seen: &mut Seen) -> Result<(), String> {
    let mut reader = Reader::new(text);
    let (mut at, mut formula, mut is_text, mut open) = (String::new(), false, false, String::new());
    while let Some((token, _)) = reader.next_token().map_err(|e| format!("{e:?}"))? {
        match token {
            Token::Start { name, attrs, .. } => {
                open = local(name).to_owned();
                match open.as_str() {
                    "c" if sheet.is_some() => {
                        at = attr(attrs, "r").unwrap_or_default().into_owned();
                        formula = false;
                        is_text = attr(attrs, "t").is_some_and(|t| t != "n");
                    }
                    "f" => formula = true,
                    "dataValidation" => *seen.parts.entry("validations").or_default() += 1,
                    "conditionalFormatting" => *seen.parts.entry("conditional").or_default() += 1,
                    o if sheet.is_none() && o.ends_with("Chart") => {
                        let kind = o.trim_end_matches("Chart").trim_end_matches("3D");
                        seen.charts.push(kind.to_owned());
                    }
                    "si" | "p" => seen.words.push('\n'),
                    _ => {}
                }
            }
            Token::Text(raw) => {
                let said = heseb::xml::unescape(raw);
                match (open.as_str(), sheet) {
                    ("v", Some(sheet)) if !is_text => {
                        if let Ok(number) = said.trim().parse() {
                            seen.cells.push(Cell {
                                sheet: sheet.clone(),
                                at: at.clone(),
                                number,
                                formula,
                            });
                        }
                    }
                    ("t" | "v", _) => {
                        seen.words.push_str(&said);
                        seen.words.push_str(if open == "v" { "\n" } else { "" });
                    }
                    _ => {}
                }
            }
            _ => open.clear(),
        }
    }
    Ok(())
}

fn numbers(v: &Value) -> impl Iterator<Item = f64> {
    v.as_array().into_iter().flatten().filter_map(Value::as_f64)
}

fn near(a: f64, b: f64) -> bool {
    // A payment may be shown as money that goes away.
    (a.abs() - b.abs()).abs() <= NEAR
}

/// What a workbook lacks for a task; nothing if it passes.
pub fn score(task: &Value, xlsx: &[u8]) -> Result<Vec<String>, String> {
    let seen = look(xlsx)?;
    let mut out = Vec::new();
    let words = seen.words.to_lowercase();
    for w in task["words"].as_array().into_iter().flatten() {
        let w = w.as_str().unwrap_or_default();
        if !w.split('|').any(|w| words.contains(&w.to_lowercase())) {
            out.push(format!("the word {w} is nowhere"));
        }
    }
    for n in numbers(&task["numbers"]) {
        if !seen.cells.iter().any(|c| near(c.number, n)) {
            out.push(format!("no cell holds {n}"));
        }
    }
    for n in numbers(&task["results"]) {
        if !seen.cells.iter().any(|c| c.formula && near(c.number, n)) {
            out.push(format!("no formula gives {n}"));
        }
    }
    for (part, least) in task["parts"].as_object().into_iter().flatten() {
        let there = seen.parts.get(part.as_str()).copied().unwrap_or(0);
        if there < least.as_u64().unwrap_or(1) {
            out.push(format!("{part}: {there} instead of {least}"));
        }
    }
    if let Some(kinds) = task["charts"].as_array() {
        if !kinds.iter().any(|k| seen.charts.iter().any(|c| k == c)) {
            out.push(format!("no chart of the kind {}", task["charts"]));
        }
    }
    if let Some(from) = task["change"]["from"].as_f64() {
        let inputs = seen
            .cells
            .iter()
            .filter(|c| !c.formula && near(c.number, from));
        let mut follows = false;
        for c in inputs.take(20) {
            let change =
                json!({ "heseb": 1, "cells": { &c.sheet: { &c.at: task["change"]["to"] } } });
            let Ok(done) = heseb::edit::edit(xlsx, &change.to_string(), &Limits::default()) else {
                continue;
            };
            let after = look(&done.xlsx)?;
            let gives = |n: f64| after.cells.iter().any(|c| c.formula && near(c.number, n));
            follows |= numbers(&task["change"]["results"]).all(gives);
        }
        if !follows {
            out.push(format!(
                "the results do not follow when {from} becomes {}",
                task["change"]["to"]
            ));
        }
    }
    Ok(out)
}

fn run() -> Result<bool, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let find = |id: &str| {
        let all = tasks();
        let ids: Vec<String> = all.iter().map(|t| t["id"].to_string()).collect();
        let one = all.into_iter().find(|t| t["id"] == id);
        one.ok_or_else(|| format!("no task {id}; there are {}", ids.join(", ")))
    };
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["given", id, path] => {
            let file = given(&find(id)?)?.ok_or("nothing is given with this task")?;
            std::fs::write(path, file).map_err(|e| e.to_string())?;
            Ok(true)
        }
        [id, path] => {
            let task = find(id)?;
            let xlsx = std::fs::read(path).map_err(|e| e.to_string())?;
            let lacks = score(&task, &xlsx)?;
            for l in &lacks {
                println!("{id}: {l}");
            }
            if lacks.is_empty() {
                println!("{id}: passed");
            }
            Ok(lacks.is_empty())
        }
        _ => Err("usage: score <task> <file.xlsx>, or score given <task> <file>".into()),
    }
}

#[allow(dead_code)]
fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("score: {e}");
            ExitCode::from(2)
        }
    }
}
