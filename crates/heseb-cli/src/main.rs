//! The `heseb` command: `render`, `check`, `edit`, `inspect`, `schema`
//! and `example`.

use std::io::{Read, Write};
use std::process::ExitCode;

const USAGE: &str = "\
heseb - write Excel workbooks from JSON

Usage:
  heseb render <input.json> -o <output.xlsx> [--file [name=]<file>]... [<data>] [--json]
  heseb check  <input.json> [--file [name=]<file>]... [<data>] [--json]
  heseb edit <workbook.xlsx> <changes.json> -o <output.xlsx> [--file [name=]<file>]... [<data>] [--json]
  heseb inspect <workbook.xlsx>
  heseb schema [<part>[,<part>]...]
  heseb example <part>

<data> is [--data <data.json>] [--csv <name>=<table.csv>]... [--separator <sign or tab>]
[--decimal <. or ,>] [--csv-text <name>.<column>]...
render, edit and inspect also take --password-file <file>; render, check and
edit take --closed.

<input.json> may be - to read standard input; -o - writes to standard output.
check reads the JSON a workbook is made from, checks every formula and
calculates it, and writes nothing. To look at a finished workbook, use inspect.
--data lays the data of a JSON file over that of the input, for tables that
take their rows \"from\" it and for placeholders.
--csv hands over a table as data under a name; its first line names the columns.
--separator says what stands between the cells of these tables; without it, the
sign counts that gives every line as many cells as the first.
--decimal says what stands before the decimal places, where a table leaves it
open whether 1.234 is a little more than one or more than a thousand.
--csv-text <name>.<column> keeps a column as it is written, such as article numbers.
--file hands over a picture the workbook may name, under its file name or
under the name in front of \"=\". Heseb reads no other files and never uses
the network.
edit changes an existing workbook or template: the cells the changes name
get new content, sheets get or lose charts, pivot tables, pictures, rules, notes and links,
formulas are calculated again, and everything else stays as it is. inspect
prints what a workbook holds: sheets, names, tables and what lies on them.
schema prints the JSON Schema of the format. It is long; with the name of a
part only what belongs to it: cells, style, table, chart, pivot, conditional,
validation, shape, print. schema edit prints that of the changes, schema add
that of the pictures, rules, notes and links a workbook gets or loses,
schema add-chart that of charts, schema add-pivot that of pivot tables and slicers,
schema layout that of merged cells, tables over cells, view, protection and print.
example prints a short workbook that shows a part and can be rendered;
example edit, add, add-chart, add-pivot and layout print changes for the workbook of
example table.
--password-file names a file with a password. render and edit encrypt the
workbook they write with it; edit and inspect open one that is encrypted
with it.
--closed refuses new formulas that reach out of the workbook when Excel
calculates them, such as WEBSERVICE and IMAGE, and links by HYPERLINK to files
or programs. Without it a warning names them. edit then also refuses a workbook
that still holds anything of the kind after the changes: formulas, macros,
controls, embedded files, or parts from outside. inspect lists it as outside.
--json prints problems and warnings as JSON for programs that correct
their own workbooks.

Exit status: 0 success, 1 the workbook has problems, 2 wrong usage or a file error.";

/// The largest file read.
const MAX_FILE_BYTES: u64 = 128 * 1024 * 1024;

/// JSON for a screen. Characters that steer a terminal stand in texts only,
/// where JSON may write them as numbers.
fn plain(json: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(json.len());
    for c in json.chars() {
        if c != '\n' && heseb::decode::steers(c) {
            for unit in c.encode_utf16(&mut [0; 2]) {
                let _ = write!(out, "\\u{unit:04x}");
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Prints JSON to standard output. A reader that has gone away is no reason
/// to crash.
fn out(text: &str) {
    let mut o = std::io::stdout().lock();
    let _ = writeln!(o, "{}", plain(text));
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

/// The marks a workbook starts with: a ZIP file, or one that is encrypted.
fn is_workbook(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04") || office_lock::is_locked(bytes)
}

/// Reads the JSON a command is given, and says which command fits better
/// where it is given a workbook instead.
fn read_json(path: &str, command: &str) -> Result<String, String> {
    let bytes = read_bytes(path)?;
    if is_workbook(&bytes) {
        return Err(if command == "edit" {
            format!(
                "{path} is a workbook, not the JSON with the changes; \
                 edit takes the workbook first: heseb edit book.xlsx changes.json -o out.xlsx"
            )
        } else {
            format!(
                "{path} is a workbook, not JSON; {command} reads the JSON a workbook is made from. \
                 To look at a workbook use heseb inspect {path}"
            )
        });
    }
    String::from_utf8(bytes).map_err(|_| format!("{path} is not UTF-8 text"))
}

/// Says which command fits better where a workbook is expected and JSON is
/// given.
fn not_json(path: &str, bytes: &[u8], command: &str) -> Result<(), String> {
    let text = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    if text.trim_ascii_start().starts_with(b"{") {
        let fits = if command == "edit" {
            "edit takes the workbook first and then the JSON with the changes: \
             heseb edit book.xlsx changes.json -o out.xlsx"
        } else {
            "to check the JSON use heseb check, to make a workbook from it heseb render"
        };
        return Err(format!("{path} is JSON, not a workbook; {fits}"));
    }
    Ok(())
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
        replace(std::path::Path::new(output), bytes)
            .map_err(|e| format!("cannot write {output}: {e}"))
    }
}

/// Writes a file beside its place and then puts it there, so that the file
/// that was there stays whole if something goes wrong on the way.
fn replace(output: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::ErrorKind;
    // What stands for something open already, such as /dev/stdout, is not
    // replaced, whatever it leads to.
    if output.starts_with("/dev") {
        return std::fs::write(output, bytes);
    }
    // Where a link leads, the file is replaced and not the link.
    let place = match std::fs::canonicalize(output) {
        Ok(p) => p,
        // A link that leads to nothing yet is followed when it is opened.
        Err(_) if output.is_symlink() => return std::fs::write(output, bytes),
        Err(_) => output.to_owned(),
    };
    let old = std::fs::metadata(&place).ok();
    if old.as_ref().is_some_and(|m| !m.is_file()) {
        // A pipe or a device.
        return std::fs::write(&place, bytes);
    }
    if old.is_some() {
        // Only what may be written is replaced; the folder decides alone
        // whether another file can be put in its place.
        std::fs::OpenOptions::new().write(true).open(&place)?;
    }
    #[cfg(unix)]
    if old
        .as_ref()
        .is_some_and(|m| std::os::unix::fs::MetadataExt::nlink(m) > 1)
    {
        // The file has other names too, which are to show the same.
        return std::fs::write(&place, bytes);
    }
    if place.file_name().is_none() {
        return Err(ErrorKind::InvalidInput.into());
    }
    let mut options = std::fs::OpenOptions::new();
    // Never through something that is there already.
    options.write(true).create_new(true);
    #[cfg(unix)]
    if old.is_some() {
        use std::os::unix::fs::OpenOptionsExt;
        // As open as the old file only once it has the same rights.
        options.mode(0o600);
    }
    let mut beside = place.clone();
    let mut opened = Err(ErrorKind::AlreadyExists.into());
    // A run that was cut off may have left one of these behind.
    for n in 0..100 {
        beside = place.with_file_name(format!(".heseb-{}-{n}", std::process::id()));
        opened = options.open(&beside);
        if !matches!(&opened, Err(e) if e.kind() == ErrorKind::AlreadyExists) {
            break;
        }
    }
    let mut file = match opened {
        Ok(f) => f,
        // The file may be written, but none beside it.
        Err(e)
            if old.is_some()
                && matches!(
                    e.kind(),
                    ErrorKind::PermissionDenied | ErrorKind::InvalidFilename
                ) =>
        {
            return std::fs::write(&place, bytes);
        }
        Err(e) => return Err(e),
    };
    let done = file
        .write_all(bytes)
        .and_then(|()| match &old {
            Some(m) => file.set_permissions(m.permissions()),
            None => Ok(()),
        })
        .and_then(|()| file.sync_all())
        .and_then(|()| std::fs::rename(&beside, &place));
    if done.is_err() {
        let _ = std::fs::remove_file(&beside);
    }
    done
}

/// Reports an error and gives the exit status for it.
fn failed(e: &heseb::Error, json: bool) -> ExitCode {
    if json {
        err!("{}", plain(&e.to_json().to_string()));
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
    tables: Vec<String>,
    texts: Vec<String>,
    separator: Option<char>,
    decimal: Option<char>,
    files: Vec<String>,
    password_file: Option<String>,
    closed: bool,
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
        tables: Vec::new(),
        texts: Vec::new(),
        separator: None,
        decimal: None,
        files: Vec::new(),
        password_file: None,
        closed: false,
    };
    while let Some(a) = args.next() {
        match a.as_str() {
            "-o" | "--output" => out.output = Some(args.next().ok_or("-o needs a file name")?),
            "--json" => out.json = true,
            "--closed" => out.closed = true,
            "--data" => out.data = Some(args.next().ok_or("--data needs a file name")?),
            "--csv" => out
                .tables
                .push(args.next().ok_or("--csv needs a name and a file")?),
            "--csv-text" => out
                .texts
                .push(args.next().ok_or("--csv-text needs a table and a column")?),
            "--separator" => {
                let given = args.next().unwrap_or_default();
                let mut chars = given.chars();
                out.separator = match (given.as_str(), chars.next(), chars.next()) {
                    ("tab", ..) => Some('\t'),
                    (_, Some(c), None) => Some(c),
                    _ => return Err("--separator needs one sign, such as \";\", or tab".into()),
                };
            }
            "--decimal" => {
                out.decimal = match args.next().as_deref() {
                    Some(".") => Some('.'),
                    Some(",") => Some(','),
                    _ => return Err("--decimal needs a point or a comma".into()),
                }
            }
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

/// Reads the tables that are handed over, each with its name. The inner error
/// is one of their content.
fn load_tables(
    args: &Args,
) -> Result<Result<Vec<(String, heseb::csv::Table)>, heseb::Error>, String> {
    let mut texts: Vec<(&str, &str)> = Vec::new();
    for text in &args.texts {
        // A point may be part of the name as well; the longest name counts.
        let names = args.tables.iter().filter_map(|t| t.split_once('='));
        let found = names
            .filter_map(|(n, _)| Some((n, text.strip_prefix(n)?.strip_prefix('.')?)))
            .max_by_key(|(n, _)| n.len());
        let Some(found) = found.filter(|(_, column)| !column.is_empty()) else {
            return Err(match text.split_once('.') {
                Some((table, column)) if !column.is_empty() => {
                    format!("--csv-text names the table {table}, but no --csv does")
                }
                _ => format!("--csv-text {text} should be written as name.column"),
            });
        };
        texts.push(found);
    }
    let mut out: Vec<(String, heseb::csv::Table)> = Vec::new();
    for table in &args.tables {
        let (name, path) = table
            .split_once('=')
            .filter(|(name, path)| !name.is_empty() && !path.is_empty())
            .ok_or_else(|| format!("--csv {table} should be written as name=file.csv"))?;
        if out.iter().any(|(n, _)| n == name) {
            return Err(format!("two tables are handed over as {name}"));
        }
        let of_table = texts.iter().filter(|(t, _)| *t == name);
        let options = heseb::csv::CsvOptions {
            decimal: args.decimal,
            delimiter: args.separator,
            texts: of_table.map(|(_, column)| (*column).to_owned()).collect(),
        };
        match heseb::csv::table(&read_bytes(path)?, options) {
            Ok(table) => out.push((name.to_owned(), table)),
            Err(e) => {
                return Ok(Err(heseb::Error::Invalid(vec![heseb::Problem {
                    path: format!("/data/{}", name.replace('~', "~0").replace('/', "~1")),
                    message: format!("the table {path} cannot be taken: {e}"),
                    hint: None,
                }])));
            }
        }
    }
    Ok(Ok(out))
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
fn read_workbook(path: &str, password: Option<&String>, command: &str) -> Result<Vec<u8>, String> {
    let bytes = read_bytes(path)?;
    not_json(path, &bytes, command)?;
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
    let limits = heseb::Limits {
        closed: args.closed,
        ..heseb::Limits::default()
    };
    if args.closed && !matches!(args.command.as_str(), "render" | "check" | "edit") {
        return Err(format!("{} does not take --closed", args.command));
    }
    if let (Some(extra), false) = (&args.second, args.command == "edit") {
        return Err(format!("unexpected argument {extra}"));
    }
    if args.password_file.is_some()
        && !matches!(args.command.as_str(), "render" | "edit" | "inspect")
    {
        return Err(format!("{} takes no password", args.command));
    }
    if (args.data.is_some() || !args.tables.is_empty() || !args.texts.is_empty())
        && !matches!(args.command.as_str(), "render" | "check" | "edit")
    {
        return Err(format!("{} takes no data", args.command));
    }
    if (args.decimal.is_some() || args.separator.is_some()) && args.tables.is_empty() {
        return Err("--decimal and --separator go with --csv".into());
    }
    let mut inputs: Vec<&str> = args
        .tables
        .iter()
        .filter_map(|t| t.split_once('='))
        .map(|(_, p)| p)
        .collect();
    inputs.extend(
        [&args.input, &args.second, &args.data, &args.password_file]
            .into_iter()
            .flatten()
            .map(String::as_str),
    );
    if inputs.iter().filter(|i| **i == "-").count() > 1 {
        return Err("only one of the inputs can be standard input".into());
    }
    let tables = match load_tables(&args)? {
        Ok(t) => t,
        Err(e) => return Ok(failed(&e, args.json)),
    };
    let password = read_password(args.password_file.as_ref())?;
    let password = password.as_ref();
    match args.command.as_str() {
        "schema" => {
            let schema = match args.input.as_deref() {
                None => heseb::schema(),
                Some(parts) => heseb::parts::schema_of(parts)?,
            };
            // Mostly read by programs and models: no spaces for looks.
            out(&schema.to_string());
            Ok(ExitCode::SUCCESS)
        }
        "example" => {
            let names: Vec<&str> = heseb::parts::parts().map(|p| p.0).collect();
            let part = args
                .input
                .as_deref()
                .ok_or_else(|| format!("example needs the name of a part: {}", names.join(", ")))?;
            out(heseb::parts::example(part)?.trim_end());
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
            let json = read_json(&input, &args.command)?;
            let mut data = args.data.as_deref().map(open_data).transpose()?;
            let files = load_files(&args.files)?;
            let handed = heseb::Handed {
                json: data.as_mut().map(|d| d as &mut dyn Read),
                tables,
            };
            let read = heseb::parse_with(&json, handed, &limits);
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
                        err!("{}", plain(&report.to_string()));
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
            let xlsx = read_workbook(&workbook, password, "edit")?;
            let json = read_json(&changes, "edit")?;
            let files = load_files(&args.files)?;
            let mut data = args.data.as_deref().map(open_data).transpose()?;
            let handed = heseb::Handed {
                json: data.as_mut().map(|d| d as &mut dyn Read),
                tables,
            };
            match heseb::edit::edit_with_files(&xlsx, &json, handed, &files, &limits) {
                Ok(done) => {
                    write_workbook(&output, &done.xlsx, password)?;
                    if args.json {
                        let report = serde_json::json!({
                            "ok": true,
                            "changed": done.changed,
                            "rows_added": done.rows_added,
                            "restyled": done.restyled,
                            "rows_removed": done.rows_removed,
                            "recalculated": done.recalculated,
                            "unchecked": done.unchecked,
                            "kept": done.kept,
                            "left_to_excel": done.left_to_excel,
                            "currency": done.currency,
                            "warnings": heseb::warnings_json(&done.warnings),
                        });
                        err!("{}", plain(&report.to_string()));
                    } else {
                        print_warnings(&done.warnings);
                        if let Some(sign) = &done.currency {
                            err!("currency: {} (read from the workbook)", plain(sign));
                        }
                    }
                    Ok(ExitCode::SUCCESS)
                }
                Err(e) => Ok(failed(&e, args.json)),
            }
        }
        "inspect" => {
            let workbook = args.input.ok_or("no workbook given")?;
            let xlsx = read_workbook(&workbook, password, "inspect")?;
            match heseb::edit::inspect(&xlsx, &limits) {
                Ok(seen) => {
                    out(&serde_json::to_string_pretty(&seen).map_err(|e| e.to_string())?);
                    Ok(ExitCode::SUCCESS)
                }
                Err(e) => Ok(failed(&e, args.json)),
            }
        }
        "help" | "--help" | "-h" => {
            let _ = writeln!(std::io::stdout().lock(), "{USAGE}");
            Ok(ExitCode::SUCCESS)
        }
        other => Err(format!("unknown command {other}")),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(e) => {
            err!("heseb: {}", heseb::decode::visible(&e));
            // What was asked for was right if a file is the trouble.
            // And where the names of the parts are, the rest only hides them.
            let said = ["cannot ", "there is no part ", "example needs "];
            let pointed = [" is a workbook, not ", " is JSON, not a workbook"];
            if !said.iter().any(|s| e.starts_with(s)) && !pointed.iter().any(|p| e.contains(p)) {
                err!("\n{USAGE}");
            }
            ExitCode::from(2)
        }
    }
}
