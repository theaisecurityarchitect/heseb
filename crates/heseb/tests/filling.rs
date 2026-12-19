//! Data filled into descriptions, and into workbooks that exist.

use std::collections::BTreeMap;
use std::io::Read;

use heseb::book::{Book, ReadLimits};
use heseb::{Error, Limits, Problem};
use serde_json::json;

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
        let p = refused(&doc(json!([[cell]])));
        assert!(p[0].message.contains("quotation marks"), "{p:?}");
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
                [{ "formula": "=B2*2" }, { "formula": "=\"{{x}}\"" }, "{{none | default:''}}", "\\{{kept}}", "plain"],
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
    assert!(
        done.warnings.iter().any(|w| w.message.contains("Offer!B4")),
        "{:?}",
        done.warnings
    );
    heseb::edit::inspect(&done.xlsx, &Limits::default()).expect("a sound file");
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
