//! The finished file: every test renders a workbook, opens the file again
//! and looks at what is in it.

use std::collections::BTreeMap;
use std::io::Read;

use heseb::Limits;

/// The parts of an XLSX file by name.
fn parts(bytes: &[u8]) -> BTreeMap<String, String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("a zip archive");
    let mut out = BTreeMap::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).expect("an entry");
        let mut text = String::new();
        f.read_to_string(&mut text).expect("text");
        let name = f.name().expect("a name").into_owned();
        out.insert(name, text);
    }
    out
}

fn render(json: &str) -> BTreeMap<String, String> {
    match heseb::render(json, &Limits::default()) {
        Ok(r) => parts(&r.xlsx),
        Err(e) => panic!("{e}"),
    }
}

/// The `<c>` element of a cell.
fn cell<'a>(sheet: &'a str, at: &str) -> &'a str {
    let open = format!("<c r=\"{at}\"");
    let start = sheet
        .find(&open)
        .unwrap_or_else(|| panic!("no cell {at} in {sheet}"));
    let rest = &sheet[start..];
    let first_close = rest.find('>').expect("a tag end");
    if rest.as_bytes()[first_close - 1] == b'/' {
        return &rest[..=first_close];
    }
    let end = rest.find("</c>").expect("a cell end");
    &rest[..end + 4]
}

fn example(name: &str) -> String {
    let path = format!("{}/../../examples/{name}.json", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(path).expect("an example")
}

#[test]
fn values_keep_their_kinds() {
    let p = render(
        r##"{ "heseb": 1, "sheets": [{ "name": "S", "rows": [
            ["text", 1.5, true, null, { "date": "2026-01-31" }, { "error": "#N/A" }, "=1+1", "0042"],
            [{ "rich": ["plain ", { "text": "bold", "bold": true }] }, { "time": "14:30" }, { "duration": "36:00:00" }]
        ] }] }"##,
    );
    let s = &p["xl/worksheets/sheet1.xml"];
    assert!(cell(s, "A1").contains("t=\"s\""));
    assert!(cell(s, "B1").contains("<v>1.5</v>") && !cell(s, "B1").contains("t="));
    assert!(cell(s, "C1").contains("t=\"b\"") && cell(s, "C1").contains("<v>1</v>"));
    assert!(!s.contains("<c r=\"D1\""));
    assert!(cell(s, "E1").contains("<v>46053</v>"));
    assert!(cell(s, "F1").contains("t=\"e\""));
    // Text that looks like a formula or a number is stored as text.
    assert!(cell(s, "G1").contains("t=\"s\"") && !cell(s, "G1").contains("<f>"));
    assert!(cell(s, "H1").contains("t=\"s\""));
    assert!(cell(s, "B2").contains("<v>0.6041666666666666</v>"));
    assert!(cell(s, "C2").contains("<v>1.5</v>"));
    let strings = &p["xl/sharedStrings.xml"];
    assert!(strings.contains("=1+1") && strings.contains("0042") && strings.contains("<b/>"));
    let styles = &p["xl/styles.xml"];
    assert!(styles.contains("[h]:mm:ss"));
}

#[test]
fn formulas_carry_their_results() {
    let p = render(
        r#"{ "heseb": 1, "sheets": [{ "name": "S", "rows": [
            [1, 2, { "formula": "=A1+B1" }, { "formula": "=A1&\"x\"" }, { "formula": "=A1>B1" }, { "formula": "=1/0" }],
            [{ "formula": "=SEQUENCE(2,2)" }],
            [],
            [{ "formula": "=XLOOKUP(2,A1:B1,A1:B1)" }, { "formula": "=SUM(A1:B1*2)" }]
        ] }] }"#,
    );
    let s = &p["xl/worksheets/sheet1.xml"];
    assert_eq!(cell(s, "C1"), "<c r=\"C1\"><f>A1+B1</f><v>3</v></c>");
    assert!(cell(s, "D1").contains("t=\"str\"") && cell(s, "D1").contains("<v>1x</v>"));
    assert!(cell(s, "E1").contains("t=\"b\"") && cell(s, "E1").contains("<v>0</v>"));
    assert!(cell(s, "F1").contains("t=\"e\"") && cell(s, "F1").contains("#DIV/0!"));
    // A dynamic array: the formula in the first cell, its values around it.
    let a2 = cell(s, "A2");
    assert!(
        a2.contains("t=\"array\"") && a2.contains("ref=\"A2:B3\"") && a2.contains("cm=\"1\""),
        "{a2}"
    );
    assert!(a2.contains("_xlfn.SEQUENCE(2,2)") && a2.contains("<v>1</v>"));
    assert!(cell(s, "B3").contains("<v>4</v>"));
    assert!(cell(s, "A4").contains("_xlfn.XLOOKUP("));
    // A sum over a product of ranges needs array evaluation.
    assert!(cell(s, "B4").contains("t=\"array\"") && cell(s, "B4").contains("<v>6</v>"));
    assert!(p.contains_key("xl/metadata.xml"));
}

#[test]
fn styles_and_layout() {
    let p = render(
        r##"{ "heseb": 1, "styles": { "head": { "bold": true, "fill": "#112233", "color": "white", "border": "thin" } },
            "sheets": [{ "name": "Plan", "freeze": "B2", "zoom": 120, "gridlines": false, "tab_color": "red",
            "columns": { "A": 30, "C": { "hidden": true } },
            "row_heights": { "2": 40 },
            "merge": ["A5:C5"],
            "rows": [
                { "style": "head", "cells": ["A", "B"] },
                [{ "value": "wide", "colspan": 2, "align": "center", "wrap": true }, null, { "value": 0.5, "format": "percent" }],
                [{ "value": "site", "link": "https://example.org/a?b=1&c=2" }, { "value": "note", "note": "Remember" }]
            ] }] }"##,
    );
    let s = &p["xl/worksheets/sheet1.xml"];
    assert!(s.contains("<pane xSplit=\"1\" ySplit=\"1\""));
    assert!(s.contains("zoomScale=\"120\"") && s.contains("showGridLines=\"0\""));
    assert!(s.contains("<tabColor rgb=\"FFFF0000\"/>"));
    assert!(s.contains("<mergeCell ref=\"A2:B2\"/>") && s.contains("<mergeCell ref=\"A5:C5\"/>"));
    assert!(s.contains("<row r=\"2\"") && s.contains("ht=\"39.75\""));
    assert!(s.contains("hidden=\"1\""));
    assert!(s.contains("<hyperlink ref=\"A3\""));
    let rels = &p["xl/worksheets/_rels/sheet1.xml.rels"];
    assert!(
        rels.contains("https://example.org/a?b=1&amp;c=2")
            && rels.contains("TargetMode=\"External\"")
    );
    assert!(p["xl/comments1.xml"].contains("Remember"));
    let styles = &p["xl/styles.xml"];
    assert!(
        styles.contains("FF112233") && styles.contains("wrapText=\"1\"") && styles.contains("<b/>")
    );
}

#[test]
fn tables_and_names() {
    let p = render(
        r#"{ "heseb": 1, "names": { "Rate": "0.19", "First": { "refers": "Data!A2", "sheet": "Data" } },
            "sheets": [{ "name": "Data", "tables": [{ "name": "Orders",
                "columns": [{ "name": "Item", "total_label": "Total" }, { "name": "Net", "total": "sum" },
                            { "name": "Tax", "formula": "=[@Net]*Rate", "total": "sum" }],
                "rows": [["A", 100], { "Item": "B", "Net": 200 }] }] }] }"#,
    );
    let t = &p["xl/tables/table1.xml"];
    assert!(
        t.contains("name=\"Orders\"")
            && t.contains("ref=\"A1:C4\"")
            && t.contains("totalsRowCount=\"1\"")
    );
    assert!(t.contains("totalsRowLabel=\"Total\"") && t.contains("totalsRowFunction=\"sum\""));
    assert!(t.contains(
        "<calculatedColumnFormula>Orders[[#This Row],[Net]]*Rate</calculatedColumnFormula>"
    ));
    let s = &p["xl/worksheets/sheet1.xml"];
    assert!(cell(s, "C3").contains("<v>38</v>"));
    assert!(
        cell(s, "C4").contains("SUBTOTAL(109,Orders[Tax])") && cell(s, "C4").contains("<v>57</v>")
    );
    let wb = &p["xl/workbook.xml"];
    assert!(wb.contains("<definedName name=\"Rate\">0.19</definedName>"));
    assert!(wb.contains("<definedName name=\"First\" localSheetId=\"0\">Data!$A$2</definedName>"));
}

#[test]
fn charts_point_at_their_cells() {
    let p = render(&example("dashboard"));
    let c = &p["xl/charts/chart1.xml"];
    assert!(c.contains("<c:barChart>") && c.contains("<c:lineChart>"));
    assert!(c.contains("<c:f>Data!$B$2:$B$13</c:f>") && c.contains("<c:f>Data!$A$2:$A$13</c:f>"));
    // The values are stored with the chart, for viewers that do not calculate.
    assert!(c.contains("<c:v>720</c:v>") && c.contains("<c:v>Dec</c:v>"));
    assert!(p["xl/charts/chart2.xml"].contains("<c:doughnutChart>"));
    assert!(p["xl/charts/chart2.xml"].contains("<c:holeSize val=\"55\"/>"));
    assert!(p["xl/charts/chart3.xml"].contains("<c:barDir val=\"bar\"/>"));
    assert!(
        p["xl/charts/chart4.xml"].contains("<c:areaChart>")
            && p["xl/charts/chart4.xml"].contains("<c:trendline>")
    );
    let s = &p["xl/worksheets/sheet1.xml"];
    assert!(cell(s, "B5").contains("<v>6285</v>"));
    assert!(cell(s, "K5").contains("<v>Dec</v>") && !cell(s, "K5").contains("t=\"array\""));
}

#[test]
fn examples_render_without_warnings() {
    for name in ["budget", "invoices", "dashboard"] {
        let r = heseb::render(&example(name), &Limits::default())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(r.warnings.is_empty(), "{name}: {:?}", r.warnings);
        assert!(r.calculated, "{name}");
        for (part, text) in parts(&r.xlsx) {
            assert!(
                text.starts_with("<?xml") || text.starts_with("<xml"),
                "{name}: {part}"
            );
        }
    }
    let p = render(&example("invoices"));
    let s = &p["xl/worksheets/sheet1.xml"];
    assert!(cell(s, "B4").contains("<v>33376.25</v>"));
    assert!(cell(s, "E4").contains("<v>17374</v>"));
    assert!(cell(s, "I15").contains("t=\"str\"") && cell(s, "I15").contains("überfällig"));
    // Sums of cents carry the last binary digit, as they do in Excel.
    assert!(cell(s, "F18").contains("<v>39717.74"), "{}", cell(s, "F18"));
}

#[test]
fn the_same_input_gives_the_same_bytes() {
    let json = example("dashboard");
    let a = heseb::render(&json, &Limits::default()).unwrap().xlsx;
    let b = heseb::render(&json, &Limits::default()).unwrap().xlsx;
    assert_eq!(a, b);
    let core = &parts(&a)["docProps/core.xml"];
    assert!(core.contains("2000-01-01T00:00:00Z"), "{core}");
}
