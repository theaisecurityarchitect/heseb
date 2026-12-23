//! The command as a person or a program runs it.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

fn heseb() -> Command {
    Command::new(env!("CARGO_BIN_EXE_heseb"))
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A fresh directory for the files of one test.
fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a directory");
    dir
}

fn with_input(mut cmd: Command, input: &str) -> Output {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the command starts");
    let written = child
        .stdin
        .take()
        .expect("stdin")
        .write_all(input.as_bytes());
    // A command that turns down its other files ends without reading this;
    // what it says and its status are looked at all the same.
    if let Err(e) = written {
        assert_eq!(e.kind(), std::io::ErrorKind::BrokenPipe, "{e}");
    }
    child.wait_with_output().expect("the command ends")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// A PNG of one pixel.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x64, 0x60, 0xf8, 0x5f,
    0x0f, 0x00, 0x02, 0x87, 0x01, 0x80, 0xeb, 0x47, 0xba, 0x92, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

#[test]
fn render_writes_a_workbook() {
    let dir = scratch("render");
    let out = dir.join("budget.xlsx");
    let o = heseb()
        .arg("render")
        .arg(root().join("examples/budget.json"))
        .arg("-o")
        .arg(&out)
        .arg("--json")
        .output()
        .expect("the command runs");
    assert!(o.status.success(), "{}", text(&o.stderr));
    let report: serde_json::Value = serde_json::from_slice(&o.stderr).expect("a JSON report");
    assert_eq!(report["ok"], true);
    assert_eq!(report["calculated"], true);
    assert_eq!(report["warnings"], serde_json::json!([]));
    let bytes = std::fs::read(&out).expect("the workbook");
    assert!(bytes.starts_with(b"PK\x03\x04") && bytes.len() > 2000);
    // The same input gives the same file, also through the command.
    let again = heseb()
        .arg("render")
        .arg(root().join("examples/budget.json"))
        .args(["-o", "-"])
        .output()
        .expect("the command runs");
    assert!(again.status.success());
    assert_eq!(again.stdout, bytes);
}

#[test]
fn check_reports_problems_with_their_place() {
    let bad =
        r#"{ "heseb": 1, "sheets": [{ "name": "S", "rows": [[1, { "formula": "=SUMM(A1)" }]] }] }"#;
    let mut cmd = heseb();
    cmd.args(["check", "-", "--json"]);
    let o = with_input(cmd, bad);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o.stderr));
    assert!(o.stdout.is_empty());
    let report: serde_json::Value = serde_json::from_slice(&o.stderr).expect("a JSON report");
    assert_eq!(report["error"], "invalid");
    let p = &report["problems"][0];
    assert_eq!(p["path"], "/sheets/0/rows/0/1");
    assert!(text(&o.stderr).contains("SUM"), "{}", text(&o.stderr));

    let mut cmd = heseb();
    cmd.args(["check", "-"]);
    let o = with_input(cmd, "{ not json");
    assert_eq!(o.status.code(), Some(1));
    assert!(
        text(&o.stderr).contains("not valid JSON at line 1"),
        "{}",
        text(&o.stderr)
    );

    let good =
        r#"{ "heseb": 1, "sheets": [{ "name": "S", "rows": [[1, { "formula": "=A1*2" }]] }] }"#;
    let mut cmd = heseb();
    cmd.args(["check", "-"]);
    let o = with_input(cmd, good);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o.stderr));
    assert!(o.stdout.is_empty() && o.stderr.is_empty());
}

#[test]
fn pictures_are_handed_over_by_name() {
    let dir = scratch("pictures");
    let png = dir.join("pixel.png");
    std::fs::write(&png, PNG).expect("the picture");
    let json = r#"{ "heseb": 1, "sheets": [{ "name": "S",
        "images": [{ "src": "logo", "at": "B2", "width": 40 }, { "src": "pixel.png", "at": "D2" }] }] }"#;
    let out = dir.join("p.xlsx");

    // Without the files the workbook is turned down; nothing is read from
    // the disk on the say of the JSON.
    let mut cmd = heseb();
    cmd.current_dir(&dir).args(["render", "-", "-o"]).arg(&out);
    let o = with_input(cmd, json);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        text(&o.stderr).contains("there is no file named \"logo\""),
        "{}",
        text(&o.stderr)
    );
    assert!(!out.exists());

    let mut cmd = heseb();
    cmd.args(["render", "-", "-o"])
        .arg(&out)
        .arg("--file")
        .arg(format!("logo={}", png.display()))
        .arg("--file")
        .arg(&png);
    let o = with_input(cmd, json);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o.stderr));
    let bytes = std::fs::read(&out).expect("the workbook");
    let needle = b"xl/media/image1.png";
    assert!(bytes.windows(needle.len()).any(|w| w == needle));
}

#[test]
fn schema_and_usage() {
    let o = heseb().arg("schema").output().expect("the command runs");
    assert!(o.status.success());
    let schema: serde_json::Value = serde_json::from_slice(&o.stdout).expect("a JSON Schema");
    assert!(schema["$defs"]["Sheet"]["properties"]["text_boxes"].is_object());
    assert_eq!(schema["$defs"]["Sheet"]["additionalProperties"], false);

    // A reader that stops early does not make the command crash.
    let mut child = heseb()
        .arg("schema")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the command starts");
    drop(child.stdout.take());
    let o = child.wait_with_output().expect("the command ends");
    assert!(!text(&o.stderr).contains("panicked"), "{}", text(&o.stderr));

    for args in [
        &[][..],
        &["frobnicate"],
        &["render", "x.json"],
        &["check", "x.json", "-o", "y.xlsx"],
        &["render", "x.json", "-o", "y.xlsx", "--nope"],
        &["render", "/nonexistent/x.json", "-o", "y.xlsx"],
    ] {
        let o = heseb().args(args).output().expect("the command runs");
        assert_eq!(o.status.code(), Some(2), "{args:?}: {}", text(&o.stderr));
        assert!(text(&o.stderr).starts_with("heseb: "), "{args:?}");
    }
    let o = heseb().arg("--help").output().expect("the command runs");
    assert!(o.status.success() && text(&o.stdout).contains("Usage:"));
}

#[test]
fn an_existing_workbook_is_inspected_and_changed() {
    let dir = scratch("edit");
    let first = dir.join("budget.xlsx");
    let out = heseb()
        .arg("render")
        .arg(root().join("examples/budget.json"))
        .arg("-o")
        .arg(&first)
        .output()
        .expect("the command runs");
    assert!(out.status.success(), "{}", text(&out.stderr));

    let seen = heseb()
        .arg("inspect")
        .arg(&first)
        .output()
        .expect("the command runs");
    assert!(seen.status.success(), "{}", text(&seen.stderr));
    let seen: serde_json::Value = serde_json::from_slice(&seen.stdout).expect("JSON");
    assert_eq!(seen["sheets"][0]["name"], "Budget");

    // The changes come from standard input, the report goes to standard
    // error.
    let second = dir.join("changed.xlsx");
    let mut cmd = heseb();
    cmd.arg("edit")
        .arg(&first)
        .arg("-")
        .arg("-o")
        .arg(&second)
        .arg("--json");
    let done = with_input(
        cmd,
        r#"{ "heseb": 1, "cells": { "Budget": { "B5:M5": 5000 } } }"#,
    );
    assert!(done.status.success(), "{}", text(&done.stderr));
    let report: serde_json::Value = serde_json::from_slice(&done.stderr).expect("JSON");
    assert_eq!(report["ok"], true);
    assert_eq!(report["changed"], 12);
    assert_eq!(report["left_to_excel"], 0);
    assert!(report["recalculated"].as_u64().expect("a count") > 12);
    assert!(std::fs::read(&second).expect("a file").starts_with(b"PK"));

    // Problems with the changes give status 1, a file that is no workbook
    // status 2; neither writes a file.
    let third = dir.join("never.xlsx");
    let mut cmd = heseb();
    cmd.arg("edit").arg(&first).arg("-").arg("-o").arg(&third);
    let bad = with_input(cmd, r#"{ "heseb": 1, "cells": { "Budgte": { "A1": 1 } } }"#);
    assert_eq!(bad.status.code(), Some(1));
    assert!(
        text(&bad.stderr).contains("Budget"),
        "{}",
        text(&bad.stderr)
    );
    let mut cmd = heseb();
    cmd.arg("edit")
        .arg(root().join("examples/budget.json"))
        .arg("-")
        .arg("-o")
        .arg(&third);
    let bad = with_input(cmd, r#"{ "heseb": 1 }"#);
    assert_eq!(bad.status.code(), Some(2), "{}", text(&bad.stderr));
    assert!(!third.exists());

    let schema = heseb()
        .args(["schema", "edit"])
        .output()
        .expect("the command runs");
    let schema: serde_json::Value = serde_json::from_slice(&schema.stdout).expect("JSON");
    assert!(schema.to_string().contains("TaxRate"));
    let run = |args: &[&str]| heseb().args(args).output().expect("the command runs");
    let part = run(&["schema", "table,chart"]);
    assert!(part.status.success() && text(&part.stdout).contains("\"Series\""));
    assert!(run(&["example", "chart"]).stdout.starts_with(b"{"));
    for args in [
        &["schema", "tabel"][..],
        &["example", "tabel"],
        &["example"],
    ] {
        let o = run(args);
        let said = text(&o.stderr);
        assert_eq!(o.status.code(), Some(2));
        assert!(
            said.contains("cells, style, table") && !said.contains("Usage"),
            "{said}"
        );
    }
    let extra = heseb()
        .args(["check", "a.json", "b.json"])
        .output()
        .expect("the command runs");
    assert_eq!(extra.status.code(), Some(2));
}

#[test]
fn workbooks_with_a_password() {
    let dir = scratch("password");
    let file = |name: &str, content: &str| {
        let path = dir.join(name);
        std::fs::write(&path, content).expect("a file");
        path
    };
    let book = file(
        "in.json",
        r#"{ "heseb": 1, "sheets": [{ "name": "S", "rows": [[1, { "formula": "=A1*2" }]] }] }"#,
    );
    let changes = file(
        "edit.json",
        r#"{ "heseb": 1, "cells": { "S": { "A1": 5 } } }"#,
    );
    let (right, wrong) = (file("right", "Grün 7\r\n"), file("wrong", "Grün 8"));
    let (one, two) = (dir.join("one.xlsx"), dir.join("two.xlsx"));
    let run = |args: &[&dyn AsRef<std::ffi::OsStr>]| {
        let mut c = heseb();
        for a in args {
            c.arg(a.as_ref());
        }
        let o = c.output().expect("the command runs");
        (o.status.code(), text(&o.stdout), text(&o.stderr))
    };
    let p = "--password-file";
    assert_eq!(run(&[&"render", &book, &"-o", &one, &p, &right]).0, Some(0));
    assert!(
        std::fs::read(&one)
            .expect("a file")
            .starts_with(&[0xd0, 0xcf])
    );
    let (code, _, said) = run(&[&"inspect", &one]);
    assert!(
        code == Some(2) && said.contains("--password-file"),
        "{said}"
    );
    let (code, _, said) = run(&[&"inspect", &one, &p, &wrong]);
    assert!(code == Some(2) && said.contains("does not open"), "{said}");
    assert!(
        run(&[&"inspect", &one, &p, &right])
            .1
            .contains("\"used\": \"A1:B1\"")
    );
    // What is changed stays encrypted.
    assert_eq!(
        run(&[&"edit", &one, &changes, &"-o", &two, &p, &right]).0,
        Some(0)
    );
    assert_eq!(run(&[&"inspect", &two]).0, Some(2));
    assert_eq!(run(&[&"inspect", &two, &p, &right]).0, Some(0));
    let (code, _, said) = run(&[&"check", &book, &p, &right]);
    assert!(
        code == Some(2) && said.contains("takes no password"),
        "{said}"
    );
    // Some editors put a mark before the text. More than one line is none.
    let marked = file("marked", "\u{FEFF}Grün 7\n");
    assert_eq!(run(&[&"inspect", &two, &p, &marked]).0, Some(0));
    for (name, content) in [("lines", "Grün 7\n\n"), ("tab", "\tGrün 7")] {
        let (code, _, said) = run(&[&"inspect", &two, &p, &file(name, content)]);
        assert!(code == Some(2) && said.contains("on one line"), "{said}");
    }
    let empty = file("empty", "\n");
    let (code, _, said) = run(&[&"render", &book, &"-o", &two, &p, &empty]);
    assert!(code == Some(2) && said.contains("1 to 255"), "{said}");
}

#[test]
fn data_is_handed_over() {
    let dir = scratch("data");
    let at = |name: &str| dir.join(name);
    std::fs::write(
        at("book.json"),
        r#"{ "heseb": 1, "data": { "items": [{ "Item": "old", "Net": 0 }] }, "sheets": [{ "name": "S",
            "tables": [{ "name": "Items", "from": "items", "columns": ["Item", { "name": "Net", "total": "sum" }] }] }] }"#,
    )
    .unwrap();
    std::fs::write(
        at("data.json"),
        r#"{ "items": [{ "Item": "Desk", "Net": 320 }, { "Item": "Chair", "Net": 140 }] }"#,
    )
    .unwrap();
    std::fs::write(
        at("more.json"),
        r#"{ "heseb": 1, "tables": { "Items": { "from": "items" } } }"#,
    )
    .unwrap();
    let run = |args: &[&str]| {
        let out = heseb().current_dir(&dir).args(args).output().unwrap();
        (out.status.code(), text(&out.stderr), text(&out.stdout))
    };
    let (code, err, _) = run(&["render", "book.json", "--data", "data.json", "-o", "a.xlsx"]);
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let (code, err, _) = run(&[
        "edit",
        "a.xlsx",
        "more.json",
        "--data",
        "data.json",
        "-o",
        "b.xlsx",
        "--json",
    ]);
    assert_eq!(code, Some(0), "{err}");
    assert!(err.contains("\"rows_added\":2"), "{err}");
    let (_, _, seen) = run(&["inspect", "b.xlsx"]);
    assert!(seen.contains("A1:B6"), "{seen}");
    let (code, err, _) = run(&["inspect", "b.xlsx", "--data", "data.json"]);
    assert_eq!(code, Some(2), "{err}");
    let (code, err, _) = run(&["check", "-", "--data", "-"]);
    assert_eq!(code, Some(2), "{err}");
}

#[test]
fn a_table_in_csv_is_data() {
    let dir = scratch("csv");
    let file = |name: &str, text: &str| {
        let path = dir.join(name);
        std::fs::write(&path, text).expect("a file");
        path
    };
    let table = file(
        "items.csv",
        "\u{feff}No.;Unit price;Item\r\n007;1.234,50;\"=1+1\"\r\n010;2,5;Chair\r\n",
    );
    let book = file(
        "book.json",
        r#"{ "heseb": 1, "sheets": [{ "name": "S",
            "tables": [{ "name": "T", "at": "A1", "from": "items", "columns": ["No.", "Unit price", "Item"] }],
            "cells": { "F1": "{{items.1.Unit_price}}", "F2": "{{items.0.Item}}" } }] }"#,
    );
    let out = dir.join("out.xlsx");
    let mut named = std::ffi::OsString::from("items=");
    named.push(&table);
    let run = |more: &[&str]| {
        let mut cmd = heseb();
        cmd.arg("render").arg(&book).arg("-o").arg(&out);
        cmd.arg("--csv").arg(&named).args(more);
        cmd.output().expect("the command runs")
    };
    let o = run(&["--csv-text", "items.No."]);
    assert!(o.status.success(), "{}", text(&o.stderr));
    let seen = heseb().arg("inspect").arg(&out).output().expect("it runs");
    let seen = text(&seen.stdout);
    for want in ["No.", "Unit price", "Item"] {
        assert!(seen.contains(want), "{want}: {seen}");
    }
    let o = run(&["--csv-text", "other.No"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(text(&o.stderr).contains("no --csv does"));
    let o = run(&["--decimal", "x"]);
    assert_eq!(o.status.code(), Some(2));
    let twice = named.to_string_lossy().into_owned();
    let o = run(&["--csv", &twice]);
    assert!(text(&o.stderr).contains("two tables"));
    // What is wrong in a table is a problem like others.
    let odd = file("odd.csv", "a;a\n1;2\n");
    let odd = format!("q1.x={}", odd.display());
    let o = run(&["--csv", &odd, "--json"]);
    assert_eq!(o.status.code(), Some(1));
    let said: serde_json::Value = serde_json::from_slice(&o.stderr).expect("JSON");
    assert!(said.to_string().contains("/data/q1.x"), "{said}");
    let good = file("good.csv", "a\n1.10\n");
    let good = format!("q1.x={}", good.display());
    let o = run(&["--csv", &good, "--csv-text", "q1.x.a"]);
    assert!(o.status.success(), "{}", text(&o.stderr));
    // Two signs could stand between the cells.
    let open = file("open.csv", "a, b;c\n1;1,50\n");
    let open = format!("q2={}", open.display());
    let o = run(&["--csv", &open]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o.stderr));
    let o = run(&["--csv", &open, "--separator", ";"]);
    assert!(o.status.success(), "{}", text(&o.stderr));
    let o = heseb()
        .args(["inspect", "x.xlsx", "--decimal", ","])
        .output()
        .expect("it runs");
    assert!(text(&o.stderr).contains("go with --csv"));
}

#[test]
fn nothing_steers_the_terminal() {
    let dir = scratch("steers");
    let file = dir.join("a.json");
    let doc = "{\"heseb\":1,\"sheets\":[{\"name\":\"S\",\"cells\":{\"\\u001b[2J\\u202e\\nwarning: x\":1}}]}";
    std::fs::write(&file, doc).expect("a file");
    for json in [false, true] {
        let mut cmd = heseb();
        cmd.arg("check").arg(&file);
        if json {
            cmd.arg("--json");
        }
        let out = cmd.output().expect("runs");
        let said = text(&out.stderr);
        assert!(said.contains("[2J"), "{said}");
        assert!(
            !said.contains(['\u{1b}', '\u{202e}']) && !said.contains("\nwarning: x"),
            "{said:?}"
        );
    }
    let out = heseb()
        .args(["check", "no\u{1b}[31mfile"])
        .output()
        .expect("runs");
    assert!(!text(&out.stderr).contains('\u{1b}'));
}

/// The file that is there is replaced as a whole, with its rights and behind
/// a link, and nothing is left beside it.
#[test]
fn a_file_is_replaced_as_a_whole() {
    let dir = scratch("replace");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder");
    let input = dir.join("a.json");
    std::fs::write(
        &input,
        r#"{"heseb":1,"sheets":[{"name":"S","cells":{"A1":1}}]}"#,
    )
    .expect("a file");
    let render = |to: &std::path::Path| {
        let mut cmd = heseb();
        cmd.arg("render").arg(&input).arg("-o").arg(to);
        cmd.output().expect("runs")
    };
    let place = dir.join("out.xlsx");
    assert!(render(&place).status.success());
    let fresh = std::fs::read(&place).expect("written");
    std::fs::write(&place, "old").expect("a file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |m| std::fs::Permissions::from_mode(m);
        std::fs::set_permissions(&place, mode(0o640)).expect("rights");
        let link = dir.join("link.xlsx");
        std::os::unix::fs::symlink(&place, &link).expect("a link");
        assert!(render(&link).status.success());
        assert!(link.is_symlink());
        let rights = std::fs::metadata(&place).expect("there").permissions();
        assert_eq!(rights.mode() & 0o777, 0o640);
        // One that must not be written stays.
        let kept = dir.join("kept.xlsx");
        std::fs::write(&kept, "old").expect("a file");
        std::fs::set_permissions(&kept, mode(0o400)).expect("rights");
        assert!(!render(&kept).status.success());
        assert_eq!(std::fs::read(&kept).expect("there"), b"old");
        // A second name of the file shows the new content too.
        let (one, two) = (dir.join("one.xlsx"), dir.join("two.xlsx"));
        std::fs::write(&one, "old").expect("a file");
        std::fs::hard_link(&one, &two).expect("a second name");
        assert!(render(&one).status.success());
        assert_eq!(std::fs::read(&two).expect("there"), fresh);
        // A name as long as names may be.
        let long = dir.join(format!("{}.xlsx", "a".repeat(250)));
        assert!(render(&long).status.success());
        // What is open already is written to, also if it leads to a file.
        let into = std::fs::File::create(dir.join("stream")).expect("a file");
        let mut cmd = heseb();
        cmd.arg("render").arg(&input).args(["-o", "/dev/stdout"]);
        let done = cmd.stdout(into).status().expect("runs");
        assert!(done.success());
        let got = std::fs::read(dir.join("stream")).expect("there");
        assert!(got.starts_with(&fresh), "{}", got.len());
    }
    assert!(render(&place).status.success());
    assert_eq!(std::fs::read(&place).expect("there"), fresh);
    let left = std::fs::read_dir(&dir).expect("a folder").flatten();
    for e in left {
        let name = e.file_name().to_string_lossy().into_owned();
        assert!(!name.starts_with('.'), "{name}");
    }
}

#[test]
fn formulas_that_reach_out_can_be_refused() {
    let doc = r#"{"heseb":1,"sheets":[{"name":"S","cells":{"A1":{"formula":"=IMAGE(\"https://a.example/x\")"}}}]}"#;
    let run = |closed: bool| {
        let mut cmd = heseb();
        cmd.args(["check", "-"]);
        if closed {
            cmd.arg("--closed");
        }
        with_input(cmd, doc)
    };
    let open = run(false);
    assert!(open.status.success());
    assert!(text(&open.stderr).contains("reach out of the workbook"));
    let closed = run(true);
    assert_eq!(closed.status.code(), Some(1));
    assert!(text(&closed.stderr).contains("IMAGE reaches out"));
}

#[test]
fn a_workbook_where_json_belongs_names_the_command_that_fits() {
    let dir = scratch("mixed");
    let book = dir.join("result.xlsx");
    let json = root().join("examples/budget.json");
    let made = heseb()
        .arg("render")
        .arg(&json)
        .arg("-o")
        .arg(&book)
        .output()
        .expect("the command runs");
    assert!(made.status.success(), "{}", text(&made.stderr));
    let run = |args: &[&std::ffi::OsStr]| {
        let o = heseb().args(args).output().expect("the command runs");
        assert_eq!(o.status.code(), Some(2));
        let said = text(&o.stderr);
        // The way to go is said, without the whole usage around it.
        assert!(!said.contains("Usage"), "{said}");
        said
    };
    let said = run(&["check".as_ref(), book.as_os_str()]);
    assert!(
        said.contains("is a workbook, not JSON; check reads the JSON a workbook is made from"),
        "{said}"
    );
    assert!(
        said.contains(&format!("heseb inspect {}", book.display())),
        "{said}"
    );
    let said = run(&[
        "render".as_ref(),
        book.as_os_str(),
        "-o".as_ref(),
        dir.join("x.xlsx").as_os_str(),
    ]);
    assert!(said.contains("render reads the JSON"), "{said}");
    let said = run(&["inspect".as_ref(), json.as_os_str()]);
    assert!(
        said.contains("is JSON, not a workbook; to check the JSON use heseb check"),
        "{said}"
    );
    // The two given the other way round.
    let said = run(&[
        "edit".as_ref(),
        json.as_os_str(),
        book.as_os_str(),
        "-o".as_ref(),
        dir.join("y.xlsx").as_os_str(),
    ]);
    assert!(said.contains("edit takes the workbook first"), "{said}");
    // Encrypted workbooks are workbooks too.
    let locked = dir.join("locked.xlsx");
    let bytes = std::fs::read(&book).expect("the workbook");
    std::fs::write(&locked, office_lock::lock(&bytes, "pw").expect("locked")).expect("written");
    let said = run(&["check".as_ref(), locked.as_os_str()]);
    assert!(said.contains("is a workbook, not JSON"), "{said}");
}
