//! The `heseb` command: `render`, `check` and `schema`.

use std::io::{Read, Write};
use std::process::ExitCode;

const USAGE: &str = "\
heseb - write Excel workbooks from JSON

Usage:
  heseb render <input.json> -o <output.xlsx> [--json]
  heseb check  <input.json> [--json]
  heseb schema

<input.json> may be - to read standard input; -o - writes to standard output.
check reads the workbook, checks every formula and calculates it, and
writes nothing.
--json prints problems and warnings as JSON for programs that correct
their own workbooks.

Exit status: 0 success, 1 the workbook has problems, 2 wrong usage or a file error.";

/// The largest file read.
const MAX_FILE_BYTES: u64 = 128 * 1024 * 1024;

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
}

fn parse_args() -> Result<Args, String> {
    let mut args = std::env::args().skip(1);
    let command = args.next().ok_or("no command given")?;
    let mut out = Args {
        command,
        input: None,
        output: None,
        json: false,
    };
    while let Some(a) = args.next() {
        match a.as_str() {
            "-o" | "--output" => out.output = Some(args.next().ok_or("-o needs a file name")?),
            "--json" => out.json = true,
            "-" => out.input = Some(a),
            s if s.starts_with('-') => return Err(format!("unknown option {s}")),
            _ if out.input.is_none() => out.input = Some(a),
            _ => return Err(format!("unexpected argument {a}")),
        }
    }
    Ok(out)
}

fn print_warnings(warnings: &[heseb::Problem]) {
    for w in warnings {
        eprintln!("warning: {w}");
    }
}

fn run() -> Result<ExitCode, String> {
    let args = parse_args()?;
    let limits = heseb::Limits::default();
    match args.command.as_str() {
        "schema" => {
            let text = serde_json::to_string_pretty(&heseb::schema()).map_err(|e| e.to_string())?;
            println!("{text}");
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
            let result = heseb::plan(&json, &limits).and_then(|plan| {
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
                        eprintln!("{report}");
                    } else {
                        print_warnings(&plan.warnings);
                    }
                    Ok(ExitCode::SUCCESS)
                }
                Err(e) => {
                    if args.json {
                        eprintln!("{}", e.to_json());
                    } else {
                        eprintln!("{e}");
                    }
                    Ok(match e {
                        heseb::Error::Output(_) => ExitCode::from(2),
                        _ => ExitCode::from(1),
                    })
                }
            }
        }
        "help" | "--help" | "-h" => {
            println!("{USAGE}");
            Ok(ExitCode::SUCCESS)
        }
        other => Err(format!("unknown command {other}")),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(e) => {
            eprintln!("heseb: {e}\n\n{USAGE}");
            ExitCode::from(2)
        }
    }
}
