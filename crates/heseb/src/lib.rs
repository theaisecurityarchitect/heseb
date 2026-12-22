//! Write Excel workbooks from JSON. See `docs/ROADMAP.md` for what works.

pub mod addr;
mod bare;
pub mod book;
pub mod build;
mod caches;
pub mod color;
mod data;
pub mod date;
pub mod decode;
pub mod edit;
pub mod embedded;
pub mod files;
mod filling;
pub mod formula;
pub mod model;
pub mod numfmt;
pub mod package;
pub mod parts;
pub mod sorted;
mod steps;
pub mod style;
pub mod write;
pub mod xml;

pub use build::{Limits, Plan};
pub use decode::Problem;
pub use files::Files;
pub use model::Workbook;

use std::collections::BTreeMap;

/// The deepest nesting of JSON values read.
const MAX_DEPTH: usize = 64;

/// Why a workbook could not be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The input is not JSON.
    Syntax {
        /// What is wrong.
        message: String,
        /// The line, from 1.
        line: usize,
        /// The column, from 1.
        column: usize,
    },
    /// The workbook description has problems.
    Invalid(Vec<Problem>),
    /// The file could not be written.
    Output(String),
    /// An existing workbook could not be read.
    Input(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Syntax {
                message,
                line,
                column,
            } => {
                write!(
                    f,
                    "not valid JSON at line {line}, column {column}: {message}"
                )
            }
            Self::Invalid(problems) => {
                write!(f, "the workbook has {} problem(s):", problems.len())?;
                for p in problems {
                    write!(f, "\n  {p}")?;
                }
                Ok(())
            }
            Self::Output(e) | Self::Input(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Error {}

fn problems_json(problems: &[Problem]) -> serde_json::Value {
    problems
        .iter()
        .map(|p| serde_json::json!({ "path": p.path, "message": p.message, "hint": p.hint }))
        .collect()
}

impl Error {
    /// The error as JSON, for programs that correct their own workbooks.
    pub fn to_json(&self) -> serde_json::Value {
        match self {
            Self::Syntax {
                message,
                line,
                column,
            } => serde_json::json!({
                "error": "syntax", "message": message, "line": line, "column": column
            }),
            Self::Invalid(problems) => serde_json::json!({
                "error": "invalid", "problems": problems_json(problems)
            }),
            Self::Output(e) => serde_json::json!({ "error": "output", "message": e }),
            Self::Input(e) => serde_json::json!({ "error": "input", "message": e }),
        }
    }
}

/// Warnings as JSON.
pub fn warnings_json(warnings: &[Problem]) -> serde_json::Value {
    problems_json(warnings)
}

/// A description that was read and filled.
struct Description {
    /// The description without its data.
    value: serde_json::Value,
    /// The data for tables.
    sets: BTreeMap<String, model::DataSet>,
    /// What fills texts outside of the description, if changes ask for it:
    /// its `data`, `let`, `lang` and `region`.
    words: Option<serde_json::Value>,
}

/// Reads a description in JSON, and its data on its own. `more` is data
/// handed over beside it, as an object in JSON: where both have a name, it
/// counts. Placeholders are filled.
fn read_description(
    json: &str,
    handed: Handed<'_>,
    limits: &Limits,
    kind: filling::For,
    cx: &mut decode::Cx,
) -> Result<Description, Error> {
    use data::Bad;
    let Handed { json: more, tables } = handed;
    let bad = |message: String| {
        Error::Invalid(vec![Problem {
            path: "/data".into(),
            message,
            hint: Some("hand over an object with a list of rows by name, such as { \"items\": [{ \"Item\": \"Desk\", \"Net\": 320 }] }".into()),
        }])
    };
    let stopped = |cx: &mut decode::Cx| {
        let cx = std::mem::replace(cx, decode::Cx::new(MAX_DEPTH));
        Error::Invalid(cx.finish())
    };
    // Data that no table shows is read as well.
    let room = data::Room::new(limits.cells.saturating_mul(2));
    let read = data::description(json, cx, &room);
    if room.full() {
        return Err(stopped(cx));
    }
    let (mut value, mut sets) = read.map_err(|e| Error::Syntax {
        message: without_place(&e),
        line: e.line(),
        column: e.column(),
    })?;
    if kind == filling::For::Changes && value.get("fill").is_some_and(serde_json::Value::is_string)
    {
        return Err(Error::Invalid(vec![Problem {
            path: "/fill".into(),
            message: "whether placeholders are filled cannot come from a placeholder".into(),
            hint: Some("write true or false".into()),
        }]));
    }
    let beside = more.is_some() || !tables.is_empty();
    let given = beside
        || !sets.is_empty()
        || ["data", "let", "components"]
            .iter()
            .any(|k| value.get(k).is_some());
    let words = kind == filling::For::Changes
        && (value.get("fill") == Some(&serde_json::Value::Bool(true))
            || value.get("rows").is_some());
    let template = words || given && filling::asks(&value);
    // What fills placeholders is needed as a whole. Tables read it as well.
    let mut whole = String::new();
    let mut text: &[u8];
    let more: Option<&mut dyn std::io::Read> = match more {
        Some(more) if template => {
            whole = filling::text_of(more, json.len(), limits)?;
            text = whole.as_bytes();
            Some(&mut text)
        }
        Some(more) => Some(more),
        None => None,
    };
    if let Some(more) = more {
        let read = data::handed_over(more, limits.data_bytes, cx, &room);
        if room.full() {
            return Err(stopped(cx));
        }
        let more = read.map_err(|e| match e {
            Bad::Json(e) if e.is_io() => Error::Input(format!(
                "the data handed over cannot be read: {}",
                without_place(&e)
            )),
            Bad::Json(e) => bad(format!("the data handed over is not valid JSON: {e}")),
            Bad::Shape(v) => bad(format!(
                "the data handed over is {}, not an object",
                decode::describe(&v)
            )),
        })?;
        sets.extend(more);
    }
    // Each table as a list for placeholders, where its columns have the
    // names that fit into paths.
    let mut lists: Vec<(String, serde_json::Value)> = Vec::new();
    if template {
        let size = |t: &csv::Table| {
            let names: usize = t.names.iter().map(|n| n.len() + 8).sum();
            let texts = t
                .rows
                .iter()
                .flatten()
                .filter_map(serde_json::Value::as_str);
            names * t.rows.len() + texts.map(str::len).sum::<usize>()
        };
        let all: usize = tables.iter().map(|(_, t)| size(t)).sum();
        if all + whole.len() + json.len() > limits.template_bytes {
            return Err(filling::too_long(limits.template_bytes));
        }
        for (name, t) in &tables {
            // Placeholders need names that are told apart.
            t.check_names().map_err(|e| {
                Error::Invalid(vec![Problem {
                    path: format!("/data/{}", decode::segment(name)),
                    message: format!("{e}, as placeholders would call them"),
                    hint: Some("give the columns names that differ in letters or digits".into()),
                }])
            })?;
            let rows = t.rows.iter().map(|row| {
                let row = t.names.iter().cloned().zip(row.iter().cloned());
                serde_json::Value::Object(row.collect())
            });
            lists.push((name.clone(), rows.collect()));
        }
    }
    for (name, t) in tables {
        let one = data::table(t.columns, t.rows, cx, &room, &name);
        if room.full() {
            return Err(stopped(cx));
        }
        sets.insert(name, one);
    }
    if beside {
        // Anything else in its place is reported when it is read.
        if let serde_json::Value::Object(map) = &mut value {
            if map.get("data").is_some_and(serde_json::Value::is_null) {
                map.remove("data");
            }
        }
    }
    if !template {
        return Ok(Description {
            value,
            sets: data::settled(sets, None, cx),
            words: None,
        });
    }
    let (filled, words) = fill_description(json, value, &whole, lists, words, kind, limits)?;
    let used = filling::used(&filled);
    Ok(Description {
        sets: data::settled(sets, Some(&used), cx),
        value: filled,
        words,
    })
}

/// Fills a description with its data and that handed over.
fn fill_description(
    json: &str,
    mut value: serde_json::Value,
    more: &str,
    lists: Vec<(String, serde_json::Value)>,
    words: bool,
    kind: filling::For,
    limits: &Limits,
) -> Result<(serde_json::Value, Option<serde_json::Value>), Error> {
    use serde_json::Value;
    let Value::Object(map) = &mut value else {
        return Ok((value, None));
    };
    if json.len() > limits.template_bytes {
        return Err(filling::too_long(limits.template_bytes));
    }
    // Both were read once before, for the tables.
    let again = |e: serde_json::Error| Error::Input(format!("the data cannot be read: {e}"));
    if let Some(own) = data::own(json).map_err(again)? {
        map.insert("data".into(), own);
    }
    let more: Option<Value> = match more {
        "" => None,
        text => Some(serde_json::from_str(data::without_mark(text)).map_err(again)?),
    };
    let more = match more {
        None if !lists.is_empty() => Some(Value::Object(lists.into_iter().collect())),
        Some(Value::Object(mut map)) => {
            map.extend(lists);
            Some(Value::Object(map))
        }
        more => more,
    };
    let filled =
        filling::expand(&mut value, more.as_ref(), limits, kind).map_err(Error::Invalid)?;
    if !words {
        return Ok((filled, None));
    }
    // The data that goes on, with that handed over on top.
    let mut kept = serde_json::Map::new();
    if let Value::Object(map) = value {
        for (k, v) in map {
            if matches!(k.as_str(), "data" | "let" | "lang" | "region") {
                kept.insert(k, v);
            }
        }
    }
    if let Some(Value::Object(more)) = more {
        match kept.get_mut("data") {
            Some(Value::Object(data)) => data.extend(more),
            _ => {
                kept.insert("data".into(), Value::Object(more));
            }
        }
    }
    Ok((filled, Some(Value::Object(kept))))
}

/// The message of an error without the position, which is reported on its own.
fn without_place(e: &serde_json::Error) -> String {
    let s = e.to_string();
    match s.rfind(" at line ") {
        Some(i) => s[..i].to_owned(),
        None => s,
    }
}

/// Reads a workbook description and checks its shape.
pub fn parse(json: &str, limits: &Limits) -> Result<Workbook, Error> {
    parse_with_data(json, None, limits)
}

/// Like [`parse`]; `data` is an object in JSON with more data by name. It is
/// laid over the data of the workbook: where both have a name, this one
/// counts.
pub fn parse_with_data(json: &str, data: Option<&str>, limits: &Limits) -> Result<Workbook, Error> {
    let mut data = data.map(str::as_bytes);
    let data = data.as_mut().map(|d| d as &mut dyn std::io::Read);
    parse_with_data_from(json, data, limits)
}

/// Tables in CSV as data.
pub mod csv {
    pub use medu_template::csv::{CsvOptions, Table, table};
}

/// Data handed over beside a description or instructions.
#[derive(Default)]
pub struct Handed<'a> {
    /// An object in JSON with data by name. It is read row by row as it
    /// comes in.
    pub json: Option<&'a mut dyn std::io::Read>,
    /// Tables by name, such as those [`csv::table`] reads. Where a name is
    /// in the JSON as well, the table counts.
    pub tables: Vec<(String, csv::Table)>,
}

/// Like [`parse_with_data`]; the data is read row by row as it comes in, so
/// that its text is never in memory as a whole.
pub fn parse_with_data_from(
    json: &str,
    data: Option<&mut dyn std::io::Read>,
    limits: &Limits,
) -> Result<Workbook, Error> {
    let tables = Vec::new();
    parse_with(json, Handed { json: data, tables }, limits)
}

/// Changes that are taken for a new workbook, and sheets by name in place of a
/// list: both are said once and with the way out, in place of the many
/// problems that follow from them.
fn misplaced(map: &serde_json::Map<String, serde_json::Value>) -> Option<Error> {
    const OF_CHANGES: [&str; 8] = [
        "cells",
        "add",
        "tables",
        "layout",
        "remove",
        "rows",
        "columns",
        "row_heights",
    ];
    if let Some(name) = map.get("edit") {
        let name = name.as_str().map_or_else(
            || "a workbook".to_owned(),
            |n| format!("\"{}\"", n.chars().take(60).collect::<String>()),
        );
        return Some(invalid(
            "/edit",
            format!("these are changes to {name}, not a new workbook"),
            Some("hand them over as changes together with that workbook: heseb edit <workbook> <changes.json> -o <output>, or heseb::edit::edit_named in the library; for a new workbook leave out \"edit\"".into()),
        ));
    }
    let Some(sheets) = map.get("sheets") else {
        let given: Vec<String> = (OF_CHANGES.iter().filter(|k| map.contains_key(**k)))
            .map(|k| format!("\"{k}\""))
            .collect();
        return (!given.is_empty()).then(|| {
            invalid(
                "",
                format!(
                    "{} without \"sheets\" are changes to a workbook that exists, but nothing says to which",
                    given.join(", ")
                ),
                Some("to change a workbook, name it: \"edit\": \"report.xlsx\", and leave its content alone; only a new workbook has \"sheets\": [{ \"name\": \"Sales\", \"rows\": [[\"Item\", \"Net\"], [\"Desk\", 320]] }]".into()),
            )
        });
    };
    let one = sheets.as_object()?;
    // { "Sales": { … } }: the names stand where a list belongs.
    let by_name = one.iter().find(|(_, v)| v.is_object());
    let is_sheet = one.contains_key("name") || one.contains_key("rows");
    let name = (by_name.map(|(k, _)| k.as_str()))
        .filter(|k| !is_sheet && build::check_sheet_name(k).is_ok())
        .unwrap_or("Sales");
    Some(invalid(
        "/sheets",
        "expected a list of sheets, found an object".into(),
        Some(format!(
            "write \"sheets\": [{{ \"name\": {}, \"rows\": [[\"Item\", \"Net\"], [\"Desk\", 320]] }}]",
            serde_json::Value::from(name)
        )),
    ))
}

/// Like [`parse`], with all the data that is handed over: it is laid over
/// the data of the workbook, where both have a name.
pub fn parse_with(json: &str, data: Handed<'_>, limits: &Limits) -> Result<Workbook, Error> {
    use decode::{Cx, Decode};
    let bytes = json.len();
    if bytes > limits.input_bytes {
        return Err(invalid(
            "",
            format!(
                "the input has {bytes} bytes; the limit is {}",
                limits.input_bytes
            ),
            None,
        ));
    }
    let mut cx = Cx::new(MAX_DEPTH);
    let Description { value, sets, .. } =
        read_description(json, data, limits, filling::For::Workbook, &mut cx)?;
    let serde_json::Value::Object(map) = &value else {
        return Err(invalid(
            "",
            format!(
                "expected a workbook object, found {}",
                decode::describe(&value)
            ),
            Some("start with { \"heseb\": 1, \"sheets\": [ ... ] }".into()),
        ));
    };
    if let Some(e) = misplaced(map) {
        return Err(e);
    }
    let version_hint = Some(format!("write \"heseb\": {}", model::FORMAT_VERSION));
    match map.get("heseb") {
        None => {
            return Err(invalid(
                "",
                "the workbook does not say its format version".into(),
                Some("add \"heseb\": 1".into()),
            ));
        }
        Some(v) => match v.as_u64() {
            Some(n) if n == u64::from(model::FORMAT_VERSION) => {}
            Some(n) => {
                return Err(invalid(
                    "/heseb",
                    format!(
                        "this workbook is in format version {n}; this build reads version {}",
                        model::FORMAT_VERSION
                    ),
                    version_hint,
                ));
            }
            None => {
                return Err(invalid(
                    "/heseb",
                    format!(
                        "expected the format version as a whole number, found {}",
                        decode::describe(v)
                    ),
                    version_hint,
                ));
            }
        },
    }
    few_enough(map, limits)?;
    let wb = Workbook::decode(&value, &mut cx);
    drop(value);
    let problems = cx.finish();
    match wb {
        Some(mut wb) if problems.is_empty() => {
            wb.data = sets;
            Ok(wb)
        }
        _ => Err(Error::Invalid(problems)),
    }
}

fn invalid(path: &str, message: String, hint: Option<String>) -> Error {
    Error::Invalid(vec![Problem {
        path: path.to_owned(),
        message,
        hint,
    }])
}

/// Counts the sheets and rows before anything is made of them.
fn few_enough(
    map: &serde_json::Map<String, serde_json::Value>,
    limits: &Limits,
) -> Result<(), Error> {
    let Some(sheets) = map.get("sheets").and_then(|s| s.as_array()) else {
        return Ok(());
    };
    if sheets.len() > limits.sheets {
        return Err(invalid(
            "/sheets",
            format!("a workbook has up to {} sheets", limits.sheets),
            None,
        ));
    }
    let mut all = 0u64;
    for (i, sheet) in sheets.iter().enumerate() {
        let rows = sheet.get("rows").and_then(|r| r.as_array());
        let rows = rows.map_or(0, Vec::len);
        all += rows as u64;
        if rows > addr::MAX_ROWS as usize {
            return Err(invalid(
                &format!("/sheets/{i}/rows"),
                format!("there are {rows} rows; a sheet has {}", addr::MAX_ROWS),
                None,
            ));
        }
    }
    if all > limits.cells {
        return Err(invalid(
            "/sheets",
            format!("there are {all} rows; the limit is {}", limits.cells),
            None,
        ));
    }
    Ok(())
}

/// Reads a workbook description, places everything, and checks and
/// calculates the formulas.
pub fn plan(json: &str, limits: &Limits) -> Result<Plan, Error> {
    plan_with_files(json, &Files::new(), limits)
}

/// Like [`plan`]; `files` are the pictures the workbook may name.
pub fn plan_with_files(json: &str, files: &Files, limits: &Limits) -> Result<Plan, Error> {
    let wb = parse(json, limits)?;
    plan_workbook_with_files(&wb, files, limits)
}

/// Places everything of a workbook, and checks and calculates the formulas.
pub fn plan_workbook(wb: &Workbook, limits: &Limits) -> Result<Plan, Error> {
    plan_workbook_with_files(wb, &Files::new(), limits)
}

/// Like [`plan_workbook`]; `files` are the pictures the workbook may name.
pub fn plan_workbook_with_files(
    wb: &Workbook,
    files: &Files,
    limits: &Limits,
) -> Result<Plan, Error> {
    let mut cx = decode::Cx::new(MAX_DEPTH);
    let plan = build::build(wb, limits, files, &mut cx);
    let problems = cx.finish();
    match plan {
        Some(plan) if problems.is_empty() => Ok(plan),
        _ => Err(Error::Invalid(problems)),
    }
}

/// The JSON Schema of the workbook format.
pub fn schema() -> serde_json::Value {
    use decode::{Decode, Defs};
    let mut defs = Defs::default();
    let root = Workbook::schema(&mut defs);
    let mut defs = defs.into_map();
    filling::schema(
        defs.get_mut("Workbook")
            .unwrap_or(&mut serde_json::Value::Null),
    );
    serde_json::json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "Heseb workbook",
        "description": filling::ABOUT,
        "allOf": [root],
        "$defs": defs,
    })
}

/// A finished workbook.
#[derive(Debug, Clone, PartialEq)]
pub struct Rendered {
    /// The bytes of the XLSX file.
    pub xlsx: Vec<u8>,
    /// What the author should know, though the file was written.
    pub warnings: Vec<Problem>,
    /// Whether every formula carries a result calculated by Heseb.
    pub calculated: bool,
}

/// Makes an XLSX file from a workbook description in JSON.
pub fn render(json: &str, limits: &Limits) -> Result<Rendered, Error> {
    render_with_files(json, &Files::new(), limits)
}

/// Like [`render`]; `files` are the pictures the workbook may name. Heseb
/// opens no files itself.
pub fn render_with_files(json: &str, files: &Files, limits: &Limits) -> Result<Rendered, Error> {
    let plan = plan_with_files(json, files, limits)?;
    render_plan(&plan)
}

/// Writes a plan as an XLSX file.
pub fn render_plan(plan: &Plan) -> Result<Rendered, Error> {
    let xlsx = write::write(plan).map_err(Error::Output)?;
    Ok(Rendered {
        xlsx,
        warnings: plan.warnings.clone(),
        calculated: plan.calculated,
    })
}
