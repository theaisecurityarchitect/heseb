//! The kinds of charts of 2016: waterfalls, treemaps and the like.

use std::collections::BTreeMap;
use std::io::{Read, Write};

use heseb::{Error, Limits, Problem};
use serde_json::{Value, json};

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

fn altered(bytes: &[u8], change: impl Fn(&str, String) -> String) -> Vec<u8> {
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, text) in parts(bytes) {
        out.start_file(name.as_str(), zip::write::SimpleFileOptions::default())
            .expect("an entry");
        out.write_all(change(&name, text).as_bytes())
            .expect("content");
    }
    out.finish().expect("an archive").into_inner()
}

/// A workbook with steps, parts of parts and measured values.
fn book(charts: Value) -> Value {
    json!({ "heseb": 1, "sheets": [{ "name": "It's", "rows": [
        ["Step", "EUR", "", "Land", "Town", "Part", "Size"],
        ["Start", 100, "", "DE", "Berlin", "Mitte", 5],
        ["Sales", 40.5, "", "", "", "Wedding", 4],
        ["Costs", -30, "", "", "Cologne", "Deutz", 3],
        ["End", { "formula": "=SUM(B2:B4)" }, "", "AT", "Vienna", "Prater", 6]
    ], "charts": charts }] })
}

fn render(json: &Value) -> heseb::Rendered {
    heseb::render(&json.to_string(), &Limits::default()).unwrap_or_else(|e| panic!("{e}"))
}

fn chart(one: Value) -> String {
    parts(&render(&book(json!([one]))).xlsx)["xl/charts/chartEx1.xml"].clone()
}

fn refused(one: Value) -> Vec<Problem> {
    match heseb::render(&book(json!([one])).to_string(), &Limits::default()) {
        Err(Error::Invalid(p)) => p,
        Err(e) => panic!("{e}"),
        Ok(_) => panic!("taken"),
    }
}

#[test]
fn every_kind_has_its_parts() {
    let made = render(&book(json!([
        { "type": "column", "data": "A1:B5" },
        { "type": "waterfall", "data": "A1:B5", "title": "A & B", "alt": "x < y" },
        { "type": "funnel", "data": "A1:B5" }
    ])));
    let all = parts(&made.xlsx);
    let types = &all["[Content_Types].xml"];
    for n in 1..=2 {
        for part in ["chartEx", "style", "colors"] {
            let name = format!("xl/charts/{part}{n}.xml");
            assert!(all.contains_key(&name), "{name}");
            assert!(types.contains(&format!("/{name}\"")), "{name}");
        }
        // Without these Excel calls the file damaged.
        let rels = &all[&format!("xl/charts/_rels/chartEx{n}.xml.rels")];
        assert!(
            rels.contains(&format!("style{n}.xml")) && rels.contains(&format!("colors{n}.xml"))
        );
        assert!(all["xl/drawings/_rels/drawing1.xml.rels"].contains(&format!("chartEx{n}.xml")));
    }
    let drawing = &all["xl/drawings/drawing1.xml"];
    assert!(drawing.contains("Requires=\"cx1\"") && drawing.contains("Requires=\"cx2\""));
    assert!(drawing.contains("descr=\"x &lt; y\""));
    assert_eq!(drawing.matches("<mc:Fallback><xdr:sp ").count(), 2);
    assert!(all["xl/charts/chartEx1.xml"].contains("<cx:v>A &amp; B</cx:v>"));
    assert!(all["xl/charts/chartEx1.xml"].contains("<cx:f>'It''s'!$B$2:$B$5</cx:f>"));
}

#[test]
fn totals_are_found_by_name_and_cell() {
    for totals in [
        json!(["end", " Start "]),
        json!(["B2", "=B5"]),
        json!(["Start", "B5", "B2"]),
    ] {
        let xml = chart(
            json!({ "type": "waterfall", "data": "A1:B5", "totals": totals,
            "colors": ["#00aa00", "#aa0000", "accent3"] }),
        );
        assert!(
            xml.contains("<cx:subtotals><cx:idx val=\"0\"/><cx:idx val=\"3\"/></cx:subtotals>")
        );
        let color = |i: usize| {
            let at = format!("<cx:dataPt idx=\"{i}\">");
            xml.split(&at)
                .nth(1)
                .expect("a point")
                .split("</cx:dataPt>")
                .next()
        };
        assert!(color(1).is_some_and(|c| c.contains("00AA00")));
        assert!(color(2).is_some_and(|c| c.contains("AA0000")));
        assert!(color(0).is_some_and(|c| c.contains("accent3")) && color(0) == color(3));
    }
    let p = refused(json!({ "type": "waterfall", "data": "A1:B5", "totals": "Strat" }));
    assert_eq!(p[0].path, "/sheets/0/charts/0/totals/0");
    assert!(p[0].hint.as_deref().is_some_and(|h| h.contains("Start")));
}

#[test]
fn parts_are_colored_by_the_first_level() {
    let xml =
        chart(json!({ "type": "treemap", "data": "D1:G5", "colors": ["#111111", "#222222"] }));
    // DE, Berlin, Mitte, Wedding, Cologne and Deutz come before AT.
    assert!(xml.contains("<cx:dataPt idx=\"0\"><cx:spPr><a:solidFill><a:srgbClr val=\"111111\"/>"));
    assert!(xml.contains("<cx:dataPt idx=\"6\"><cx:spPr><a:solidFill><a:srgbClr val=\"222222\"/>"));
    assert_eq!(xml.matches("<cx:dataPt ").count(), 2);
    assert!(xml.contains("$D$2:$F$5") && xml.contains("type=\"size\""));
}

#[test]
fn words_that_do_not_fit_are_errors() {
    for (one, path) in [
        (
            json!({ "type": "column", "data": "A1:B5", "bins": 4 }),
            "/bins",
        ),
        (
            json!({ "type": "treemap", "data": "D1:G5", "totals": "DE" }),
            "/totals",
        ),
        (
            json!({ "type": "histogram", "data": "B1:B5", "bins": 4, "bin_width": 2 }),
            "",
        ),
        (
            json!({ "type": "histogram", "data": "B1:B5", "bins": 0 }),
            "/bins",
        ),
        (
            json!({ "type": "histogram", "data": "B1:B5", "bin_width": -1 }),
            "/bin_width",
        ),
        (
            json!({ "type": "histogram", "data": "B1:B5", "underflow": 9, "overflow": 3 }),
            "",
        ),
        (json!({ "type": "histogram", "data": "A1:B5" }), ""),
        (json!({ "type": "pareto", "data": "A1:B5", "bins": 3 }), ""),
        (json!({ "type": "funnel", "data": "E1:G5" }), ""),
        (
            json!({ "type": "sunburst", "series": [{ "values": "G2:G5" }] }),
            "",
        ),
        (json!({ "type": "funnel" }), ""),
        (
            json!({ "type": "column", "series": [{ "values": "B2:B5", "type": "funnel" }] }),
            "/series/0/type",
        ),
    ] {
        let said = refused(one.clone());
        let full = format!("/sheets/0/charts/0{path}");
        assert!(said.iter().any(|p| p.path == full), "{one}: {said:?}");
    }
}

#[test]
fn formats_follow_the_language() {
    let mut b = book(
        json!([{ "type": "waterfall", "data": "A1:B5", "labels": { "format": "#,##0.0\" a.b\"" } }]),
    );
    for (lang, says) in [
        ("en", "#,##0.0&quot; a.b&quot;"),
        ("de", "#.##0,0&quot; a.b&quot;"),
    ] {
        b["lang"] = json!(lang);
        let made = render(&b);
        let xml = parts(&made.xlsx)["xl/charts/chartEx1.xml"].clone();
        assert!(xml.contains(&format!("formatCode=\"{says}\"")), "{xml}");
        assert!(
            xml.contains("value=\"1\""),
            "a format alone shows the value"
        );
        assert!(
            made.warnings
                .iter()
                .any(|w| w.path.ends_with("/labels/format"))
        );
    }
    // The format of the cells needs no words.
    b["sheets"][0]["rows"][1][1] = json!({ "value": 100, "format": "#,##0.0\" a.b\"" });
    let made = render(&b);
    assert!(!parts(&made.xlsx)["xl/charts/chartEx1.xml"].contains("numFmt"));
    assert!(made.warnings.is_empty());
}

fn edit(xlsx: &[u8], change: &Value) -> Vec<u8> {
    heseb::edit::edit(xlsx, &change.to_string(), &Limits::default())
        .unwrap_or_else(|e| panic!("{e}"))
        .xlsx
}

#[test]
fn existing_workbooks_get_and_lose_them() {
    let host = render(&book(
        json!([{ "type": "funnel", "data": "A1:B5", "title": "Old" }]),
    ))
    .xlsx;
    let made = edit(
        &host,
        &json!({ "heseb": 1, "cells": { "It's": { "B1": "USD", "B3": -7 } },
        "add": { "It's": { "charts": [{ "type": "waterfall", "title": "New", "data": "A1:B5",
            "totals": ["Start", "End"], "colors": ["#00aa00", "#aa0000"] }] } } }),
    );
    let all = parts(&made);
    let charts: Vec<&String> = (all.iter())
        .filter(|(n, _)| n.starts_with("xl/charts/chartEx"))
        .map(|(_, t)| t)
        .collect();
    assert_eq!(charts.len(), 2);
    let new = charts
        .iter()
        .find(|t| t.contains("waterfall"))
        .expect("the new one");
    // What the cells say after the change counts.
    assert!(new.contains("<cx:dataPt idx=\"1\"><cx:spPr><a:solidFill><a:srgbClr val=\"AA0000\"/>"));
    assert!(
        charts.iter().all(|t| t.contains("<cx:v>USD</cx:v>")),
        "{charts:?}"
    );
    assert_eq!(
        all.keys()
            .filter(|n| n.starts_with("xl/charts/colors"))
            .count(),
        2
    );
    let listed = |xlsx: &[u8]| {
        heseb::edit::inspect(xlsx, &Limits::default()).expect("a workbook")["sheets"][0]["charts"]
            .clone()
    };
    assert_eq!(listed(&made)[0]["title"], "Old");
    assert_eq!(listed(&made)[1]["title"], "New");
    let less = edit(
        &made,
        &json!({ "heseb": 1, "remove": { "It's": { "charts": ["Old"] } } }),
    );
    assert_eq!(listed(&less).as_array().map(Vec::len), Some(1));
}

#[test]
fn old_copies_go_when_the_cells_change() {
    let host = render(&book(json!([{ "type": "funnel", "data": "A1:B5" }]))).xlsx;
    let host = altered(&host, |name, text| match name {
        "xl/charts/chartEx1.xml" => text.replace(
            "</cx:f></cx:numDim>",
            "</cx:f><cx:lvl ptCount=\"4\"><cx:pt idx=\"1\">40.5</cx:pt></cx:lvl></cx:numDim>",
        ),
        _ => text,
    });
    let has = |x: &[u8]| parts(x)["xl/charts/chartEx1.xml"].contains("40.5");
    assert!(has(&host));
    assert!(has(&edit(
        &host,
        &json!({ "heseb": 1, "cells": { "It's": { "G2": 1 } } })
    )));
    assert!(!has(&edit(
        &host,
        &json!({ "heseb": 1, "cells": { "It's": { "B3": 1 } } })
    )));
}

#[test]
fn they_follow_rows_names_and_copies_of_sheets() {
    let host = render(&book(json!([{ "type": "box-plot", "data": "A1:B5" }]))).xlsx;
    let made = edit(
        &host,
        &json!({ "heseb": 1,
        "rows": { "It's": [{ "insert": 2, "before": 3 }] } }),
    );
    let xml = &parts(&made)["xl/charts/chartEx1.xml"];
    assert!(
        xml.contains("$B$2:$B$7") && xml.contains("$A$2:$A$7"),
        "{xml}"
    );
    let made = edit(
        &host,
        &json!({ "heseb": 1, "sheets": [{ "copy": "It's", "as": "Two" }, { "rename": "It's", "as": "One" }] }),
    );
    let all = parts(&made);
    let charts = all
        .iter()
        .filter(|(n, _)| n.starts_with("xl/charts/chartEx"));
    let mut sheets: Vec<bool> = charts
        .map(|(_, t)| t.contains("<cx:f>One!$B$2:$B$5<"))
        .collect();
    sheets.sort_unstable();
    assert_eq!(sheets, [false, true]);
    assert!(all.values().any(|t| t.contains("<cx:f>Two!$B$2:$B$5<")));
}

#[test]
fn damaged_charts_never_crash() {
    let host = render(&book(json!([
        { "type": "waterfall", "data": "A1:B5", "title": "T", "totals": "End" },
        { "type": "sunburst", "data": "D1:G5" }
    ])))
    .xlsx;
    let all = parts(&host);
    let names: Vec<&String> = (all.keys())
        .filter(|n| n.contains("charts/") || n.contains("drawings/"))
        .collect();
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let mut random = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n.max(1) as u64) as usize
    };
    let change = json!({ "heseb": 1, "cells": { "It's": { "A1": "x", "B1": "y", "B3": 2, "F3": "z" } },
        "add": { "It's": { "charts": [{ "type": "funnel", "data": "A1:B5" }] } } });
    let rounds = std::env::var("ROUNDS").ok().and_then(|r| r.parse().ok());
    let mut done = 0;
    for _ in 0..rounds.unwrap_or(300) {
        let name = names[random(names.len())];
        let mut text: Vec<char> = all[name].chars().collect();
        let at = random(text.len());
        let len = random(60).min(text.len() - at);
        match random(3) {
            0 => drop(text.drain(at..at + len)),
            1 => {
                let piece: Vec<char> = text[at..at + len].to_vec();
                let to = random(text.len());
                text.splice(to..to, piece);
            }
            _ => text[at] = ['<', '>', '"', '/', '9', '&'][random(6)],
        }
        let text: String = text.into_iter().collect();
        let bad = altered(&host, |n, t| if n == name { text.clone() } else { t });
        let made = heseb::edit::edit(&bad, &change.to_string(), &Limits::default());
        done += usize::from(made.is_ok());
        let _ = heseb::edit::inspect(&bad, &Limits::default());
    }
    assert!(done > 20, "only {done} were changed");
}
