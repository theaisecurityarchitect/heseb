//! The `heseb` command: `render`, `check`, `edit`, `inspect` and `schema`.

use std::io::{Read, Write};
use std::process::ExitCode;

const USAGE: &str = "\
heseb - write Excel workbooks from JSON

Usage:
  heseb render <input.json> -o <output.xlsx> [--data <data.json>] [--file [name=]<file>]... [--json]
  heseb check  <input.json> [--data <data.json>] [--file [name=]<file>]... [--json]
  heseb edit <workbook.xlsx> <changes.json> -o <output.xlsx> [--data <data.json>] [--json]
  heseb inspect <workbook.xlsx>
  heseb schema [edit]

render, edit and inspect also take --password-file <file>.

<input.json> may be - to read standard input; -o - writes to standard output.
check reads the workbook, checks every formula and calculates it, and
writes nothing.
--data lays the data of a JSON file over that of the input, for tables that
take their rows \"from\" it.
--file hands over a picture the workbook may name, under its file name or
under the name in front of \"=\". Heseb reads no other files and never uses
the network.
edit changes an existing workbook or template: the cells the changes name
get new content, formulas are calculated again, and everything else stays
as it is. inspect prints what a workbook holds: sheets, names and tables.
schema edit prints the schema of the changes.
--password-file names a file with a password. render and edit encrypt the
workbook they write with it; edit and inspect open one that is encrypted
with it.
--json prints problems and warnings as JSON for programs that correct
their own workbooks.

Exit status: 0 success, 1 the workbook has problems, 2 wrong usage or a file error.";

/// The largest file read.
const MAX_FILE_BYTES: u64 = 128 * 1024 * 1024;

/// Prints to standard output. A reader that has gone away is no reason
/// to crash.
fn out(text: &str) {
    let mut o = std::io::stdout().lock();
    let _ = writeln!(o, "{text}");
    let _ = o.flush();
}

/// Prints to standard error, in the same forgiving way.
macro_rules! err {
    ($($arg:tt)*) => {{
        let _ = writeln!(std::io::stderr().lock(), $($arg)*);
    }};
}

fn read_input(path: &str) -> Result<String, String> {
    String::from_utf8(read_bytes(path)?).map_err(|_| format!("{path} is not UTF-8 text"))
}

/// Opens a file that is read as it comes in.
fn open_data(path: &str) -> Result<Box<dyn Read>, String> {
    if path == "-" {
        return Ok(Box::new(std::io::stdin()));
    }
    let file = std::fs::File::open(path).map_err(|e| format!("cannot open {path}: {e}"))?;
    Ok(Box::new(file))
}

fn read_bytes(path: &str) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    if path == "-" {
        std::io::stdin()
            .take(MAX_FILE_BYTES + 1)
            .read_to_end(&mut buf)
            .map_err(|e| format!("cannot read standard input: {e}"))?;
    } else {
        let file = std::fs::File::open(path).map_err(|e| format!("cannot open {path}: {e}"))?;
        file.take(MAX_FILE_BYTES + 1)
            .read_to_end(&mut buf)
            .map_err(|e| format!("cannot read {path}: {e}"))?;
    }
    if buf.len() as u64 > MAX_FILE_BYTES {
        return Err(format!("{path} is larger than {MAX_FILE_BYTES} bytes"));
    }
    Ok(buf)
}

fn write_output(output: &str, bytes: &[u8]) -> Result<(), String> {
    if output == "-" {
        std::io::stdout()
            .write_all(bytes)
            .map_err(|e| format!("cannot write standard output: {e}"))
    } else {
        std::fs::write(output, bytes).map_err(|e| format!("cannot write {output}: {e}"))
    }
}

/// Reports an error and gives the exit status for it.
fn failed(e: &heseb::Error, json: bool) -> ExitCode {
    if json {
        err!("{}", e.to_json());
    } else {
        err!("{e}");
    }
    match e {
        heseb::Error::Output(_) | heseb::Error::Input(_) => ExitCode::from(2),
        _ => ExitCode::from(1),
    }
}

struct Args {
    command: String,
    input: Option<String>,
    second: Option<String>,
    output: Option<String>,
    json: bool,
    data: Option<String>,
    files: Vec<String>,
    password_file: Option<String>,
}

fn parse_args() -> Result<Args, String> {
    let mut args = std::env::args().skip(1);
    let command = args.next().ok_or("no command given")?;
    let mut out = Args {
        command,
        input: None,
        second: None,
        output: None,
        json: false,
        data: None,
        files: Vec::new(),
        password_file: None,
    };
    while let Some(a) = args.next() {
        match a.as_str() {
            "-o" | "--output" => out.output = Some(args.next().ok_or("-o needs a file name")?),
            "--json" => out.json = true,
            "--data" => out.data = Some(args.next().ok_or("--data needs a file name")?),
            "--file" => out
                .files
                .push(args.next().ok_or("--file needs a file name")?),
            "--password-file" => {
                out.password_file = Some(args.next().ok_or("--password-file needs a file name")?);
            }
            "-" if out.input.is_none() => out.input = Some(a),
            "-" if out.second.is_none() => out.second = Some(a),
            s if s.starts_with('-') => return Err(format!("unknown option {s}")),
            _ if out.input.is_none() => out.input = Some(a),
            _ if out.second.is_none() => out.second = Some(a),
            _ => return Err(format!("unexpected argument {a}")),
        }
    }
    Ok(out)
}

/// Reads the files a workbook may name. `logo=path/to/file.png` gives the
/// name; without one it is the last part of the path.
fn load_files(specs: &[String]) -> Result<heseb::Files, String> {
    let mut files = heseb::Files::new();
    for spec in specs {
        let (name, path) = match spec.split_once('=') {
            Some((name, path)) if !name.is_empty() && !name.contains(['/', '\\']) => {
                (name.to_owned(), path)
            }
            _ => {
                let name = std::path::Path::new(spec)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .ok_or_else(|| format!("{spec} has no file name"))?;
                (name.to_owned(), spec.as_str())
            }
        };
        let file = std::fs::File::open(path).map_err(|e| format!("cannot open {path}: {e}"))?;
        let mut data = Vec::new();
        file.take(heseb::files::MAX_FILE_BYTES as u64 + 1)
            .read_to_end(&mut data)
            .map_err(|e| format!("cannot read {path}: {e}"))?;
        if !files.insert(name, data) {
            return Err(format!("{path} is too large, or there are too many files"));
        }
    }
    Ok(files)
}

/// Reads a password from a file, where other users of the computer do not
/// see it as they would see an argument. A line end after it does not count,
/// nor does the mark some editors put at the beginning of a file.
fn read_password(path: Option<&String>) -> Result<Option<String>, String> {
    let Some(path) = path else {
        return Ok(None);
    };
    let mut text = read_input(path)?;
    if text.ends_with('\n') {
        text.pop();
        if text.ends_with('\r') {
            text.pop();
        }
    }
    if let Some(rest) = text.strip_prefix('\u{FEFF}') {
        text = rest.to_owned();
    }
    if text.contains(char::is_control) {
        return Err(format!(
            "{path} has to hold the password alone, on one line and without control characters"
        ));
    }
    match text.encode_utf16().count() {
        1..=office_lock::MAX_PASSWORD => Ok(Some(text)),
        _ => Err(format!(
            "the password in {path} has to have 1 to {} characters",
            office_lock::MAX_PASSWORD
        )),
    }
}

/// Reads a workbook, also one that is encrypted.
fn read_workbook(path: &str, password: Option<&String>) -> Result<Vec<u8>, String> {
    let bytes = read_bytes(path)?;
    match (office_lock::is_locked(&bytes), password) {
        (false, _) => Ok(bytes),
        (true, Some(p)) => office_lock::unlock(&bytes, p).map_err(|e| format!("{path}: {e}")),
        (true, None) => Err(format!(
            "{path} is protected with a password; hand it over with --password-file"
        )),
    }
}

/// Writes a workbook, encrypted if there is a password.
fn write_workbook(output: &str, xlsx: &[u8], password: Option<&String>) -> Result<(), String> {
    match password {
        Some(p) => {
            let locked = office_lock::lock(xlsx, p).map_err(|e| e.to_string())?;
            write_output(output, &locked)
        }
        None => write_output(output, xlsx),
    }
}

fn print_warnings(warnings: &[heseb::Problem]) {
    for w in warnings {
        err!("warning: {w}");
    }
}

fn run() -> Result<ExitCode, String> {
    let args = parse_args()?;
    let limits = heseb::Limits::default();
    if let (Some(extra), false) = (&args.second, args.command == "edit") {
        return Err(format!("unexpected argument {extra}"));
    }
    if args.password_file.is_some()
        && !matches!(args.command.as_str(), "render" | "edit" | "inspect")
    {
        return Err(format!("{} takes no password", args.command));
    }
    if args.data.is_some() && !matches!(args.command.as_str(), "render" | "check" | "edit") {
        return Err(format!("{} takes no data", args.command));
    }
    let password = read_password(args.password_file.as_ref())?;
    let password = password.as_ref();
    match args.command.as_str() {
        "schema" => {
            let schema = match args.input.as_deref() {
                None => heseb::schema(),
                Some("edit") => heseb::edit::schema(),
                Some(other) => return Err(format!("unknown schema {other}")),
            };
            let text = serde_json::to_string_pretty(&schema).map_err(|e| e.to_string())?;
            out(&text);
            Ok(ExitCode::SUCCESS)
        }
        "render" | "check" => {
            let input = args.input.ok_or("no input file given")?;
            let render = args.command == "render";
            let output = match (&args.output, render) {
                (Some(o), true) => Some(o.clone()),
                (None, true) => return Err("render needs -o <output.xlsx>".into()),
                (Some(_), false) => return Err("check writes no file; leave out -o".into()),
                (None, false) => None,
            };
            if input == "-" && args.data.as_deref() == Some("-") {
                return Err("only one of the two inputs can be standard input".into());
            }
            let json = read_input(&input)?;
            let mut data = args.data.as_deref().map(open_data).transpose()?;
            let files = load_files(&args.files)?;
            let read = heseb::parse_with_data_from(
                &json,
                data.as_mut().map(|d| d as &mut dyn Read),
                &limits,
            );
            let result = read
                .and_then(|wb| {
                    // The text is not needed beside what was read from it.
                    drop(json);
                    heseb::plan_workbook_with_files(&wb, &files, &limits)
                })
                .and_then(|plan| {
                    if render {
                        heseb::render_plan(&plan).map(|r| (plan, Some(r.xlsx)))
                    } else {
                        Ok((plan, None))
                    }
                });
            match result {
                Ok((plan, bytes)) => {
                    if let (Some(bytes), Some(output)) = (bytes, output) {
                        write_workbook(&output, &bytes, password)?;
                    }
                    if args.json {
                        let report = serde_json::json!({
                            "ok": true,
                            "calculated": plan.calculated,
                            "warnings": heseb::warnings_json(&plan.warnings),
                        });
                        err!("{report}");
                    } else {
                        print_warnings(&plan.warnings);
                    }
                    Ok(ExitCode::SUCCESS)
                }
                Err(e) => Ok(failed(&e, args.json)),
            }
        }
        "edit" => {
            let workbook = args.input.ok_or("no workbook given")?;
            let changes = args.second.ok_or("no changes given")?;
            let output = args.output.ok_or("edit needs -o <output.xlsx>")?;
            let inputs = [Some(&workbook), Some(&changes), args.data.as_ref()];
            if inputs.iter().flatten().filter(|i| **i == "-").count() > 1 {
                return Err("only one of the inputs can be standard input".into());
            }
            let xlsx = read_workbook(&workbook, password)?;
            let json = read_input(&changes)?;
            let mut data = args.data.as_deref().map(open_data).transpose()?;
            match heseb::edit::edit_with_data_from(
                &xlsx,
                &json,
                data.as_mut().map(|d| d as &mut dyn Read),
                &limits,
            ) {
                Ok(done) => {
                    write_workbook(&output, &done.xlsx, password)?;
                    if args.json {
                        let report = serde_json::json!({
                            "ok": true,
                            "changed": done.changed,
                            "rows_added": done.rows_added,
                            "recalculated": done.recalculated,
                            "unchecked": done.unchecked,
                            "kept": done.kept,
                            "left_to_excel": done.left_to_excel,
                            "warnings": heseb::warnings_json(&done.warnings),
                        });
                        err!("{report}");
                    } else {
                        print_warnings(&done.warnings);
                    }
                    Ok(ExitCode::SUCCESS)
                }
                Err(e) => Ok(failed(&e, args.json)),
            }
        }
        "inspect" => {
            let workbook = args.input.ok_or("no workbook given")?;
            let xlsx = read_workbook(&workbook, password)?;
            match heseb::edit::inspect(&xlsx, &limits) {
                Ok(seen) => {
                    out(&serde_json::to_string_pretty(&seen).map_err(|e| e.to_string())?);
                    Ok(ExitCode::SUCCESS)
                }
                Err(e) => Ok(failed(&e, args.json)),
            }
        }
        "help" | "--help" | "-h" => {
            out(USAGE);
            Ok(ExitCode::SUCCESS)
        }
        other => Err(format!("unknown command {other}")),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(e) => {
            err!("heseb: {e}\n\n{USAGE}");
            ExitCode::from(2)
        }
    }
}
