//! Write Excel workbooks from JSON. See `docs/ROADMAP.md` for what works.

pub mod addr;
pub mod book;
pub mod build;
pub mod color;
mod data;
pub mod date;
pub mod decode;
pub mod edit;
pub mod embedded;
pub mod files;
pub mod formula;
pub mod model;
pub mod numfmt;
pub mod package;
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

/// Reads a description in JSON, and its data on its own. `more` is data
/// handed over beside it, as an object in JSON: where both have a name, it
/// counts.
fn read_description(
    json: &str,
    more: Option<&mut dyn std::io::Read>,
    limits: &Limits,
    cx: &mut decode::Cx,
) -> Result<(serde_json::Value, BTreeMap<String, model::DataSet>), Error> {
    use data::Bad;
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
        // Anything else in its place is reported when it is read.
        if let serde_json::Value::Object(map) = &mut value {
            if map.get("data").is_some_and(serde_json::Value::is_null) {
                map.remove("data");
            }
        }
    }
    Ok((value, data::settled(sets, cx)))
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

/// Like [`parse_with_data`]; the data is read row by row as it comes in, so
/// that its text is never in memory as a whole.
pub fn parse_with_data_from(
    json: &str,
    data: Option<&mut dyn std::io::Read>,
    limits: &Limits,
) -> Result<Workbook, Error> {
    use decode::{Cx, Decode};
    let invalid = |path: &str, message: String, hint: Option<String>| {
        Error::Invalid(vec![Problem {
            path: path.to_owned(),
            message,
            hint,
        }])
    };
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
    let (value, sets) = read_description(json, data, limits, &mut cx)?;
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
    serde_json::json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "Heseb workbook",
        "allOf": [root],
        "$defs": defs.into_map(),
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
