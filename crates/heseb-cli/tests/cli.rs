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
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(input.as_bytes())
        .expect("input is written");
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
