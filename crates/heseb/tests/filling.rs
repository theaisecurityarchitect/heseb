//! Data filled into descriptions, and into workbooks that exist.

use std::collections::BTreeMap;
use std::io::Read;

use heseb::book::{Book, ReadLimits};
use heseb::{Error, Limits, Problem};
use serde_json::json;

mod fixture;

fn parts(bytes: &[u8]) -> BTreeMap<String, String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("a zip archive");
    let mut out = BTreeMap::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).expect("an entry");
        let mut data = Vec::new();
        f.read_to_end(&mut data).expect("content");
        let name = f.name().expect("a name").into_owned();
        out.insert(name, String::from_utf8_lossy(&data).into_owned());
    }
    out
}

fn render(doc: &serde_json::Value) -> Vec<u8> {
    heseb::render(&doc.to_string(), &Limits::default())
        .unwrap_or_else(|e| panic!("{e}"))
        .xlsx
}

fn with_data(json: &str, data: &str, limits: &Limits) -> Result<heseb::Rendered, Error> {
    let book = heseb::parse_with_data(json, Some(data), limits)?;
    heseb::render_plan(&heseb::plan_workbook(&book, limits)?)
}

fn wrong(e: Error) -> Vec<Problem> {
    match e {
        Error::Invalid(p) => p,
        e => panic!("{e}"),
    }
}

fn refused(doc: &serde_json::Value) -> Vec<Problem> {
    wrong(heseb::render(&doc.to_string(), &Limits::default()).expect_err("a problem"))
}

/// The cells of a sheet as their XML, by place.
fn cells(xlsx: &[u8], sheet: usize) -> BTreeMap<String, String> {
    let mut book = Book::open(xlsx, &ReadLimits::default()).expect("a workbook");
    let strings: Vec<String> = book.strings.iter().map(|s| s.text.clone()).collect();
    let sheet = book.sheet(sheet).expect("a sheet");
    let mut out = BTreeMap::new();
    for c in &sheet.cells {
        let raw = c.value.map(|v| sheet.slice(v).to_owned());
        let text = match c.kind {
            heseb::book::CellKind::Shared => {
                strings[raw.expect("an index").parse::<usize>().expect("a number")].clone()
            }
            heseb::book::CellKind::Inline => c.inline.as_deref().unwrap_or_default().to_owned(),
            _ => raw.unwrap_or_default(),
        };
        let f = c.formula.as_ref().map(|f| format!("={} -> ", f.text));
        out.insert(
            heseb::addr::CellRef::new(c.row, c.col).to_string(),
            format!("{}{text}", f.unwrap_or_default()),
        );
    }
    out
}

fn edit(xlsx: &[u8], change: &serde_json::Value) -> heseb::edit::Edited {
    heseb::edit::edit(xlsx, &change.to_string(), &Limits::default())
        .unwrap_or_else(|e| panic!("{e}"))
}

fn edit_refused(xlsx: &[u8], change: &serde_json::Value) -> Vec<Problem> {
    wrong(heseb::edit::edit(xlsx, &change.to_string(), &Limits::default()).expect_err("a problem"))
}

#[test]
fn a_description_is_filled() {
    let out = cells(
        &render(&json!({
            "heseb": 1, "lang": "de",
            "data": { "customer": { "name": "Müller & Söhne" }, "tax": 0.19,
                "items": [{ "text": "Tisch", "qty": 2, "price": 320.5 }, { "text": "Stuhl", "qty": 4, "price": 140 }] },
            "let": { "net": "sum(items.*.qty * items.*.price)" },
            "components": { "line": { "params": { "label": "", "v": 0 }, "content": [["{{label}}", null, "{{v}}"]] } },
            "names": { "Tax": "{{tax}}" },
            "sheets": [{ "name": "Rechnung", "rows": [
                ["Kunde {{customer.name}}"],
                { "type": "each", "in": "items", "as": "it", "index": "n",
                  "content": [["{{n}}. {{it.text}}", "{{it.qty}}", "{{it.price}}", { "formula": "=\"{{it.text}}\"&B2" }]] },
                { "type": "if", "test": "net > 1000", "content": [["groß"]], "else": [["klein"]] },
                { "type": "use", "component": "line", "with": { "label": "Netto", "v": "{{net}}" } },
                [{ "formula": "=C5*(1+Tax)" }, "{{net | currency:EUR}}", "\\{{bleibt}}"]
            ] }]
        })),
        0,
    );
    assert_eq!(out["A1"], "Kunde Müller & Söhne");
    assert_eq!(out["A2"], "1. Tisch");
    assert_eq!(out["B2"], "2");
    assert_eq!(out["C2"], "320.5");
    assert_eq!(out["A3"], "2. Stuhl");
    assert!(out["D3"].contains("\"Stuhl\""), "{}", out["D3"]);
    assert_eq!(out["A4"], "groß");
    assert_eq!(out["C5"], "1201");
    assert!(out["A6"].contains("-> 1429.1"), "{}", out["A6"]);
    assert_eq!(out["B6"], "1.201,00\u{a0}€");
    assert_eq!(out["C6"], "{{bleibt}}");
}

#[test]
fn braces_without_data_are_a_text() {
    let out = cells(
        &render(&json!({ "heseb": 1, "sheets": [{ "name": "A", "rows": [["{{x}}"]] }] })),
        0,
    );
    assert_eq!(out["A1"], "{{x}}");
}

#[test]
fn data_fills_tables_and_texts_together() {
    let doc = json!({
        "heseb": 1,
        "data": { "customer": "A", "odd": [[1, [2]], 3] },
        "sheets": [{ "name": "S", "rows": [["{{customer}}"]], "tables": [{ "at": "A3", "name": "T", "from": "orders",
            "columns": [{ "name": "Item" }, { "name": "Net" }] }] }]
    })
    .to_string();
    let data = r#"{ "customer": "B", "orders": [{ "Item": "{{customer}}", "Net": 3 }] }"#;
    let out = with_data(&doc, data, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    let out = cells(&out.xlsx, 0);
    assert_eq!(out["A1"], "B");
    // What the data says is never a placeholder.
    assert_eq!(out["A4"], "{{customer}}");
    assert_eq!(out["B4"], "3");
}

#[test]
fn texts_from_data_stay_texts() {
    let doc = |rows: serde_json::Value| {
        json!({
            "heseb": 1,
            "data": { "q": "a\"&WEBSERVICE(\"http://x\")&\"", "s": "It's", "f": "=1+1", "o": { "formula": "=1+1" } },
            "sheets": [{ "name": "It's", "rows": rows }]
        })
    };
    // Between quotation marks a quotation mark is doubled.
    let out = cells(
        &render(&doc(json!([
            [{ "formula": "=LEN(\"{{q}}\")" }, 7, "{{f}}"],
            [{ "formula": "='{{s}}'!B1" }, { "value": "{{f}}" }]
        ]))),
        0,
    );
    assert!(out["A1"].ends_with("-> 27"), "{}", out["A1"]);
    assert!(out["A2"].ends_with("-> 7"), "{}", out["A2"]);
    assert_eq!(out["C1"], "=1+1");
    assert_eq!(out["B2"], "=1+1");
    for cell in [
        json!({ "formula": "=1+{{q}}" }),
        json!({ "formula": "{{f}}" }),
        json!({ "formula": "=LEN(\"a\"&{{s}})" }),
        json!("{{o}}"),
    ] {
        let want = if cell.is_string() {
            "holds an object"
        } else {
            "quotation marks"
        };
        let p = refused(&doc(json!([[cell]])));
        assert!(p[0].message.contains(want), "{p:?}");
        assert!(p[0].path.starts_with("/sheets/0/rows/0/0"), "{p:?}");
    }
    // Outside of cells a text may be read as a formula.
    for (key, value) in [
        ("names", json!({ "N": "{{f}}" })),
        ("names", json!({ "N": { "refers": "{{f}}" } })),
        ("names", json!("{{o}}")),
    ] {
        let mut d = doc(json!([]));
        d[key] = value;
        refused(&d);
    }
    let mut d = doc(json!([]));
    d["sheets"][0]["conditional"] =
        json!([{ "range": "A1:A3", "when": "=", "value": "{{f}}", "bold": true }]);
    let p = refused(&d);
    assert!(p[0].message.contains("begins with \"=\""), "{p:?}");
    d["sheets"][0]["conditional"][0]["value"] = json!("{{s}}");
    render(&d);
    d["sheets"][0]["conditional"][0]["value"] = json!("=\"{{q}}\"");
    render(&d);
}

#[test]
fn problems_of_templates_say_where() {
    let p = refused(&json!({
        "heseb": 1, "data": { "customer": 1 },
        "sheets": [{ "name": "S", "rows": [["{{custmer}}"]] }]
    }));
    assert_eq!(p[0].path, "/sheets/0/rows/0/0");
    assert!(
        p[0].hint.as_deref().is_some_and(|h| h.contains("customer")),
        "{p:?}"
    );
    let limits = Limits {
        template_bytes: 200,
        ..Limits::default()
    };
    let doc = r#"{ "heseb": 1, "data": {}, "sheets": [{ "name": "{{a}}" }] }"#;
    let data = format!(r#"{{ "a": "{}" }}"#, "x".repeat(200));
    let e = with_data(doc, &data, &limits).expect_err("too long");
    assert!(wrong(e)[0].message.contains("200 bytes together"));
}

/// A workbook as a person might have made it, with placeholders.
fn form() -> Vec<u8> {
    render(&json!({
        "heseb": 1,
        "sheets": [
            { "name": "Offer", "rows": [
                ["Offer for {{customer.name}}", "{{customer.name}}"],
                [{ "rich": [{ "text": "Total: ", "bold": true }, "{{total | ", { "text": "currency:EUR}} net", "italic": true }] }, "{{total}}"],
                [{ "value": "{{day}}", "format": "yyyy-mm-dd" }, { "value": "{{day}}" }, "{{paid}}"],
                [{ "formula": "=B2*2" }, { "formula": "=\"{{total}}\"*2&\" for {{customer.name}}\"" }, "{{none | default:''}}", "\\{{kept}}", "plain"],
                [{ "formula": "=LEN(B1)" }]
            ],
            "print": { "header": { "left": "{{customer.name}}", "center": "{{customer.no}}" }, "footer": { "center": "Page {page}" } },
            "text_boxes": [{ "at": "H2", "text": "Dear {{customer.name}}" }],
            "charts": [{ "type": "column", "at": "H12", "title": "Sales of {{customer.name}}", "series": [{ "values": "B2:B2" }] }] }
        ]
    }))
}

fn words() -> serde_json::Value {
    json!({
        "heseb": 1, "fill": true,
        "data": { "customer": { "name": "R&D <\"1\">\n2", "no": 14 }, "net": 100.5, "day": "2026-12-19", "paid": true },
        "let": { "total": "net * 2" }
    })
}

#[test]
fn a_workbook_is_filled() {
    let file = form();
    let done = edit(&file, &words());
    let out = cells(&done.xlsx, 0);
    let name = "R&D <\"1\">\n2";
    assert_eq!(out["A1"], format!("Offer for {name}"));
    assert_eq!(out["B1"], name);
    assert_eq!(out["A2"], "Total: €201.00 net");
    assert_eq!(out["B2"], "201");
    assert_eq!(out["A3"], "46375");
    assert_eq!(out["B3"], "2026-12-19");
    assert_eq!(out["C3"], "1");
    // What reads the cells is calculated again.
    assert!(out["A4"].ends_with("-> 402"), "{}", out["A4"]);
    assert!(out["A5"].ends_with("-> 11"), "{}", out["A5"]);
    assert_eq!(out["C4"], "");
    assert_eq!(out["D4"], "{{kept}}");
    assert_eq!(out["E4"], "plain");
    let all = parts(&done.xlsx);
    let sheet = &all["xl/worksheets/sheet1.xml"];
    // Each piece keeps its look; a placeholder has that it begins with.
    let strings = &all["xl/sharedStrings.xml"];
    let a2 = &strings[strings.rfind("<si>").expect("a text")..];
    assert!(a2.contains("<b/>") && a2.contains("<i/>"), "{a2}");
    assert!(
        a2.contains(">€201.00</t>") && a2.contains("> net</t>"),
        "{a2}"
    );
    assert!(sheet.contains("&amp;LR&amp;&amp;D &lt;"), "{sheet}");
    let drawing = &all["xl/drawings/drawing1.xml"];
    assert!(!drawing.contains("{{"), "{drawing}");
    assert!(drawing.contains("Dear R&amp;D &lt;"), "{drawing}");
    assert!(drawing.contains("<a:br/>"), "{drawing}");
    let chart = &all["xl/charts/chart1.xml"];
    assert!(chart.contains("Sales of R&amp;D"), "{chart}");
    // In a formula a number is a number, and a text stays inside its quotes.
    assert_eq!(
        out["B4"],
        "=201*2&\" for R&D <\"\"1\"\">\n2\" -> 402 for R&amp;D &lt;\"1\"&gt;\n2"
    );
    heseb::edit::inspect(&done.xlsx, &Limits::default()).expect("a sound file");
}

#[test]
fn all_the_other_texts_are_filled() {
    let file = render(&json!({
        "heseb": 1,
        "info": { "title": "Offer {{no}}", "company": "{{name}}", "custom": { "Client": "{{name}}" } },
        "sheets": [{ "name": "Offer", "rows": [
            [{ "value": "a", "note": "For {{name}}" }, { "value": "b", "comment": { "author": "Ann", "comment": "Ask {{name}}" } }],
            [{ "value": "site", "link": { "to": "https://example.org/{{no}}?q=1", "tip": "To {{name}}" } }],
            [{ "formula": "=\"{{no}}\"+1" }, { "formula": "=A3*2" }],
            [1, { "formula": "=A4&\"{{name}}\"" }], [2, { "formula": "=A5&\"{{name}}\"" }]
        ],
        "validations": [{ "range": "C1", "allow": "whole", "min": 1, "max": 9, "prompt": { "title": "{{no}}", "text": "Ask {{name}}" } }] }]
    }));
    let data = json!({ "heseb": 1, "fill": true, "data": { "no": 7, "name": "A&B \"C\"" } });
    let done = edit(&file, &data);
    let all = parts(&done.xlsx);
    for (part, text) in &all {
        assert!(!text.contains("{{"), "{part}: {text}");
    }
    assert!(all["docProps/core.xml"].contains("Offer 7"));
    assert!(all["docProps/app.xml"].contains("A&amp;B"));
    assert!(all["docProps/custom.xml"].contains("A&amp;B"));
    let out = cells(&done.xlsx, 0);
    assert_eq!(out["A3"], "=7+1 -> 8");
    assert_eq!(out["B3"], "=A3*2 -> 16");
    assert!(out["B5"].ends_with("-> 2A&amp;B \"C\""), "{}", out["B5"]);
    let rels = &all["xl/worksheets/_rels/sheet1.xml.rels"];
    assert!(rels.contains("https://example.org/7?q=1"), "{rels}");
    heseb::edit::inspect(&done.xlsx, &Limits::default()).expect("a sound file");
}

#[test]
fn data_cannot_lead_a_link_astray() {
    let file = |to: &str| {
        let f = render(
            &json!({ "heseb": 1, "sheets": [{ "name": "A", "rows": [[{ "value": "x", "link": "https://example.org/x" }]] }] }),
        );
        changed(&f, &|name, t| {
            if name.ends_with("sheet1.xml.rels") {
                t.replace("https://example.org/x", to)
            } else {
                t
            }
        })
    };
    let fill = |to: &str, v: &str| {
        heseb::edit::edit(
            &file(to),
            &json!({ "heseb": 1, "fill": true, "data": { "v": v } }).to_string(),
            &Limits::default(),
        )
    };
    let rels = |to: &str, v: &str| {
        parts(&fill(to, v).unwrap_or_else(|e| panic!("{e}")).xlsx)
            ["xl/worksheets/_rels/sheet1.xml.rels"]
            .clone()
    };
    // A part of an address stays a part of it.
    let r = rels(
        "https://example.org/%7B%7Bv%7D%7D",
        "../a b/ü?x#\"@evil.example",
    );
    assert!(
        r.contains("https://example.org/..%2Fa%20b%2F%C3%BC%3Fx%23%22%40evil.example"),
        "{r}"
    );
    let r = rels("mailto:{{v}}", "a@example.org?bcc=b@example.org");
    assert!(
        r.contains("mailto:a%40example.org%3Fbcc%3Db%40example.org"),
        "{r}"
    );
    assert!(rels("{{v}}", "https://example.org/a?b=1&c=2").contains("a?b=1&amp;c=2"));
    for bad in [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "\\\\host\\x",
        "",
        "https://a b",
    ] {
        let p = wrong(fill("{{v}}", bad).expect_err(bad));
        assert_eq!(p[0].path, "/fill/A/links", "{p:?}");
    }
}

#[test]
fn formulas_of_repeated_rows_are_filled_for_each_copy() {
    let file = render(&json!({ "heseb": 1, "sheets": [{ "name": "A", "rows": [
        [{ "formula": "=\"{{n}}. {{it.t}}\"" }, { "formula": "=\"{{it.p}}\"*2" }, { "formula": "=B1+1" }],
        [null, { "formula": "=SUM(B1:B1)" }]
    ] }] }));
    let change = |items: serde_json::Value| {
        json!({ "heseb": 1, "data": { "items": items },
            "rows": { "A": [{ "at": 1, "in": "items", "as": "it", "index": "n" }] } })
    };
    let done = edit(
        &file,
        &change(json!([{ "t": "x", "p": 1 }, { "t": "y\"&A9&\"", "p": -5 }])),
    );
    let out = cells(&done.xlsx, 0);
    assert!(out["A1"].ends_with("-> 1. x"), "{out:?}");
    assert!(out["A2"].ends_with("-> 2. y\"&amp;A9&amp;\""), "{out:?}");
    assert_eq!(out["B2"], "=-5*2 -> -10");
    assert_eq!(out["C2"], "=B2+1 -> -9");
    assert!(out["B3"].ends_with("-> -8"), "{out:?}");
    let done = edit(&file, &change(json!([])));
    let out = cells(&done.xlsx, 0);
    assert!(!out.contains_key("A1"), "{out:?}");
    let p = edit_refused(&file, &change(json!([{ "t": "x".repeat(300), "p": 1 }])));
    assert!(
        p[0].path == "/rows/A/0/A1/0" && p[0].message.contains("255"),
        "{p:?}"
    );
}

#[test]
fn cells_given_content_are_not_filled() {
    let mut w = words();
    w["cells"] = json!({ "Offer": { "A1": "Own {{customer.no}}", "B1": null } });
    let out = cells(&edit(&form(), &w).xlsx, 0);
    assert_eq!(out["A1"], "Own 14");
    assert!(!out.contains_key("B1") || out["B1"].is_empty());
    // Without being asked nothing in the workbook is filled.
    w["fill"] = json!(false);
    let out = cells(&edit(&form(), &w).xlsx, 0);
    assert_eq!(out["A1"], "Own 14");
    assert_eq!(out["B2"], "{{total}}");
}

#[test]
fn what_cannot_be_filled_is_said() {
    let mut w = words();
    w["data"]["customer"] = json!({ "nam": "x", "no": 1 });
    let p = edit_refused(&form(), &w);
    let paths: Vec<&str> = p.iter().map(|p| p.path.as_str()).collect();
    for want in [
        "/fill/Offer/A1",
        "/fill/Offer/header",
        "/fill/Offer/drawings",
        "/fill/Offer/charts",
    ] {
        assert!(paths.contains(&want), "{paths:?}");
    }
    w["data"]["customer"] = json!({ "name": "x".repeat(300), "no": 1 });
    let p = edit_refused(&form(), &w);
    assert!(p[0].message.contains("255"), "{p:?}");
    w["data"]["customer"] = json!({ "name": ["a", "b"], "no": 1 });
    let p = edit_refused(&form(), &w);
    assert!(
        p.iter()
            .any(|p| p.path == "/fill/Offer/B1" && p.message.contains("a list")),
        "{p:?}"
    );
    w["data"]["customer"] = json!({ "name": "x".repeat(40_000), "no": 1 });
    let p = edit_refused(&form(), &w);
    assert!(
        p.iter()
            .any(|p| p.path == "/fill/Offer/B1" && p.message.contains("32767")),
        "{p:?}"
    );
    // A formula comes from the instructions alone.
    let p = edit_refused(
        &form(),
        &json!({ "heseb": 1, "data": { "f": "=1" }, "cells": { "Offer": { "A1": { "formula": "{{f}}" } } } }),
    );
    assert!(p[0].message.contains("quotation marks"), "{p:?}");
    // A text box or a name without any placeholder.
    let plain = render(&json!({ "heseb": 1, "sheets": [{ "name": "A", "rows": [["x"]] }] }));
    let done = edit(&plain, &json!({ "heseb": 1, "fill": true }));
    assert!(
        done.warnings.iter().any(|w| w.message.contains("no text")),
        "{:?}",
        done.warnings
    );
    assert_eq!(done.changed, 0);
}

#[test]
fn filling_is_bounded() {
    // One long value in very many cells.
    let rows: Vec<_> = (0..20_000).map(|_| json!(["{{a}}"])).collect();
    let file = render(&json!({ "heseb": 1, "sheets": [{ "name": "A", "rows": rows }] }));
    let start = std::time::Instant::now();
    let p = edit_refused(
        &file,
        &json!({ "heseb": 1, "fill": true, "data": { "a": "x".repeat(30_000) } }),
    );
    assert!(p.len() <= 100, "{}", p.len());
    assert!(start.elapsed().as_secs() < 60);
}

/// An offer with one row for an item, a total below and things that name
/// the row.
fn offer() -> Vec<u8> {
    render(&json!({
        "heseb": 1,
        "names": { "Nets": "Offer!$D$3:$D$3", "Rate": "Offer!$B$7" },
        "sheets": [
            { "name": "Offer", "rows": [
                ["Offer for {{customer}}"],
                ["No.", "Item", "Qty", "Net", "Share", "So far"],
                ["{{n}}.", { "rich": [{ "text": "{{it.text}}", "bold": true }, { "text": " ({{it.unit | default:'piece'}})", "italic": true }] },
                 { "value": "{{it.qty}}", "format": "0.0", "fill": "#ffeecc" },
                 { "formula": "=IFERROR(C3*10,0)" }, { "formula": "=D3/SUM(D$3:D$3)" }, { "formula": "=SUM(D$3:D3)" }, "fixed", 7],
                ["Total", null, null, { "formula": "=SUM(D3)" }, { "formula": "=SUM(D3:D3)" }, { "formula": "=SUM(Nets)" }],
                [], ["Thanks {{customer}}"], ["Rate", 0.5]
            ],
            "row_heights": { "3": 33 },
            "conditional": [{ "range": "C3:C3", "when": ">", "value": 2, "bold": true }],
            "validations": [{ "range": "C3", "allow": "decimal", "min": 0, "max": 100 }],
            "charts": [{ "type": "column", "at": "J2", "title": "Net", "series": [{ "categories": "Offer!$B$3:$B$3", "values": "Offer!$D$3:$D$3" }] }] },
            { "name": "Sum", "rows": [[{ "formula": "=Offer!D4" }, { "formula": "=SUM(Offer!D3:D3)" }]] }
        ]
    }))
}

fn items(n: usize) -> serde_json::Value {
    (1..=n)
        .map(|i| json!({ "text": format!("Item {i}"), "qty": i }))
        .collect()
}

#[test]
fn rows_are_repeated() {
    let done = edit(
        &offer(),
        &json!({
            "heseb": 1, "fill": true, "data": { "customer": "Ada", "items": items(3) },
            "rows": { "Offer": [{ "at": 3, "in": "items", "as": "it", "index": "n" }] },
            "cells": { "Offer": { "B7": 0.7 } }
        }),
    );
    let out = cells(&done.xlsx, 0);
    assert_eq!(out["A1"], "Offer for Ada");
    for (row, n) in [(3, 1), (4, 2), (5, 3)] {
        assert_eq!(out[&format!("A{row}")], format!("{n}."));
        assert_eq!(out[&format!("B{row}")], format!("Item {n} (piece)"));
        assert_eq!(out[&format!("C{row}")], format!("{n}"));
        assert_eq!(out[&format!("G{row}")], "fixed");
        assert_eq!(out[&format!("H{row}")], "7");
        let d = &out[&format!("D{row}")];
        assert_eq!(d, &format!("=IFERROR(C{row}*10,0) -> {n}0"));
        let share = &out[&format!("E{row}")];
        assert!(
            share.starts_with(&format!("=D{row}/SUM(D$3:D$5) -> 0.")),
            "{share}"
        );
    }
    assert_eq!(out["F5"], "=SUM(D$3:D5) -> 60");
    assert_eq!(out["A6"], "Total");
    assert_eq!(out["D6"], "=SUM(D3:D5) -> 60");
    assert_eq!(out["E6"], "=SUM(D3:D5) -> 60");
    assert_eq!(out["F6"], "=SUM(Nets) -> 60");
    assert_eq!(out["A8"], "Thanks Ada");
    // Places are those of the file as it was.
    assert_eq!(out["B9"], "0.7");
    let sum = cells(&done.xlsx, 1);
    assert_eq!(sum["A1"], "=Offer!D6 -> 60");
    assert_eq!(sum["B1"], "=SUM(Offer!D3:D5) -> 60");
    let all = parts(&done.xlsx);
    let sheet = &all["xl/worksheets/sheet1.xml"];
    assert_eq!(sheet.matches("ht=\"33\"").count(), 3, "{sheet}");
    assert!(
        sheet.contains("<conditionalFormatting sqref=\"C3:C5\""),
        "{sheet}"
    );
    assert!(sheet.contains("sqref=\"C3:C5\""), "{sheet}");
    let style = |at: &str| {
        let s = &sheet[sheet.find(&format!("r=\"{at}\"")).expect("a cell")..];
        s[..s.find('>').expect("a tag")]
            .split("s=\"")
            .nth(1)
            .map(str::to_owned)
    };
    assert_eq!(style("C3"), style("C5"));
    assert!(all["xl/charts/chart1.xml"].contains("$D$3:$D$5"));
    assert!(all["xl/workbook.xml"].contains("$D$3:$D$5"));
    assert_eq!(done.rows_added, 2);
    assert_eq!(done.left_to_excel, 0, "{:?}", done.warnings);
}

#[test]
fn rows_for_one_entry_and_for_none() {
    let change = |n: usize| {
        json!({
            "heseb": 1, "data": { "items": items(n) },
            "rows": { "Offer": [{ "at": "3", "in": "items", "as": "it", "index": "n" }] }
        })
    };
    let out = cells(&edit(&offer(), &change(1)).xlsx, 0);
    assert_eq!(out["B3"], "Item 1 (piece)");
    assert_eq!(out["D4"], "=SUM(D3) -> 10");
    // Only these rows are filled.
    assert_eq!(out["A1"], "Offer for {{customer}}");
    let done = edit(&offer(), &change(0));
    let out = cells(&done.xlsx, 0);
    assert!(
        out.iter()
            .filter(|(k, _)| k.ends_with('3'))
            .all(|(_, v)| v.is_empty()),
        "{out:?}"
    );
    assert_eq!(out["D4"], "=SUM(D3) -> 0");
    assert!(
        done.warnings
            .iter()
            .any(|w| w.message.contains("no entries"))
    );
}

#[test]
fn blocks_of_several_rows_are_repeated() {
    let file = render(&json!({
        "heseb": 1,
        "sheets": [{ "name": "S", "rows": [
            ["{{g.name}}", null, { "formula": "=SUM(B2:B3)" }],
            ["first", "{{g.a}}", { "formula": "=B2*$B$5" }], ["second", "{{g.b}}", { "formula": "=B3*B5" }],
            ["all", { "formula": "=SUM(B1:B3)" }, { "formula": "=SUM(B2:B2)" }], ["factor", 2],
            ["-"], ["{{item}}"], ["end"]
        ],
        "merge": ["A1:B1"],
        "conditional": [{ "range": "B2", "when": ">", "value": 2, "bold": true }] }]
    }));
    let done = edit(
        &file,
        &json!({
            "heseb": 1,
            "data": { "groups": [{ "name": "G1", "a": 1, "b": 2 }, { "name": "G2", "a": 3, "b": 4 }, { "name": "G3", "a": 5, "b": 6 }], "tags": ["x", "y"] },
            "rows": { "S": [{ "at": "7", "in": "tags" }, { "at": "1:3", "in": "groups", "as": "g" }] }
        }),
    );
    let out = cells(&done.xlsx, 0);
    assert_eq!((&*out["A1"], &*out["A4"], &*out["A7"]), ("G1", "G2", "G3"));
    assert_eq!(out["C4"], "=SUM(B5:B6) -> 7");
    assert_eq!(out["C8"], "=B8*$B$11 -> 10");
    assert_eq!(out["B10"], "=SUM(B1:B9) -> 21");
    assert_eq!(
        (&*out["A13"], &*out["A14"], &*out["A15"]),
        ("x", "y", "end")
    );
    let sheet = &parts(&done.xlsx)["xl/worksheets/sheet1.xml"];
    assert!(sheet.contains("<mergeCells count=\"3\">"), "{sheet}");
    assert!(sheet.contains("<mergeCell ref=\"A7:B7\"/>"), "{sheet}");
    assert!(sheet.contains("sqref=\"B2 B5 B8\""), "{sheet}");
    let said = |what: &str| done.warnings.iter().any(|w| w.message.contains(what));
    // A row of the block alone, and a cell outside without `$`.
    assert!(said("some of several rows"), "{:?}", done.warnings);
    assert!(said("names B11, outside"), "{:?}", done.warnings);
}

#[test]
fn rows_that_cannot_be_repeated() {
    let file = render(&json!({
        "heseb": 1,
        "sheets": [{ "name": "S", "rows": [["{{item.x}}"], ["a"]], "merge": ["A2:A3"],
            "tables": [{ "at": "D5", "name": "T", "columns": [{ "name": "X" }], "rows": [[1], [2]] }] }]
    }));
    for (at, list, want) in [
        ("2", "l", "cut through the merged cells"),
        ("6", "l", "part of the table"),
        ("0", "l", "does not name rows"),
        ("x", "l", "does not name rows"),
        ("1:2000", "l", "does not name rows"),
        ("1", "o", "expected a list"),
        ("1", "none", "none"),
        ("1", "many", "below row"),
        ("1", "l", "x"),
    ] {
        let many: Vec<u8> = if list == "many" {
            vec![0; 1_048_577]
        } else {
            Vec::new()
        };
        let p = edit_refused(
            &file,
            &json!({ "heseb": 1, "data": { "l": [{ "y": 1 }, 2], "o": {}, "many": many }, "rows": { "S": [{ "at": at, "in": list }] } }),
        );
        assert!(p[0].message.contains(want), "{at} {list}: {p:?}");
        assert!(p[0].path.starts_with("/rows/S/0"), "{p:?}");
    }
    let p = edit_refused(
        &file,
        &json!({ "heseb": 1, "data": { "l": [{ "x": 1 }] }, "rows": { "S": [{ "at": 1, "in": "l" }, { "at": "1", "in": "l" }], "X": [] },
                 "cells": { "S": { "A1": 5 } } }),
    );
    let said = |what: &str| p.iter().any(|p| p.message.contains(what));
    assert!(said("as well") && said("no sheet"), "{p:?}");
    let p = edit_refused(
        &file,
        &json!({ "heseb": 1, "data": { "l": [{ "x": 1 }, { "x": 2 }] }, "rows": { "S": [{ "at": 1, "in": "l" }] }, "cells": { "S": { "A1": 5 } } }),
    );
    assert!(p[0].message.contains("rows that are repeated"), "{p:?}");
}

#[test]
fn rows_and_tables_grow_together() {
    let file = render(&json!({
        "heseb": 1,
        "sheets": [{ "name": "S", "rows": [["{{item}}", 1], [{ "formula": "=SUM(B1:B1)" }, { "formula": "=SUM(T[X])" }]],
            "tables": [{ "at": "A4", "name": "T", "columns": [{ "name": "X" }], "rows": [[1], [2]] }], "cells": { "A8": "below" } }]
    }));
    let done = edit(
        &file,
        &json!({ "heseb": 1, "data": { "l": ["a", "b", "c"] }, "rows": { "S": [{ "at": 1, "in": "l" }] },
                 "tables": { "T": { "add": [[3], [4], [5]] } } }),
    );
    let out = cells(&done.xlsx, 0);
    assert_eq!(out["A3"], "c");
    assert_eq!(out["A4"], "=SUM(B1:B3) -> 3");
    assert!(out["B4"].ends_with("-> 15"), "{}", out["B4"]);
    assert_eq!(out["A11"], "5");
    assert_eq!(out["A13"], "below");
}

#[test]
fn many_rows_are_repeated_in_time() {
    let start = std::time::Instant::now();
    let done = edit(
        &offer(),
        &json!({
            "heseb": 1, "data": { "items": items(4_000) },
            "rows": { "Offer": [{ "at": 3, "in": "items", "as": "it", "index": "n" }] }
        }),
    );
    let out = cells(&done.xlsx, 0);
    assert_eq!(out["B4002"], "Item 4000 (piece)");
    assert_eq!(out["D4003"], "=SUM(D3:D4002) -> 80020000");
    assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
}

/// A workbook with some of its parts changed by hand.
fn changed(file: &[u8], change: &dyn Fn(&str, String) -> String) -> Vec<u8> {
    let parts: Vec<(String, Vec<u8>)> = fixture::unzip(file)
        .into_iter()
        .map(|(name, data)| {
            let text = String::from_utf8(data).expect("text");
            let text = change(&name, text);
            (name, text.into_bytes())
        })
        .collect();
    fixture::zip_of(&parts)
}

fn warned(done: &heseb::edit::Edited, what: &str) -> bool {
    done.warnings.iter().any(|w| w.message.contains(what))
}

/// A list in row 5 with the header above it and totals of two kinds below.
fn bill() -> Vec<u8> {
    let file = render(&json!({
        "heseb": 1,
        "names": { "Block": "S!$A$5:$D$5", "First": "S!$D$5" },
        "sheets": [
            { "name": "S", "cells": {
                "A4": "Item", "B4": "Qty", "C4": "Price", "D4": "Sum", "E4": "Text",
                "A5": "{{it.text}}", "B5": "{{it.qty}}", "C5": 10, "D5": { "formula": "=B5*C5" }, "E5": { "formula": "=\"for {{it.text}}\"" },
                "D6": 5, "E7": { "formula": "=SUM(D5:D5)" }, "F7": { "formula": "=SUM(D6:D6)" },
                "D8": { "formula": "=SUM(D5:D5)" }, "D9": { "formula": "=SUM(D6:D6)" }, "D10": { "formula": "=D8+D9" },
                "D11": { "formula": "=SUM(B5:C5)" }, "D12": { "formula": "=D5" }
            } },
            { "name": "T", "cells": {
                "A1": { "formula": "=SUM(S!D5:D5)" }, "A2": { "formula": "=SUM(S!D6:D6)" },
                "A3": { "formula": "=VLOOKUP(\"Item 2\",S!A5:D5,4,FALSE)" }
            } }
        ]
    }));
    changed(&file, &|name, text| {
        match name {
        "xl/workbook.xml" => text.replace(
            "</definedNames>",
            "<definedName name=\"_xlnm.Print_Area\" localSheetId=\"0\">S!$A$1:$D$5</definedName><definedName name=\"_xlnm._FilterDatabase\" localSheetId=\"0\" hidden=\"1\">S!$A$4:$D$5</definedName><definedName name=\"_xlnm.Print_Titles\" localSheetId=\"0\">S!$4:$5</definedName></definedNames>",
        ),
        "xl/worksheets/sheet1.xml" => text.replace(
            "</sheetData>",
            "</sheetData><autoFilter ref=\"A4:D5\"/>",
        ),
        _ => text,
    }
    })
}

#[test]
fn what_names_the_rows_takes_in_all_copies() {
    let done = edit(
        &bill(),
        &json!({
            "heseb": 1, "data": { "items": items(3) },
            "rows": { "S": [{ "at": 5, "in": "items", "as": "it" }] }
        }),
    );
    let s = cells(&done.xlsx, 0);
    for (at, want) in [
        ("D7", "=B7*C7 -> 30"),
        ("E9", "=SUM(D5:D7) -> 60"),
        ("F9", "=SUM(D8:D8) -> 5"),
        ("D10", "=SUM(D5:D7) -> 60"),
        ("D11", "=SUM(D8:D8) -> 5"),
        ("D12", "=D10+D11 -> 65"),
        ("D13", "=SUM(B5:C7) -> 36"),
        ("D14", "=D5 -> 10"),
    ] {
        assert_eq!(s[at], want, "{at}");
    }
    let t = cells(&done.xlsx, 1);
    assert_eq!(t["A1"], "=SUM(S!D5:D7) -> 60");
    assert_eq!(t["A2"], "=SUM(S!D8:D8) -> 5");
    assert_eq!(t["A3"], "=VLOOKUP(\"Item 2\",S!A5:D7,4,FALSE) -> 20");
    let all = parts(&done.xlsx);
    let book = &all["xl/workbook.xml"];
    for want in [
        ">S!$A$1:$D$7</definedName>",
        ">S!$A$4:$D$7</definedName>",
        ">S!$A$5:$D$7</definedName>",
        ">S!$4:$5</definedName>",
    ] {
        assert!(book.contains(want), "{want}: {book}");
    }
    assert!(all["xl/worksheets/sheet1.xml"].contains("<autoFilter ref=\"A4:D7\"/>"));
    // The name of one cell and the formula that reads one.
    assert!(
        warned(
            &done,
            "2 reference(s) name cells of one row that is repeated, such as that in S!D14"
        ),
        "{:?}",
        done.warnings
    );
    assert!(!warned(&done, "two braces"));
    assert!(!warned(&done, "whole rows") && !warned(&done, "without"));
}

#[test]
fn ranges_that_end_inside_a_block() {
    let file = render(&json!({
        "heseb": 1,
        "sheets": [{ "name": "S", "cells": {
            "D4": 1, "D5": "{{it.qty}}", "D6": 7,
            "D7": { "formula": "=SUM(D4:D5)" }, "D8": { "formula": "=SUM(D5:D6)" }
        }, "conditional": [{ "range": "D4:D5", "when": ">", "value": 2, "bold": true }] }]
    }));
    let change = |n: usize| {
        json!({
            "heseb": 1, "data": { "items": items(n) },
            "rows": { "S": [{ "at": "5:6", "in": "items", "as": "it" }] }
        })
    };
    let done = edit(&file, &change(3));
    let s = cells(&done.xlsx, 0);
    assert_eq!(s["D12"], "=SUM(D5:D10) -> 27");
    assert!(warned(
        &done,
        "some of several rows that are repeated together, such as that in S!D11"
    ));
    let sheet = &parts(&done.xlsx)["xl/worksheets/sheet1.xml"];
    assert!(sheet.contains("sqref=\"D4:D5 D7 D9\""), "{sheet}");
    // Too often for a rule with a range for each copy.
    let done = edit(&file, &change(1003));
    assert!(warned(
        &done,
        "1 rule(s) hold for some of the repeated rows"
    ));
}

#[test]
fn odd_parts_are_written_in_the_right_place() {
    let file = render(&json!({
        "heseb": 1,
        "sheets": [{ "name": "S", "cells": {
            "A1": { "rich": [{ "text": "{{it.text}}", "bold": true }, " x"] }, "A2": "end"
        }, "merge": ["B1:C1"] }]
    }));
    let file = changed(&file, &|name, text| match name {
        "xl/sharedStrings.xml" => text.replace(
            "</sst>",
            "<extLst><ext uri=\"u\"/></extLst></sst><!-- </bad> -->",
        ),
        "xl/worksheets/sheet1.xml" => {
            format!("{text}<!-- </mergeCells> -->")
        }
        _ => text,
    });
    let done = edit(
        &file,
        &json!({
            "heseb": 1, "data": { "items": items(2) },
            "rows": { "S": [{ "at": 1, "in": "items", "as": "it" }] }
        }),
    );
    assert_eq!(cells(&done.xlsx, 0)["A2"], "Item 2 x");
    let all = parts(&done.xlsx);
    let texts = &all["xl/sharedStrings.xml"];
    assert!(texts.contains("</si><extLst>"), "{texts}");
    // Comments go where a part is changed.
    assert!(texts.ends_with("</sst>"), "{texts}");
    let sheet = &all["xl/worksheets/sheet1.xml"];
    assert!(
        sheet.contains("<mergeCells count=\"2\"><mergeCell ref=\"B1:C1\"/><mergeCell ref=\"B2:C2\"/></mergeCells>"),
        "{sheet}"
    );
}

#[test]
fn data_never_becomes_a_code_of_a_header() {
    let file = render(
        &json!({ "heseb": 1, "sheets": [{ "name": "S", "rows": [["{{x}}"]], "print": { "header": { "center": "X" } } }] }),
    );
    for (code, x, want) in [
        ("&amp;CPage &amp;P{{x}}", "+5", "&amp;CPage &amp;P +5"),
        ("&amp;L&amp;{{x}}", "P", "&amp;L&amp;&amp;P"),
        ("&amp;L{{x}}", "_x0041_&P", "&amp;L_x005F_x0041_&amp;&amp;P"),
        ("&amp;L&amp;8{{x}}", "7", "&amp;L&amp;8 7"),
        ("&amp;L{{x}}_F", "_x0026", "&amp;L_x005F_x0026_F"),
        ("&amp;L_x00{{x}}", "26_P", "&amp;L_x005F_x0026_P"),
    ] {
        let file = changed(&file, &|name, text| {
            if name != "xl/worksheets/sheet1.xml" {
                return text;
            }
            let (from, to) = (
                text.find("<oddHeader").expect("a header"),
                text.find("</oddHeader>").expect("its end"),
            );
            let from = from + text[from..].find('>').expect("a tag") + 1;
            format!("{}{code}{}", &text[..from], &text[to..])
        });
        let done = edit(
            &file,
            &json!({ "heseb": 1, "fill": true, "data": { "x": x } }),
        );
        let sheet = &parts(&done.xlsx)["xl/worksheets/sheet1.xml"];
        assert!(
            sheet.contains(&format!("<oddHeader>{want}</oddHeader>")),
            "{want}: {sheet}"
        );
    }
}

#[test]
fn what_fills_is_not_filled_itself() {
    let got = edit_refused(
        &offer(),
        &json!({ "heseb": 1, "fill": "{{on}}", "data": { "on": true } }),
    );
    assert_eq!(got[0].path, "/fill");
}

#[test]
fn the_label_of_a_totals_row_is_filled_twice() {
    let file = render(&json!({ "heseb": 1, "sheets": [{ "name": "S", "tables": [{
        "name": "T", "at": "A1", "totals": true,
        "columns": [{ "name": "a", "total_label": "{{h}} total" }, { "name": "b", "total": "sum" }],
        "rows": [["x", 1]]
    }] }] }));
    let done = edit(
        &file,
        &json!({ "heseb": 1, "fill": true, "data": { "h": "Head & tail" } }),
    );
    assert_eq!(cells(&done.xlsx, 0)["A3"], "Head & tail total");
    let table = &parts(&done.xlsx)["xl/tables/table1.xml"];
    assert!(
        table.contains("totalsRowLabel=\"Head &amp; tail total\""),
        "{table}"
    );
}

#[test]
fn tables_are_handed_over_beside_the_data() {
    let table = |text: &str| {
        heseb::csv::table(text.as_bytes(), heseb::csv::CsvOptions::default()).expect("a table")
    };
    let items = "Item text;Unit price\n=1+1;1,5\nChair;\n";
    let doc = json!({ "heseb": 1, "data": { "items": [{ "Item text": "old" }], "who": "Ada" },
        "sheets": [{ "name": "S",
            "tables": [{ "name": "T", "at": "A1", "from": "items", "columns": ["Item text", "Unit price"] }],
            "cells": { "F1": "{{items.0.Unit_price}}", "F2": "{{who}}", "F3": "{{items.0.Item_text}}" } }] });
    let read = |doc: &serde_json::Value, limits: &Limits| {
        let handed = heseb::Handed {
            json: None,
            tables: vec![("items".into(), table(items))],
        };
        heseb::parse_with(&doc.to_string(), handed, limits)
            .and_then(|b| heseb::plan_workbook(&b, limits))
            .and_then(|p| heseb::render_plan(&p))
    };
    let all = Limits::default();
    let out = cells(&read(&doc, &all).unwrap_or_else(|e| panic!("{e}")).xlsx, 0);
    for (at, want) in [
        ("A1", "Item text"),
        ("B1", "Unit price"),
        ("A2", "=1+1"),
        ("B2", "1.5"),
        ("A3", "Chair"),
        ("F1", "1.5"),
        ("F2", "Ada"),
        ("F3", "=1+1"),
    ] {
        assert_eq!(out[at], want, "{at}");
    }
    // Both limits count the table as well.
    let small = Limits {
        template_bytes: doc.to_string().len() + 60,
        ..Limits::default()
    };
    assert!(
        wrong(read(&doc, &small).expect_err("too long"))[0]
            .message
            .contains("bytes together")
    );
    let small = Limits {
        cells: 2,
        ..Limits::default()
    };
    assert!(
        wrong(read(&doc, &small).expect_err("too many"))[0]
            .message
            .contains("more than")
    );

    let handed = heseb::Handed {
        json: Some(&mut br#"{ "items": [], "who": "Eve" }"#.as_slice()),
        tables: vec![("items".into(), table("text;qty\nDesk;2\nLamp;3\n"))],
    };
    let change = json!({ "heseb": 1, "rows": { "S": [{ "at": 5, "in": "items", "as": "it" }] } });
    let done = heseb::edit::edit_with(&bill(), &change.to_string(), handed, &all)
        .unwrap_or_else(|e| panic!("{e}"));
    let out = cells(&done.xlsx, 0);
    assert_eq!((&*out["A6"], &*out["D6"]), ("Lamp", "=B6*C6 -> 30"));
}

#[test]
fn what_begins_inside_of_the_rows_says_so() {
    let file = render(&json!({ "heseb": 1, "sheets": [{ "name": "S", "cells": {
        "B5": "{{it.qty}}", "B6": 1, "B7": 5, "B8": { "formula": "=SUM(B6:B7)" }
    } }] }));
    let file = changed(&file, &|name, text| {
        match name {
        "xl/workbook.xml" => {
            let names = "<definedNames><definedName name=\"Two\">S!$A$5:$A$6,S!$C$5:$C$6</definedName><definedName name=\"_xlnm.Print_Area\" localSheetId=\"0\">S!$A$1:$C$6,S!$E$1:$F$9</definedName></definedNames>";
            text.replace("</sheets>", &format!("</sheets>{names}"))
        }
        "xl/worksheets/sheet1.xml" => text.replace(
            "</sheetData>",
            "</sheetData><conditionalFormatting sqref=\"B6:B9\"><cfRule type=\"cellIs\" priority=\"1\" operator=\"equal\"><formula>1</formula></cfRule></conditionalFormatting>",
        ),
        _ => text,
    }
    });
    let done = edit(
        &file,
        &json!({ "heseb": 1, "data": { "items": items(3) },
            "rows": { "S": [{ "at": "5:6", "in": "items", "as": "it" }] } }),
    );
    assert!(
        warned(&done, "begin inside of several rows"),
        "{:?}",
        done.warnings
    );
    assert!(!warned(&done, "cannot be read"), "{:?}", done.warnings);
    let all = parts(&done.xlsx);
    let sheet = &all["xl/worksheets/sheet1.xml"];
    assert!(sheet.contains("sqref=\"B6 B8 B10 B11:B13\""), "{sheet}");
    let book = &all["xl/workbook.xml"];
    for want in [">S!$A$5:$A$10,S!$C$5:$C$10<", ">S!$A$1:$C$10,S!$E$1:$F$13<"] {
        assert!(book.contains(want), "{want}: {book}");
    }
}

#[test]
fn a_total_label_says_what_its_cell_says() {
    let file = render(
        &json!({ "heseb": 1, "sheets": [{ "name": "S", "tables": [{ "name": "T", "at": "A1",
        "columns": [{ "name": "A", "total_label": "{{h}}" }, { "name": "B", "total": "sum" }],
        "rows": [["x", 1]] }] }] }),
    );
    let label = |cells: serde_json::Value| {
        let done = edit(
            &file,
            &json!({ "heseb": 1, "fill": true, "data": { "h": "Sum" }, "cells": { "S": cells } }),
        );
        assert!(!warned(&done, "no text"), "{:?}", done.warnings);
        let table = parts(&done.xlsx)["xl/tables/table1.xml"].clone();
        let at = table.find("totalsRowLabel=\"").expect("a label") + 16;
        (
            cells_of(&done.xlsx),
            table[at..].split('"').next().unwrap_or_default().to_owned(),
        )
    };
    assert_eq!(label(json!({})), ("Sum".into(), "Sum".into()));
    assert_eq!(
        label(json!({ "A3": "mine" })),
        ("mine".into(), "mine".into())
    );
}

#[test]
fn a_total_label_follows_a_given_cell() {
    let file = render(
        &json!({ "heseb": 1, "sheets": [{ "name": "S", "tables": [{ "name": "T", "at": "A1",
        "columns": [{ "name": "A", "total_label": "Total" }, { "name": "B", "total": "sum" }],
        "rows": [["x", 1]] }] }] }),
    );
    for (cell, want) in [(json!("All & sundry"), "All &amp; sundry"), (json!(7), "")] {
        let done = edit(
            &file,
            &json!({ "heseb": 1, "cells": { "S": { "A3": cell } } }),
        );
        let table = parts(&done.xlsx)["xl/tables/table1.xml"].clone();
        assert!(
            table.contains(&format!("totalsRowLabel=\"{want}\"")),
            "{table}"
        );
    }
    let done = edit(&file, &json!({ "heseb": 1, "cells": { "S": { "B2": 5 } } }));
    let table = parts(&done.xlsx)["xl/tables/table1.xml"].clone();
    assert!(table.contains("totalsRowLabel=\"Total\""), "{table}");
}

/// A rule that begins inside of one block and ends with a second, and print
/// areas whose parts divide the rows that are repeated.
#[test]
fn rules_and_print_areas_that_cut_blocks() {
    let file = render(&json!({ "heseb": 1, "sheets": [{ "name": "S", "cells": {
        "A5": "{{it.qty}}", "A6": 1, "A8": "{{it.qty}}", "A9": 1, "A12": "end"
    } }] }));
    let file = changed(&file, &|name, text| {
        match name {
        "xl/workbook.xml" => text.replace("</sheets>", "</sheets><definedNames><definedName name=\"_xlnm.Print_Area\" localSheetId=\"0\">S!$A$1:$C$5,S!$A$6:$C$12</definedName></definedNames>"),
        "xl/worksheets/sheet1.xml" => text.replace(
            "</sheetData>",
            "</sheetData><conditionalFormatting sqref=\"B6:B9 C6\"><cfRule type=\"cellIs\" priority=\"1\" operator=\"equal\"><formula>1</formula></cfRule></conditionalFormatting>",
        ),
        _ => text,
    }
    });
    let done = edit(
        &file,
        &json!({ "heseb": 1, "data": { "three": items(3), "two": items(2) },
            "rows": { "S": [{ "at": "5:6", "in": "three", "as": "it" },
                            { "at": "8:9", "in": "two", "as": "it" }] } }),
    );
    let all = parts(&done.xlsx);
    let sheet = &all["xl/worksheets/sheet1.xml"];
    assert!(
        sheet.contains("sqref=\"B6 B8 B10 B11:B15 C6 C8 C10\""),
        "{sheet}"
    );
    let book = &all["xl/workbook.xml"];
    assert!(book.contains(">S!$A$1:$C$5,S!$A$6:$C$18<"), "{book}");
    assert!(warned(&done, "divide rows"), "{:?}", done.warnings);
}

fn cells_of(xlsx: &[u8]) -> String {
    cells(xlsx, 0)["A3"].clone()
}

#[test]
fn names_of_columns_only_matter_to_placeholders() {
    let read = |cell: &str| {
        let csv = heseb::csv::table(b"Net %;Net\n1;2\n", heseb::csv::CsvOptions::default());
        let doc = json!({ "heseb": 1, "sheets": [{ "name": "S", "cells": { "D1": cell },
            "tables": [{ "name": "T", "at": "A1", "from": "t", "columns": ["Net %", "Net"] }] }] });
        let handed = heseb::Handed {
            json: None,
            tables: vec![("t".into(), csv.expect("a table"))],
        };
        heseb::parse_with(&doc.to_string(), handed, &Limits::default())
    };
    read("x").expect("no placeholder asks for a name");
    let e = wrong(read("{{t.0.Net}}").expect_err("the names are alike"));
    assert_eq!(e[0].path, "/data/t");
}

/// A print area that ends with the repeated rows takes in their copies, also
/// where it begins among them.
#[test]
fn the_last_part_of_a_print_area_takes_the_copies() {
    let file = render(&json!({ "heseb": 1, "sheets": [{ "name": "S", "cells": {
        "A5": "{{it.qty}}", "A6": 1, "A12": "end"
    } }] }));
    for (area, want) in [
        ("S!$A$6:$C$6", "S!$A$6:$C$10"),
        ("S!$A$1:$C$5,S!$A$6:$C$6", "S!$A$1:$C$5,S!$A$6:$C$10"),
    ] {
        let file = changed(&file, &|name, text| {
            match name {
            "xl/workbook.xml" => text.replace("</sheets>", &format!("</sheets><definedNames><definedName name=\"_xlnm.Print_Area\" localSheetId=\"0\">{area}</definedName></definedNames>")),
            _ => text,
        }
        });
        let done = edit(
            &file,
            &json!({ "heseb": 1, "data": { "items": items(3) },
                "rows": { "S": [{ "at": "5:6", "in": "items", "as": "it" }] } }),
        );
        let book = &parts(&done.xlsx)["xl/workbook.xml"];
        assert!(book.contains(&format!(">{want}<")), "{want}: {book}");
        assert!(warned(&done, "divide rows"), "{:?}", done.warnings);
    }
}

/// Excel keeps the label of a totals row that was switched off.
#[test]
fn a_label_without_its_row_stays() {
    let file = render(
        &json!({ "heseb": 1, "sheets": [{ "name": "S", "tables": [{ "name": "T", "at": "A1",
        "columns": ["A", "B"], "rows": [["x", 1], ["y", 2]] }] }] }),
    );
    let file = changed(&file, &|name, text| match name {
        "xl/tables/table1.xml" => text.replacen(
            "<tableColumn id=\"1\"",
            "<tableColumn id=\"1\" totalsRowLabel=\"Total\"",
            1,
        ),
        _ => text,
    });
    for fill in [false, true] {
        let done = edit(
            &file,
            &json!({ "heseb": 1, "fill": fill, "data": { "h": 1 }, "cells": { "S": { "A3": "data", "D1": "{{h}}" } } }),
        );
        let table = &parts(&done.xlsx)["xl/tables/table1.xml"];
        assert!(table.contains("totalsRowLabel=\"Total\""), "{table}");
    }
}

#[test]
fn columns_of_the_same_name_are_an_error() {
    let table = |from: serde_json::Value| {
        json!({ "heseb": 1, "data": from, "sheets": [{ "name": "S",
            "tables": [{ "name": "T", "at": "A1", "from": "t", "columns": ["Qty", "Amount"] }] }] })
    };
    let csv = heseb::csv::table(
        b"Qty;Amount;Amount\n1;100;250\n",
        heseb::csv::CsvOptions::default(),
    );
    let handed = heseb::Handed {
        json: None,
        tables: vec![("t".into(), csv.expect("a table"))],
    };
    let doc = table(json!({}));
    let e = wrong(
        heseb::parse_with(&doc.to_string(), handed, &Limits::default()).expect_err("from CSV"),
    );
    assert_eq!(e[0].path, "/data/t");
    let doc =
        table(json!({ "t": { "columns": ["Qty", "Amount", "Amount"], "rows": [[1, 100, 250]] } }));
    let e = wrong(heseb::render(&doc.to_string(), &Limits::default()).expect_err("from JSON"));
    assert_eq!(e[0].path, "/data/t/columns/2");
}

/// Data fills in texts and numbers; cells with links and whole sheets are
/// written in the description.
#[test]
fn data_brings_no_parts_of_the_document() {
    let data = json!({ "x": { "value": "Click", "link": "https://a.example/" },
        "s": { "name": "More", "hidden": true }, "l": [{ "value": 1 }], "n": [1, "a"] });
    let doc = |sheets: serde_json::Value| json!({ "heseb": 1, "data": data, "sheets": sheets });
    for sheets in [
        json!([{ "name": "S", "cells": { "A1": "{{x}}" } }]),
        json!([{ "name": "S", "rows": [["{{x}}"]] }]),
        json!([{ "name": "S", "rows": ["{{l}}"] }]),
        json!([{ "name": "S", "rows": "{{l}}" }]),
        json!([{ "name": "S" }, "{{s}}"]),
        json!([{ "name": "S", "rows": [{ "type": "each", "in": "l", "as": "it", "content": [["{{it}}"]] }] }]),
    ] {
        let doc = doc(sheets).to_string();
        wrong(heseb::render(&doc, &Limits::default()).expect_err(&doc));
    }
    let file = render(&doc(
        json!([{ "name": "S", "rows": ["{{n}}", ["{{x.value}}"]] }]),
    ));
    assert_eq!(cells(&file, 0)["B1"], "a");
    assert_eq!(cells(&file, 0)["A2"], "Click");
    // The same for changes.
    let changes = json!({ "heseb": 1, "data": data, "cells": { "S": { "A1": "{{x}}" } } });
    wrong(
        heseb::edit::edit(&file, &changes.to_string(), &Limits::default()).expect_err("an object"),
    );
}

/// A template with placeholders where only formulas and buttons hold them.
fn rules_and_names() -> Vec<u8> {
    let file = render(&json!({
        "heseb": 1,
        "names": { "Greeting": "=\"Dear {{name}}\"", "Rate": "=\"{{rate}}\"/100", "Twice": "=Rate*2", "Other": "=5" },
        "sheets": [{ "name": "S", "rows": [
            [{ "formula": "=Greeting" }, { "formula": "=Twice*10" }, { "formula": "=Other" }, { "value": "x", "note": "n" }],
            [1, 2, 3], [{ "formula": "=B1+1" }]
        ],
        "conditional": [
            { "range": "A1:A9", "when": "begins-with", "value": "{{name}}", "bold": true },
            { "range": "B1:B9", "when": "contains", "value": "{{rate}}", "bold": true },
            { "range": "C1:C9", "when": ">", "value": "=\"{{rate}}\"*1", "bold": true },
            { "range": "D1:D9", "formula": "=$D1=\"{{name}}\"", "bold": true }
        ],
        "validations": [{ "range": "E1", "allow": "list", "values": ["none", "{{name}}"] }],
        "charts": [{ "type": "column", "at": "H2", "series": [{ "name": "Of {{name}}", "values": "A2:C2" }] }]
        }]
    }));
    changed(&file, &|name, text| {
        if !name.contains("vmlDrawing") {
            return text;
        }
        let button = "<v:shapetype id=\"_x0000_t201\" coordsize=\"21600,21600\" o:spt=\"201\" path=\"m,l,21600r21600,l21600,xe\"><v:stroke joinstyle=\"miter\"/><v:path shadowok=\"f\" o:extrusionok=\"f\" strokeok=\"f\" fillok=\"f\" o:connecttype=\"rect\"/><o:lock v:ext=\"edit\" shapetype=\"t\"/></v:shapetype><v:shape id=\"_x0000_s1030\" type=\"#_x0000_t201\" style=\"position:absolute;margin-left:50pt;margin-top:80pt;width:140pt;height:40pt;z-index:9;mso-wrap-style:tight\" o:button=\"t\" fillcolor=\"buttonFace [67]\" strokecolor=\"windowText [64]\" o:insetmode=\"auto\"><v:fill color2=\"buttonFace [67]\" o:detectmouseclick=\"t\"/><o:lock v:ext=\"edit\" rotation=\"t\"/><v:textbox style=\"mso-direction-alt:auto\" o:singleclick=\"f\"><div style=\"text-align:center\"><font face=\"Calibri\" size=\"220\" color=\"#000000\">Send to {{na</font><font face=\"Calibri\" size=\"220\" color=\"#FF0000\">me}} now</font></div></v:textbox><x:ClientData ObjectType=\"Button\"><x:Anchor>0, 20, 5, 10, 3, 20, 8, 10</x:Anchor><x:PrintObject>False</x:PrintObject><x:AutoFill>False</x:AutoFill><x:TextHAlign>Center</x:TextHAlign><x:TextVAlign>Center</x:TextVAlign></x:ClientData></v:shape></xml>";
        text.replace("</xml>", button)
    })
}

#[test]
fn names_rules_and_buttons_are_filled() {
    let file = rules_and_names();
    let data = json!({ "heseb": 1, "fill": true, "data": { "name": "A&B \"C\"\nLtd", "rate": 7 } });
    let done = edit(&file, &data);
    assert!(done.warnings.is_empty(), "{:?}", done.warnings);
    let all = parts(&done.xlsx);
    for (part, text) in &all {
        assert!(!text.contains("{{"), "{part}: {text}");
    }
    if let Ok(to) = std::env::var("KEEP_FILLED") {
        std::fs::write(to, &done.xlsx).expect("written");
    }
    let book = &all["xl/workbook.xml"];
    assert!(book.contains(">\"Dear A&amp;B \"\"C\"\"\nLtd\"<"), "{book}");
    assert!(book.contains(">7/100<"), "{book}");
    // What uses the names is calculated again, also through another name.
    let out = cells(&done.xlsx, 0);
    assert!(
        out["A1"].ends_with("Dear A&amp;B \"C\"\nLtd"),
        "{}",
        out["A1"]
    );
    assert!(
        out["B1"].ends_with("-> 1.4000000000000001"),
        "{}",
        out["B1"]
    );
    assert!(
        out["A3"].ends_with("-> 2.4000000000000004"),
        "{}",
        out["A3"]
    );
    assert!(out["C1"].ends_with("-> 5"), "{}", out["C1"]);
    let sheet = &all["xl/worksheets/sheet1.xml"];
    // As many characters are compared as the text has now.
    assert!(
        sheet.contains("LEFT(A1,11)=\"A&amp;B \"\"C\"\"\nLtd\""),
        "{sheet}"
    );
    assert!(sheet.contains("SEARCH(\"7\",B1)"), "{sheet}");
    assert!(sheet.contains("<formula>7*1</formula>"), "{sheet}");
    assert!(
        sheet.contains("<formula1>\"none,A&amp;B \"\"C\"\"\nLtd\"</formula1>"),
        "{sheet}"
    );
    let chart = &all["xl/charts/chart1.xml"];
    assert!(chart.contains(">Of A&amp;B \"C\"\nLtd<"), "{chart}");
    let vml = all
        .iter()
        .find(|p| p.0.contains("vmlDrawing"))
        .expect("vml")
        .1;
    assert!(
        vml.contains("color=\"#000000\">Send to A&amp;B \"C\"<br/>Ltd</font>"),
        "{vml}"
    );
    assert!(vml.contains("color=\"#FF0000\"> now</font>"), "{vml}");
}

#[test]
fn what_is_wrong_in_names_and_rules_is_said() {
    let file = rules_and_names();
    let found = edit_refused(
        &file,
        &json!({ "heseb": 1, "fill": true, "data": { "name": "x" } }),
    );
    assert!(
        found.iter().any(|p| p.path == "/fill/names/Rate"),
        "{found:?}"
    );
    let long = json!({ "heseb": 1, "fill": true, "data": { "name": "x".repeat(300), "rate": 1 } });
    let found = edit_refused(&file, &long);
    assert!(
        found
            .iter()
            .any(|p| p.path == "/fill/names/Greeting" && p.message.contains("255")),
        "{found:?}"
    );
    let data = json!({ "heseb": 1, "fill": true, "data": { "name": "x", "rate": 1 } });
    let odd = changed(&file, &|name, text| {
        if name == "xl/workbook.xml" {
            text.replace(">5<", ">5+{{rate}}<")
        } else {
            text
        }
    });
    let done = edit(&odd, &data);
    assert!(warned(&done, "Other"), "{:?}", done.warnings);
    let empty = json!({ "heseb": 1, "fill": true, "data": { "name": "", "rate": 1 } });
    let only = changed(&file, &|_, text| text.replace("none,{{name}}", "{{name}}"));
    let found = edit_refused(&only, &empty);
    assert!(
        found
            .iter()
            .any(|p| p.path == "/fill/S/rules" && p.message.contains("choices")),
        "{found:?}"
    );
}
