//! The `heseb` command: `render`, `check` and `schema`.

use std::io::{Read, Write};
use std::process::ExitCode;

const USAGE: &str = "\
heseb - write Excel workbooks from JSON

Usage:
  heseb render <input.json> -o <output.xlsx> [--file [name=]<file>]... [--json]
  heseb check  <input.json> [--file [name=]<file>]... [--json]
  heseb schema

<input.json> may be - to read standard input; -o - writes to standard output.
check reads the workbook, checks every formula and calculates it, and
writes nothing.
--file hands over a picture the workbook may name, under its file name or
under the name in front of \"=\". Heseb reads no other files and never uses
the network.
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
    String::from_utf8(buf).map_err(|_| format!("{path} is not UTF-8 text"))
}

struct Args {
    command: String,
    input: Option<String>,
    output: Option<String>,
    json: bool,
    files: Vec<String>,
}

fn parse_args() -> Result<Args, String> {
    let mut args = std::env::args().skip(1);
    let command = args.next().ok_or("no command given")?;
    let mut out = Args {
        command,
        input: None,
        output: None,
        json: false,
        files: Vec::new(),
    };
    while let Some(a) = args.next() {
        match a.as_str() {
            "-o" | "--output" => out.output = Some(args.next().ok_or("-o needs a file name")?),
            "--json" => out.json = true,
            "--file" => out
                .files
                .push(args.next().ok_or("--file needs a file name")?),
            "-" => out.input = Some(a),
            s if s.starts_with('-') => return Err(format!("unknown option {s}")),
            _ if out.input.is_none() => out.input = Some(a),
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

fn print_warnings(warnings: &[heseb::Problem]) {
    for w in warnings {
        err!("warning: {w}");
    }
}

fn run() -> Result<ExitCode, String> {
    let args = parse_args()?;
    let limits = heseb::Limits::default();
    match args.command.as_str() {
        "schema" => {
            let text = serde_json::to_string_pretty(&heseb::schema()).map_err(|e| e.to_string())?;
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
            let json = read_input(&input)?;
            let files = load_files(&args.files)?;
            let result = heseb::plan_with_files(&json, &files, &limits).and_then(|plan| {
                if render {
                    heseb::render_plan(&plan).map(|r| (plan, Some(r.xlsx)))
                } else {
                    Ok((plan, None))
                }
            });
            match result {
                Ok((plan, bytes)) => {
                    if let (Some(bytes), Some(output)) = (bytes, output) {
                        if output == "-" {
                            std::io::stdout()
                                .write_all(&bytes)
                                .map_err(|e| format!("cannot write standard output: {e}"))?;
                        } else {
                            std::fs::write(&output, &bytes)
                                .map_err(|e| format!("cannot write {output}: {e}"))?;
                        }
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
                Err(e) => {
                    if args.json {
                        err!("{}", e.to_json());
                    } else {
                        err!("{e}");
                    }
                    Ok(match e {
                        heseb::Error::Output(_) => ExitCode::from(2),
                        _ => ExitCode::from(1),
                    })
                }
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
