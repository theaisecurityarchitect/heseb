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
        let mut data = Vec::new();
        f.read_to_end(&mut data).expect("content");
        let text = String::from_utf8_lossy(&data).into_owned();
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
    let mut files = heseb::Files::new();
    let logo = format!("{}/../../examples/logo.png", env!("CARGO_MANIFEST_DIR"));
    assert!(files.insert("logo.png", std::fs::read(logo).expect("the logo")));
    for name in [
        "budget",
        "invoices",
        "dashboard",
        "report",
        "project-plan",
        "financial-model",
    ] {
        let r = heseb::render_with_files(&example(name), &files, &Limits::default())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(r.warnings.is_empty(), "{name}: {:?}", r.warnings);
        assert!(r.calculated, "{name}");
        for (part, text) in parts(&r.xlsx) {
            assert!(
                text.starts_with("<?xml")
                    || text.starts_with("<xml")
                    || part.starts_with("xl/media/"),
                "{name}: {part}"
            );
        }
    }
    let p = render(&example("invoices"));
    let s = &p["xl/worksheets/sheet1.xml"];
    assert!(cell(s, "B4").contains("<v>33376.25</v>"));
    assert!(cell(s, "E4").contains("<v>17374</v>"));
    assert!(cell(s, "I15").contains("t=\"str\"") && cell(s, "I15").contains("überfällig"));
    // The plan knows which task is late on its day, the model what the
    // investment is worth.
    let p = render(&example("project-plan"));
    let s = &p["xl/worksheets/sheet1.xml"];
    assert!(cell(s, "G10").contains("<v>late</v>"), "{}", cell(s, "G10"));
    assert!(
        cell(s, "G11").contains("<v>running</v>"),
        "{}",
        cell(s, "G11")
    );
    let p = render(&example("financial-model"));
    let s = &p["xl/worksheets/sheet2.xml"];
    assert!(cell(s, "B16").contains("<v>96470.3"), "{}", cell(s, "B16"));
    assert!(cell(s, "B18").contains("<v>4</v>"), "{}", cell(s, "B18"));
    let p = render(&example("invoices"));
    let s = &p["xl/worksheets/sheet1.xml"];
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

#[test]
fn rules_for_input() {
    let p = render(
        r#"{ "heseb": 1, "sheets": [{ "name": "Form", "rows": [["Status", "Qty", "Day", "Code"]],
            "validations": [
                { "range": "A2:A50", "allow": "list", "values": ["open", "done", 3],
                  "prompt": { "title": "Status", "text": "Pick one" }, "error": "Not a status", "error_style": "warning" },
                { "range": ["B2:B50", "F2:F9"], "allow": "whole", "min": 1, "max": 100 },
                { "range": "C2:C50", "allow": "date", "min": "2026-01-01" },
                { "range": "D2:D50", "allow": "custom", "formula": "=LEN(D2)=4", "blank": false },
                { "range": "E2:E50", "allow": "list", "source": "Lists!A1:A3" },
                { "range": "G2", "allow": "text-length", "less": 10 },
                { "range": "H2", "allow": "decimal", "outside": [0, "=B2"] }
            ] }, { "name": "Lists", "rows": [["a"], ["b"], ["c"]] }] }"#,
    );
    let s = &p["xl/worksheets/sheet1.xml"];
    assert!(s.contains("<dataValidations count=\"7\">"), "{s}");
    assert!(s.contains("type=\"list\"") && s.contains("<formula1>\"open,done,3\"</formula1>"));
    assert!(
        s.contains("errorStyle=\"warning\"")
            && s.contains("promptTitle=\"Status\"")
            && s.contains("error=\"Not a status\"")
    );
    assert!(
        s.contains("sqref=\"B2:B50 F2:F9\"")
            && s.contains("<formula1>1</formula1><formula2>100</formula2>")
    );
    assert!(
        s.contains("type=\"date\" operator=\"greaterThanOrEqual\"")
            && s.contains("<formula1>46023</formula1>")
    );
    assert!(s.contains("type=\"custom\"") && s.contains("<formula1>LEN(D2)=4</formula1>"));
    assert!(s.contains("<formula1>Lists!A1:A3</formula1>"));
    assert!(s.contains("type=\"textLength\" operator=\"lessThan\""));
    assert!(s.contains("operator=\"notBetween\"") && s.contains("<formula2>B2</formula2>"));
}

#[test]
fn looks_that_depend_on_values() {
    let p = render(
        r##"{ "heseb": 1, "sheets": [{ "name": "S", "rows": [[1, 2, 3], [4, 5, 6]],
            "conditional": [
                { "range": "A1:C2", "when": ">", "value": 4, "fill": "#FFC7CE", "color": "#9C0006" },
                { "range": "A1:C2", "when": "between", "min": 2, "max": "=$C$1", "bold": true },
                { "range": "A1:C2", "formula": "=MOD(ROW(),2)=0", "fill": "#EEEEEE" },
                { "range": "A1:C2", "when": "top", "count": 2, "italic": true },
                { "range": "A1:C2", "when": "contains", "value": "x<y", "strike": true },
                { "range": "A1:C2", "when": "=", "value": "done", "color": "green" },
                { "range": "A1:C2", "when": "duplicate", "underline": true },
                { "range": "A1:C2", "when": "this-month", "format": "0.00" },
                { "range": ["A1:A2", "C1:C2"], "scale": ["#F8696B", "#FFEB84", "#63BE7B"] },
                { "range": "B1:B2", "bar": "#638EC6" },
                { "range": "A1:C2", "icons": "3-traffic-lights", "reverse": true }
            ] }] }"##,
    );
    let s = &p["xl/worksheets/sheet1.xml"];
    assert!(
        s.contains("type=\"cellIs\"")
            && s.contains("operator=\"greaterThan\"")
            && s.contains("<formula>4</formula>")
    );
    assert!(s.contains("operator=\"between\"") && s.contains("<formula>$C$1</formula>"));
    assert!(s.contains("type=\"expression\"") && s.contains("<formula>MOD(ROW(),2)=0</formula>"));
    assert!(s.contains("type=\"top10\"") && s.contains("rank=\"2\""));
    assert!(s.contains("type=\"containsText\"") && s.contains("x&lt;y"));
    assert!(s.contains("<formula>\"done\"</formula>"));
    assert!(s.contains("type=\"duplicateValues\"") && s.contains("timePeriod=\"thisMonth\""));
    assert!(
        s.contains("<conditionalFormatting sqref=\"A1:A2 C1:C2\">") && s.contains("<colorScale>")
    );
    assert!(s.contains("<dataBar>") && s.contains("<iconSet reverse=\"1\">"));
    let styles = &p["xl/styles.xml"];
    assert!(
        styles.contains("<dxfs count=\"8\">") && styles.contains("FFFFC7CE"),
        "{styles}"
    );
    // What does not fit is refused.
    for bad in [
        r#"{ "range": "A1", "when": ">", "value": 1 }"#,
        r#"{ "range": "A1", "when": ">", "fill": "red" }"#,
        r#"{ "range": "A1", "scale": ["red"] }"#,
        r#"{ "range": "A1", "icons": "9-things" }"#,
        r#"{ "range": "A1", "when": ">", "value": 1, "size": 20 }"#,
        r#"{ "range": "A1", "formula": "=NOPE(1)", "bold": true }"#,
        r#"{ "range": "nowhere", "bar": true }"#,
    ] {
        let json =
            format!(r#"{{ "heseb": 1, "sheets": [{{ "name": "S", "conditional": [{bad}] }}] }}"#);
        assert!(heseb::render(&json, &Limits::default()).is_err(), "{bad}");
    }
}

#[test]
fn sparklines_printing_and_protection() {
    let p = render(
        r#"{ "heseb": 1, "sheets": [{ "name": "Report", "rows": [["a", 1, 2, 3], ["b", 3, 2, 1], ["c", 2, 2, 5]],
            "cells": { "F1": { "value": "open", "locked": false } },
            "sparklines": [{ "at": "E1:E3", "data": "B1:D3", "type": "column", "high": true, "color": "navy" },
                           { "at": "G1", "data": "B1:D1" }],
            "filter": "A1:D3",
            "print": { "orientation": "landscape", "paper": "a4", "fit": { "width": 1, "height": 0 },
                "margins": { "left": 1.5, "right": 1.5 }, "area": "A1:G3", "repeat_rows": "1:1", "repeat_columns": "A:A",
                "header": { "left": "Report & more", "right": "{date}" }, "footer": { "center": "Page {page} of {pages}" },
                "gridlines": true, "center_horizontally": true, "breaks_after_rows": [2], "breaks_after_columns": ["C"] },
            "protect": { "password": "secret", "allow": ["select-unlocked", "sort"] } }] }"#,
    );
    let s = &p["xl/worksheets/sheet1.xml"];
    assert!(
        s.contains("<x14:sparklineGroup")
            && s.contains("type=\"column\"")
            && s.contains("high=\"1\"")
    );
    assert!(
        s.contains("<xm:f>Report!B1:D1</xm:f><xm:sqref>E1</xm:sqref>")
            && s.contains("<xm:f>Report!B3:D3</xm:f><xm:sqref>E3</xm:sqref>"),
        "{s}"
    );
    assert!(s.contains("<autoFilter ref=\"A1:D3\"/>"));
    assert!(
        s.contains("orientation=\"landscape\"")
            && s.contains("paperSize=\"9\"")
            && s.contains("fitToHeight=\"0\"")
    );
    assert!(
        s.contains("<pageMargins left=\"0.5906\" right=\"0.5906\""),
        "{s}"
    );
    assert!(
        s.contains("&amp;LReport &amp;&amp; more&amp;R&amp;D")
            && s.contains("&amp;CPage &amp;P of &amp;N"),
        "{s}"
    );
    assert!(s.contains("<printOptions horizontalCentered=\"1\" gridLines=\"1\"/>"));
    assert!(
        s.contains("<rowBreaks count=\"1\"")
            && s.contains("<brk id=\"2\"")
            && s.contains("<colBreaks count=\"1\"")
            && s.contains("<brk id=\"3\"")
    );
    assert!(
        s.contains("<sheetProtection password=")
            && s.contains("sort=\"0\"")
            && s.contains("selectLockedCells=\"1\""),
        "{s}"
    );
    let wb = &p["xl/workbook.xml"];
    assert!(wb.contains("_xlnm.Print_Area") && wb.contains("Report!$A$1:$G$3"));
    assert!(wb.contains("_xlnm.Print_Titles") && wb.contains("Report!$A:$A,Report!$1:$1"));
    assert!(wb.contains("_xlnm._FilterDatabase"));
    assert!(p["xl/styles.xml"].contains("<protection locked=\"0\"/>"));
}

#[test]
fn outlines_and_properties() {
    let p = render(
        r#"{ "heseb": 1, "info": { "title": "T", "author": ["A", "B"], "subject": "S", "keywords": ["k1", "k2"],
              "company": "C", "date": "2026-03-04T05:06:07Z", "custom": { "Project": "X", "Budget": 12.5, "Final": true, "Round": 3 } },
            "active": "Two",
            "sheets": [{ "name": "One", "hidden": true }, { "name": "Two", "right_to_left": true, "show_zeros": false,
              "columns": { "B:C": { "level": 1 }, "E": { "level": 1, "collapsed": true, "hidden": true } },
              "rows": [{ "cells": [1], "level": 1 }, { "cells": [2], "level": 2 }, { "cells": [3], "level": 1, "hidden": true }, [4]] }] }"#,
    );
    let core = &p["docProps/core.xml"];
    assert!(
        core.contains("<dc:title>T</dc:title>")
            && core.contains("<dc:creator>A; B</dc:creator>")
            && core.contains("2026-03-04T05:06:07Z"),
        "{core}"
    );
    assert!(core.contains("<cp:keywords>k1, k2</cp:keywords>"));
    assert!(p["docProps/app.xml"].contains("<Company>C</Company>"));
    let custom = &p["docProps/custom.xml"];
    assert!(
        custom.contains("name=\"Project\"")
            && custom.contains("<vt:r8>12.5</vt:r8>")
            && custom.contains("<vt:bool>true</vt:bool>")
            && custom.contains("<vt:i4>3</vt:i4>"),
        "{custom}"
    );
    let wb = &p["xl/workbook.xml"];
    assert!(
        wb.contains("<sheet name=\"One\" sheetId=\"1\" state=\"hidden\"")
            && wb.contains("activeTab=\"1\""),
        "{wb}"
    );
    let s = &p["xl/worksheets/sheet2.xml"];
    assert!(s.contains("rightToLeft=\"1\"") && s.contains("showZeros=\"0\""));
    assert!(
        s.contains("<row r=\"1\" spans=\"1:1\" outlineLevel=\"1\">")
            && s.contains("outlineLevel=\"2\""),
        "{s}"
    );
    assert!(s.contains("<col min=\"2\" max=\"3\"") && s.contains("outlineLevel=\"1\""));
}

/// Renders one chart over a small block of numbers and gives its XML.
fn chart_xml(chart: &str) -> String {
    let json = format!(
        r##"{{ "heseb": 1, "sheets": [{{ "name": "S", "rows": [
            ["Month", "Open", "High", "Low", "Close"],
            ["Jan", 10, 14, 9, 12], ["Feb", 12, 15, 11, 13], ["Mar", 13, 18, 12, 17]
        ], "charts": [{chart}] }}] }}"##
    );
    let r = heseb::render(&json, &Limits::default()).unwrap_or_else(|e| panic!("{chart}: {e}"));
    assert!(r.warnings.is_empty(), "{chart}: {:?}", r.warnings);
    let p = parts(&r.xlsx);
    assert!(p["xl/drawings/drawing1.xml"].contains("<xdr:graphicFrame"));
    p["xl/charts/chart1.xml"].clone()
}

/// Excel takes a line that says nothing for straight, Numbers for smoothed.
#[test]
fn every_line_says_whether_it_is_smoothed() {
    let straight = "<c:smooth val=\"0\"/></c:ser>";
    let smoothed = "<c:smooth val=\"1\"/></c:ser>";
    for (chart, zeros, ones) in [
        (r#"{ "type": "line", "data": "A1:C4" }"#, 2, 0),
        (
            r#"{ "type": "line", "stacked": true, "data": "A1:C4" }"#,
            2,
            0,
        ),
        (
            r#"{ "type": "line", "smooth": true, "data": "A1:C4" }"#,
            0,
            2,
        ),
        (r#"{ "type": "column", "data": "A1:C4" }"#, 0, 0),
        (r#"{ "type": "radar", "data": "A1:C4" }"#, 0, 0),
        (
            r#"{ "type": "column", "series": [{ "values": "B2:B4" },
                { "values": "C2:C4", "type": "line" }] }"#,
            1,
            0,
        ),
        (
            r#"{ "type": "scatter", "series": [{ "values": "C2:C4", "categories": "B2:B4" }] }"#,
            1,
            0,
        ),
        (
            r#"{ "type": "scatter", "smooth": true,
                "series": [{ "values": "C2:C4", "categories": "B2:B4" }] }"#,
            0,
            1,
        ),
        (
            r#"{ "type": "bubble",
                "series": [{ "values": "C2:C4", "categories": "B2:B4", "sizes": "D2:D4" }] }"#,
            0,
            0,
        ),
    ] {
        let c = chart_xml(chart);
        assert_eq!(
            c.matches("<c:smooth ").count(),
            zeros + ones,
            "{chart}: {c}"
        );
        assert_eq!(c.matches(straight).count(), zeros, "{chart}: {c}");
        assert_eq!(c.matches(smoothed).count(), ones, "{chart}: {c}");
    }
}

/// Numbers shows a minus twice that is not marked as Excel marks it.
#[test]
fn a_minus_in_a_format_is_marked() {
    let p = render(&example("financial-model"));
    let styles = &p["xl/styles.xml"];
    assert!(
        styles.contains("formatCode=\"#,##0;[Red]\\-#,##0\""),
        "{styles}"
    );
    assert!(!styles.contains("]-#"), "{styles}");
}

#[test]
fn every_kind_of_chart() {
    for (kind, tag) in [
        ("column", "<c:barDir val=\"col\"/>"),
        ("bar", "<c:barDir val=\"bar\"/>"),
        ("line", "<c:lineChart>"),
        ("area", "<c:areaChart>"),
        ("pie", "<c:pieChart>"),
        ("doughnut", "<c:doughnutChart>"),
        ("radar", "<c:radarChart>"),
    ] {
        let c = chart_xml(&format!(r#"{{ "type": "{kind}", "data": "A1:B4" }}"#));
        assert!(c.contains(tag), "{kind}: {c}");
        assert!(c.contains("<c:f>S!$B$2:$B$4</c:f>"), "{kind}: {c}");
        assert!(c.contains("<c:f>S!$A$2:$A$4</c:f>"), "{kind}: {c}");
        // The numbers are stored with the chart.
        assert!(
            c.contains("<c:v>12</c:v>") && c.contains("<c:v>Feb</c:v>"),
            "{kind}: {c}"
        );
    }
    let c = chart_xml(
        r#"{ "type": "scatter", "series": [{ "name": "Close by open", "values": "E2:E4", "categories": "B2:B4" }] }"#,
    );
    assert!(c.contains("<c:scatterChart>"));
    assert!(c.contains("<c:xVal>") && c.contains("<c:yVal>"));
    assert!(c.contains("<c:f>S!$B$2:$B$4</c:f>") && c.contains("<c:f>S!$E$2:$E$4</c:f>"));

    let c = chart_xml(
        r#"{ "type": "stock", "series": [
            { "name": "High", "values": "C2:C4", "categories": "A2:A4" },
            { "name": "Low", "values": "D2:D4", "categories": "A2:A4" },
            { "name": "Close", "values": "E2:E4", "categories": "A2:A4" }] }"#,
    );
    assert!(c.contains("<c:stockChart>") && c.contains("<c:hiLowLines"));
    assert_eq!(c.matches("<c:ser>").count(), 3);
    // The series are points on the lines from high to low: no lines of
    // their own, and only the close is marked.
    assert_eq!(
        c.matches("<c:spPr><a:ln><a:noFill/></a:ln></c:spPr><c:marker>")
            .count(),
        3,
        "{c}"
    );
    assert_eq!(c.matches("<c:symbol val=\"none\"/>").count(), 2, "{c}");
    assert!(c.contains("<c:symbol val=\"dot\"/>"), "{c}");
    // Names of months are texts, not days.
    assert!(c.contains("<c:catAx>") && !c.contains("<c:dateAx>"), "{c}");
    let c = chart_xml(
        r#"{ "type": "stock", "series": [
            { "name": "Open", "values": "B2:B4", "categories": "A2:A4" },
            { "name": "High", "values": "C2:C4", "categories": "A2:A4" },
            { "name": "Low", "values": "D2:D4", "categories": "A2:A4" },
            { "name": "Close", "values": "E2:E4", "categories": "A2:A4" }] }"#,
    );
    assert!(
        c.contains("<c:upDownBars>") && c.contains("<c:hiLowLines"),
        "{c}"
    );
    assert_eq!(c.matches("<c:symbol val=\"none\"/>").count(), 4, "{c}");

    // Stacking.
    let c = chart_xml(r#"{ "type": "column", "data": "A1:C4", "stacked": true }"#);
    assert!(c.contains("<c:grouping val=\"stacked\"/>") && c.contains("<c:overlap val=\"100\"/>"));
    let c = chart_xml(r#"{ "type": "area", "data": "A1:C4", "stacked": "percent" }"#);
    assert!(c.contains("<c:grouping val=\"percentStacked\"/>"));
}

/// The messages of a chart that is turned down.
fn chart_errors(chart: &str) -> String {
    let json = format!(
        r##"{{ "heseb": 1, "sheets": [{{ "name": "S", "rows": [
            ["x", "y", "size"], [1, 2, 3], [4, 5, 6], [7, 8, 9]
        ], "charts": [{chart}] }}] }}"##
    );
    match heseb::render(&json, &Limits::default()) {
        Ok(_) => panic!("accepted: {chart}"),
        Err(e) => e.to_string(),
    }
}

#[test]
fn bubble_charts() {
    let json = r##"{ "heseb": 1, "sheets": [
        { "name": "It's <data>", "rows": [
            ["Price", "Sold", "Profit", "Sold B", "Profit B"],
            [10, 200, { "formula": "=A2*B2/100" }, 150, 5],
            [12, 180, 30, 170, "none"],
            [15, 120, null, 190, 9]
        ] },
        { "name": "Charts", "rows": [["x"]], "charts": [
            { "type": "bubble", "at": "A20", "data": "'It''s <data>'!A1:E4", "bubble_scale": 50, "negative_bubbles": true },
            { "type": "column", "at": "A40", "data": "'It''s <data>'!A1:B4" },
            { "type": "bubble", "at": "A2", "title": "<c:ser>", "series": [
                { "name": "B", "values": "'It''s <data>'!D2:D4", "categories": "'It''s <data>'!A2:A4",
                  "sizes": "'It''s <data>'!E2:E4", "axis": "secondary", "labels": "size" },
                { "name": "A", "values": "'It''s <data>'!B2:B4", "categories": "'It''s <data>'!A2:A4",
                  "sizes": "'It''s <data>'!C2:C4", "color": "#336699",
                  "labels": { "value": true, "size": true, "position": "above" },
                  "trendline": { "type": "linear" } }
            ] }
        ] }
    ] }"##;
    let r = heseb::render(json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    let p = parts(&r.xlsx);

    assert!(
        p["xl/charts/chart2.xml"]
            .contains("<c:bubbleScale val=\"50\"/><c:showNegBubbles val=\"1\"/><c:axId ")
    );
    // The charts are numbered by their place: first that in A2.
    let c = &p["xl/charts/chart1.xml"];
    assert!(!c.contains("scatter"), "{c}");
    assert_eq!(
        c.matches("<c:bubbleChart><c:varyColors val=\"0\"/>")
            .count(),
        2,
        "{c}"
    );
    assert_eq!(c.matches("</c:bubbleChart>").count(), 2, "{c}");
    assert_eq!(
        c.matches("<c:bubbleScale val=\"100\"/><c:showNegBubbles val=\"0\"/><c:axId ")
            .count(),
        2,
        "{c}"
    );
    let series: Vec<&str> = c.split("<c:ser>").skip(1).collect();
    assert_eq!(series.len(), 2, "{c}");
    // The series of the first axis comes first, with its own sizes.
    let a = series[0];
    assert!(
        a.contains("<c:f>'It''s &lt;data&gt;'!$B$2:$B$4</c:f>"),
        "{a}"
    );
    assert!(
        a.contains(
            "</c:yVal><c:bubbleSize><c:numRef><c:f>'It''s &lt;data&gt;'!$C$2:$C$4</c:f><c:numCache>\
             <c:formatCode>General</c:formatCode><c:ptCount val=\"3\"/>\
             <c:pt idx=\"0\"><c:v>20</c:v></c:pt><c:pt idx=\"1\"><c:v>30</c:v></c:pt></c:numCache>\
             </c:numRef></c:bubbleSize><c:bubble3D val=\"0\"/></c:ser>"
        ),
        "{a}"
    );
    assert!(
        a.contains("</c:spPr><c:invertIfNegative val=\"0\"/><c:dLbls>"),
        "{a}"
    );
    assert!(
        a.contains("<a:srgbClr val=\"336699\"><a:alpha val=\"75000\"/>"),
        "{a}"
    );
    assert!(
        a.contains(
            "<c:dLblPos val=\"t\"/><c:showLegendKey val=\"0\"/><c:showVal val=\"1\"/><c:showCatName val=\"0\"/><c:showSerName val=\"0\"/><c:showPercent val=\"0\"/><c:showBubbleSize val=\"1\"/></c:dLbls><c:trendline>"
        ),
        "{a}"
    );
    let b = series[1];
    assert!(b.contains("!$E$2:$E$4</c:f>"), "{b}");
    assert!(
        b.contains("<c:showVal val=\"0\"/>")
            && b.contains("<c:showBubbleSize val=\"1\"/></c:dLbls>"),
        "{b}"
    );
    // A text counts as zero.
    assert!(
        b.contains("<c:pt idx=\"1\"><c:v>0</c:v></c:pt><c:pt idx=\"2\"><c:v>9</c:v></c:pt>"),
        "{b}"
    );

    // From a block of data: x, then a pair of columns per series.
    let c = &p["xl/charts/chart2.xml"];
    assert_eq!(c.matches("<c:ser>").count(), 2, "{c}");
    assert_eq!(c.matches("!$A$2:$A$4</c:f>").count(), 2, "{c}");
    assert!(
        c.contains("!$D$1</c:f>") && c.contains("<c:bubbleSize>"),
        "{c}"
    );
    assert!(c.contains("<a:schemeClr val=\"accent1\">"), "{c}");
    assert!(p["xl/charts/chart3.xml"].contains("<c:barChart>"));
}

#[test]
fn charts_that_cannot_be_drawn() {
    for (chart, message) in [
        (
            r#"{ "type": "bubble", "series": [{ "values": "B2:B4", "categories": "A2:A4" }] }"#,
            "needs the sizes",
        ),
        (
            r#"{ "type": "bubble", "series": [{ "values": "B2:B4", "sizes": "C2:C4" }] }"#,
            "needs its x values",
        ),
        (
            r#"{ "type": "bubble", "series": [{ "values": "B2:B4", "categories": "A2:A4", "sizes": "C2:C3" }] }"#,
            "3 values but 2 sizes",
        ),
        (
            r#"{ "type": "bubble", "data": "A1:B4" }"#,
            "two columns per series",
        ),
        (
            r#"{ "type": "line", "series": [{ "values": "B2:B4", "sizes": "C2:C4" }] }"#,
            "only the series of a bubble chart have sizes",
        ),
        (
            r#"{ "type": "line", "data": "A1:B4", "labels": "size" }"#,
            "only the labels of bubble charts",
        ),
        (
            r#"{ "type": "line", "data": "A1:B4", "labels": "percent" }"#,
            "only the labels of pie and doughnut charts",
        ),
        (
            r#"{ "type": "line", "data": "A1:B4", "labels": { "value": true, "position": "inside-end" } }"#,
            "no labels at",
        ),
        (
            r#"{ "type": "column", "stacked": true, "data": "A1:B4", "labels": { "value": true, "position": "outside-end" } }"#,
            "no labels at",
        ),
        (
            r#"{ "type": "column", "series": [{ "values": "A2:A4" },
                { "values": "B2:B4", "type": "line" }, { "values": "C2:C4", "type": "area" }] }"#,
            "combines two kinds",
        ),
    ] {
        let e = chart_errors(chart);
        assert!(e.contains(message), "{chart}: {e}");
    }
}

/// Not every program looks up the format of the cells for an axis that takes
/// it from there.
#[test]
fn axes_name_the_format_of_their_cells() {
    let json = r#"{ "heseb": 1, "sheets": [{ "name": "S",
        "rows": [["Day", "Share", "Cost"],
            [{ "date": "2026-03-02", "format": "dd mmm" }, { "value": 0.5, "format": "0%" }, { "value": 3, "format": "0.00" }],
            [{ "date": "2026-03-03", "format": "dd mmm" }, { "value": 0.7, "format": "0%" }, { "value": 4, "format": "0.00" }]],
        "charts": [{ "type": "column", "at": "E1", "series": [
            { "values": "B2:B3", "categories": "A2:A3" },
            { "values": "C2:C3", "categories": "A2:A3", "type": "line", "axis": "secondary" }] }] }] }"#;
    let done = heseb::render(json, &heseb::Limits::default()).expect("written");
    let c = &parts(&done.xlsx)["xl/charts/chart1.xml"];
    let formats: Vec<&str> = c
        .split("<c:numFmt ")
        .skip(1)
        .map(|f| f.split("/>").next().expect("its end"))
        .collect();
    let linked = |f: &str| format!("formatCode=\"{f}\" sourceLinked=\"1\"");
    for f in ["dd mmm", "0%", "0.00"] {
        assert!(formats.contains(&linked(f).as_str()), "{f}: {formats:?}");
    }
}

#[test]
fn labels_show_only_what_was_asked_for() {
    let c = chart_xml(r#"{ "type": "column", "data": "A1:B4", "labels": "series" }"#);
    assert!(c.contains("<c:showSerName val=\"1\"/>"), "{c}");
    assert!(c.contains("<c:showVal val=\"0\"/>"), "{c}");
    // A place given for the whole chart is left out where a series of
    // another kind does not know it.
    let c = chart_xml(
        r#"{ "type": "column", "labels": { "value": true, "position": "inside-end" }, "series": [
            { "values": "B2:B4" }, { "values": "C2:C4", "type": "line" }] }"#,
    );
    assert_eq!(c.matches("<c:dLblPos ").count(), 1, "{c}");
    assert_eq!(c.matches("<c:showVal ").count(), 2, "{c}");
}

#[test]
fn things_in_the_same_cell_are_all_kept() {
    let json = format!(
        r##"{{ "heseb": 1, "sheets": [{{ "name": "S", "rows": [["a", "b"], ["x", 1], ["y", 2]],
            "charts": [
                {{ "type": "column", "at": "D2", "data": "A1:B3" }},
                {{ "type": "pie", "at": "D2", "data": "A1:B3" }}
            ],
            "images": [
                {{ "src": "data:image/png;base64,{PNG}", "at": "D2", "alt": "one" }},
                {{ "src": "data:image/png;base64,{PNG}", "at": "D2", "alt": "two" }}
            ],
            "text_boxes": [{{ "text": "first", "at": "D2" }}, {{ "text": "second", "at": "D2" }}]
        }}] }}"##
    );
    let r = heseb::render(&json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    let p = parts(&r.xlsx);
    assert!(p["xl/charts/chart1.xml"].contains("<c:barChart>"));
    assert!(p["xl/charts/chart2.xml"].contains("<c:pieChart>"));
    let d = &p["xl/drawings/drawing1.xml"];
    for text in ["descr=\"one\"", "descr=\"two\"", "first", "second"] {
        assert!(d.contains(text), "{text}: {d}");
    }
}

#[test]
fn combined_charts_axes_and_labels() {
    let c = chart_xml(
        r##"{ "type": "column", "title": "Open and close",
            "series": [
              { "name": "=S!B1", "values": "B2:B4", "categories": "A2:A4", "color": "#336699",
                "labels": { "value": true, "position": "inside-end" } },
              { "name": "Close", "values": "E2:E4", "categories": "A2:A4", "type": "line",
                "axis": "secondary", "markers": true, "line_width": 2.5,
                "trendline": { "type": "linear" } }
            ],
            "x_axis": { "title": "Month" },
            "y_axis": { "title": "Open", "min": 0, "max": 20, "step": 5, "format": "0.0" },
            "y2_axis": { "title": "Close", "gridlines": false },
            "legend": "bottom", "alt": "Open and close by month" }"##,
    );
    assert!(
        c.contains("<c:barChart>") && c.contains("<c:lineChart>"),
        "{c}"
    );
    assert!(c.contains("<a:t>Open and close</a:t>"));
    assert!(c.contains("<c:f>S!$B$1</c:f>") && c.contains("<c:v>Close</c:v>"));
    assert!(c.contains("<a:srgbClr val=\"336699\"/>"));
    assert!(c.contains("<c:showVal val=\"1\"/>") && c.contains("<c:dLblPos val=\"inEnd\"/>"));
    assert!(c.contains("<c:trendlineType val=\"linear\"/>"));
    assert!(c.contains("<a:ln w=\"31750\""), "{c}");
    assert!(c.contains("<c:min val=\"0\"/>") && c.contains("<c:max val=\"20\"/>"));
    assert!(c.contains("<c:majorUnit val=\"5\"/>"));
    assert!(c.contains("formatCode=\"0.0\""));
    assert!(c.contains("<a:t>Month</a:t>") && c.contains("<a:t>Open</a:t>"));
    assert!(c.contains("<c:legendPos val=\"b\"/>"));
    // Two value axes, the second crossing at the far end.
    assert_eq!(c.matches("<c:valAx>").count(), 2, "{c}");
    assert!(c.contains("<c:crosses val=\"max\"/>"));

    let c = chart_xml(
        r#"{ "type": "pie", "data": "A1:B4", "legend": false,
            "labels": { "percent": true, "category": true } }"#,
    );
    assert!(!c.contains("<c:legend>"));
    assert!(c.contains("<c:showPercent val=\"1\"/>") && c.contains("<c:showCatName val=\"1\"/>"));
    let c = chart_xml(
        r#"{ "type": "bar", "data": "A1:B4", "x_axis": { "reverse": true }, "y_axis": { "log": true } }"#,
    );
    // In a bar chart too, "x_axis" is the axis of the categories and
    // "y_axis" that of the values.
    let cat = &c[c.find("<c:catAx>").expect("catAx")..c.find("</c:catAx>").expect("catAx")];
    let val = &c[c.find("<c:valAx>").expect("valAx")..c.find("</c:valAx>").expect("valAx")];
    assert!(cat.contains("<c:orientation val=\"maxMin\"/>"), "{cat}");
    assert!(
        val.contains("<c:logBase val=\"10\"/>") && val.contains("<c:majorGridlines/>"),
        "{val}"
    );
    assert!(!cat.contains("<c:majorGridlines/>"), "{cat}");
}

/// A PNG of one pixel.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

#[test]
fn pictures_and_text_boxes() {
    let png = heseb::files::base64(PNG).expect("base64");
    let mut files = heseb::Files::new();
    assert!(files.insert("logo.png", png.clone()));
    let json = format!(
        r##"{{ "heseb": 1, "sheets": [{{ "name": "S", "rows": [["x"]],
            "images": [
              {{ "src": "logo.png", "at": "C2", "width": 120, "alt": "The logo", "link": "https://example.com/" }},
              {{ "src": "data:image/png;base64,{PNG}", "at": "C10", "width": 30, "height": 20, "alt": "" }}
            ],
            "text_boxes": [
              {{ "text": "Note <1> & more\nsecond line", "at": "F2", "width": 200, "height": 80,
                 "bold": true, "size": 14, "color": "#aa0000", "fill": "#ffffcc", "line": false,
                 "align": "center middle", "alt": "A note" }}
            ] }}] }}"##
    );
    let r = heseb::render_with_files(&json, &files, &Limits::default())
        .unwrap_or_else(|e| panic!("{e}"));
    let raw = {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&r.xlsx[..])).expect("zip");
        let mut f = zip.by_name("xl/media/image1.png").expect("the picture");
        let mut data = Vec::new();
        f.read_to_end(&mut data).expect("content");
        data
    };
    assert_eq!(raw, png, "the picture is stored byte for byte");
    let p = parts(&r.xlsx);
    // The same picture twice is stored once.
    assert!(!p.contains_key("xl/media/image2.png"));
    let d = &p["xl/drawings/drawing1.xml"];
    assert_eq!(d.matches("<xdr:pic>").count(), 2, "{d}");
    assert!(d.contains("descr=\"The logo\""), "{d}");
    assert!(d.contains("<adec:decorative"), "{d}");
    // 120 by 120 pixels and 30 by 20, in EMU.
    assert!(d.contains("<a:ext cx=\"1143000\" cy=\"1143000\"/>"), "{d}");
    assert!(d.contains("<a:ext cx=\"285750\" cy=\"190500\"/>"), "{d}");
    assert!(d.contains("<xdr:col>2</xdr:col>") && d.contains("<xdr:row>1</xdr:row>"));
    assert!(d.contains("<a:hlinkClick"));
    assert!(p["xl/drawings/_rels/drawing1.xml.rels"].contains("Target=\"https://example.com/\""));
    assert!(d.contains("txBox=\"1\""), "{d}");
    assert!(d.contains("Note &lt;1&gt; &amp; more"), "{d}");
    assert!(d.contains("second line"));
    assert!(d.contains("<a:srgbClr val=\"FFFFCC\"/>") && d.contains("<a:srgbClr val=\"AA0000\"/>"));
    assert!(d.contains("sz=\"1400\"") && d.contains("b=\"1\""));
    assert!(
        d.contains("anchor=\"ctr\"") && d.contains("algn=\"ctr\""),
        "{d}"
    );
    assert!(d.contains("descr=\"A note\""));
    assert!(p["[Content_Types].xml"].contains("Extension=\"png\""));
}

#[test]
fn pictures_that_are_turned_down() {
    let problems = |images: &str| -> String {
        let json =
            format!(r##"{{ "heseb": 1, "sheets": [{{ "name": "S", "images": [{images}] }}] }}"##);
        let mut files = heseb::Files::new();
        files.insert("logo.png", heseb::files::base64(PNG).expect("base64"));
        files.insert(
            "notes.txt",
            b"just some text, not a picture at all".to_vec(),
        );
        match heseb::render_with_files(&json, &files, &Limits::default()) {
            Ok(_) => panic!("expected problems for {images}"),
            Err(e) => e.to_string(),
        }
    };
    let p = problems(r#"{ "src": "logo.pgn" }"#);
    assert!(
        p.contains("/sheets/0/images/0/src") && p.contains("logo.png"),
        "{p}"
    );
    // No file of the machine is ever opened, and no address fetched.
    for src in [
        "/etc/passwd",
        "../../secret.png",
        "https://example.com/a.png",
        "file:///etc/hosts",
    ] {
        let p = problems(&format!(r#"{{ "src": "{src}" }}"#));
        assert!(p.contains("there is no file named"), "{p}");
    }
    let p = problems(r#"{ "src": "notes.txt" }"#);
    assert!(p.contains("not a PNG, JPEG, GIF or BMP"), "{p}");
    let p = problems(r#"{ "src": "data:image/png;base64,@@@" }"#);
    assert!(p.contains("not base64"), "{p}");
    let p = problems(r#"{ "src": "data:image/png,abc" }"#);
    assert!(p.contains("base64"), "{p}");
    let p = problems(
        r#"{ "src": "data:image/svg+xml;base64,PHN2Zy8+PHN2Zy8+PHN2Zy8+PHN2Zy8+PHN2Zy8+PHN2Zy8+" }"#,
    );
    assert!(p.contains("not a PNG, JPEG, GIF or BMP"), "{p}");
    let p = problems(r#"{ "src": "logo.png", "width": 0 }"#);
    assert!(p.contains("from 1 to 10000 pixels"), "{p}");
    let p = problems(r#"{ "src": "logo.png", "at": "ZZZZ1" }"#);
    assert!(p.contains("is not a cell"), "{p}");
    let p = problems(r#"{ "src": "logo.png", "link": "javascript:alert(1)" }"#);
    assert!(p.contains("/images/0/link"), "{p}");
}

#[test]
fn a_chart_workbook_for_other_documents() {
    use heseb::embedded::{Label, Series, chart_book};
    let cats: Vec<Label> = ["Jan", "Feb", "<Mar>"]
        .iter()
        .map(|t| Label::Text((*t).to_owned()))
        .collect();
    let series = [
        Series {
            name: "Sales & more".into(),
            values: vec![Some(10.0), None, Some(12.5)],
        },
        Series {
            name: "007".into(),
            values: vec![Some(-1.0), Some(0.0), Some(1e12)],
        },
    ];
    let book = chart_book(&cats, &series).expect("a workbook");
    let p = parts(&book.xlsx);
    assert!(p["xl/workbook.xml"].contains("<sheet name=\"Sheet1\""));
    let s = &p["xl/worksheets/sheet1.xml"];
    assert!(s.contains("<dimension ref=\"A1:C4\"/>"), "{s}");
    assert!(!s.contains("<c r=\"A1\""));
    // Names and categories are texts, also the one that looks like a number.
    for at in ["B1", "C1", "A2", "A4"] {
        assert!(cell(s, at).contains("t=\"s\""), "{at}");
    }
    assert!(cell(s, "B2").contains("<v>10</v>"));
    assert!(!s.contains("<c r=\"B3\""), "a gap stays empty");
    assert!(cell(s, "B4").contains("<v>12.5</v>"));
    assert!(cell(s, "C4").contains("<v>1000000000000</v>"));
    let strings = &p["xl/sharedStrings.xml"];
    assert!(strings.contains("Sales &amp; more") && strings.contains("&lt;Mar&gt;"));
    assert!(strings.contains("<t>007</t>"));
}

/// A sheet of five rows under a header, with a filter, and the rows the
/// filter hides.
fn filtered(columns: &str) -> (String, Vec<u32>) {
    let json = format!(
        r##"{{ "heseb": 1, "sheets": [{{ "name": "S", "rows": [
            ["Region", "Item", "Amount", "Day", "Note"],
            ["East", "Apple", 100, {{ "date": "2026-03-01" }}, "50% off*"],
            ["West", "Pear", {{ "value": 250.5, "format": "#,##0.00" }}, {{ "date": "2026-03-10" }}, "none"],
            ["north", "Plum", {{ "formula": "=C2*3" }}, {{ "date": "2026-04-02" }}, "50% offer"],
            [" EAST ", null, 20, {{ "date": "2026-04-20" }}, null],
            [null, "Fig", "n/a", null, "x"]
        ], "filter": {{ "range": "A1:E6", "columns": {columns} }} }}] }}"##
    );
    let r = heseb::render(&json, &Limits::default()).unwrap_or_else(|e| panic!("{columns}: {e}"));
    assert!(r.warnings.is_empty(), "{columns}: {:?}", r.warnings);
    let p = parts(&r.xlsx);
    let s = p["xl/worksheets/sheet1.xml"].clone();
    let hidden = (1..=6)
        .filter(|n| {
            let open = format!("<row r=\"{n}\"");
            let at = s.find(&open).unwrap_or_else(|| panic!("row {n}"));
            let tag = &s[at..at + s[at..].find('>').expect("a tag end")];
            tag.contains("hidden=\"1\"")
        })
        .collect();
    assert!(p["xl/workbook.xml"].contains("_xlnm._FilterDatabase"));
    let from = s.find("<autoFilter").expect("a filter");
    let to = s.find("</autoFilter>").expect("a filter with rules") + 13;
    (s[from..to].to_owned(), hidden)
}

#[test]
fn filters_with_conditions() {
    // A list: case and spaces around do not count; null is the empty cell.
    let (f, hidden) = filtered(r#"{ "Region": { "only": ["east", null] } }"#);
    assert_eq!(hidden, [3, 4]);
    assert!(f.starts_with("<autoFilter ref=\"A1:E6\">"), "{f}");
    assert!(
        f.contains(
            "<filterColumn colId=\"0\"><filters blank=\"1\"><filter val=\"east\"/></filters>"
        ),
        "{f}"
    );
    // Numbers: also the result of a formula counts; a text is no number.
    let (f, hidden) = filtered(r#"{ "amount": { "when": ">=", "value": 100 } }"#);
    assert_eq!(hidden, [5, 6]);
    assert!(
        f.contains("<filterColumn colId=\"2\"><customFilters><customFilter operator=\"greaterThanOrEqual\" val=\"100\"/>"),
        "{f}"
    );
    // A number in a list is kept as the cell shows it.
    let (f, hidden) = filtered(r#"{ "C": { "only": [250.5, 300] } }"#);
    assert_eq!(hidden, [2, 5, 6]);
    assert!(
        f.contains("<filter val=\"250.50\"/><filter val=\"300\"/>"),
        "{f}"
    );
    // Dates are numbers.
    let (f, hidden) = filtered(
        r#"{ "Day": { "when": "between", "min": { "date": "2026-03-05" }, "max": { "date": "2026-04-02" } } }"#,
    );
    assert_eq!(hidden, [2, 5, 6]);
    assert!(
        f.contains("<customFilters and=\"1\"><customFilter operator=\"greaterThanOrEqual\" val=\"46086\"/><customFilter operator=\"lessThanOrEqual\" val=\"46114\"/>"),
        "{f}"
    );
    let (f, hidden) = filtered(r#"{ "Amount": { "when": "not-between", "min": 50, "max": 260 } }"#);
    assert_eq!(hidden, [2, 3, 6]);
    assert!(
        f.contains("<customFilters><customFilter operator=\"lessThan\" val=\"50\"/><customFilter operator=\"greaterThan\" val=\"260\"/>"),
        "{f}"
    );
    // Texts: * and ? are meant as written.
    let (f, hidden) = filtered(r#"{ "Note": { "when": "contains", "value": "% OFF*" } }"#);
    assert_eq!(hidden, [3, 4, 5, 6]);
    assert!(f.contains("<customFilter val=\"*% off~**\"/>"), "{f}");
    let (_, hidden) = filtered(r#"{ "Note": { "when": "begins-with", "value": "50" } }"#);
    assert_eq!(hidden, [3, 5, 6]);
    let (_, hidden) = filtered(r#"{ "B": { "when": "not-ends-with", "value": "m" } }"#);
    assert_eq!(hidden, [4]);
    let (_, hidden) = filtered(r#"{ "Region": { "when": "<>", "value": "east" } }"#);
    assert_eq!(hidden, [2, 5]);
    // Empty cells.
    let (f, hidden) = filtered(r#"{ "Item": { "when": "not-blank" } }"#);
    assert_eq!(hidden, [5]);
    assert!(
        f.contains("<customFilter operator=\"notEqual\" val=\" \"/>"),
        "{f}"
    );
    let (f, hidden) = filtered(r#"{ "Item": { "when": "blank" } }"#);
    assert_eq!(hidden, [2, 3, 4, 6]);
    assert!(f.contains("<filters blank=\"1\"/>"), "{f}");
    // Several columns: a row has to pass all of them.
    let (f, hidden) =
        filtered(r#"{ "Region": { "only": ["East"] }, "Amount": { "when": "<", "value": 50 } }"#);
    assert_eq!(hidden, [2, 3, 4, 6]);
    assert!(f.find("colId=\"0\"").expect("first") < f.find("colId=\"2\"").expect("second"));
}

#[test]
fn filters_that_are_turned_down() {
    let problems = |filter: &str| -> String {
        let json = format!(
            r##"{{ "heseb": 1, "sheets": [{{ "name": "S", "rows": [["Region", "Amount", "Amount"], ["East", 1, 2]],
                "filter": {filter} }}] }}"##
        );
        match heseb::render(&json, &Limits::default()) {
            Ok(_) => panic!("expected problems for {filter}"),
            Err(e) => e.to_string(),
        }
    };
    let col = |c: &str| problems(&format!(r#"{{ "range": "A1:C2", "columns": {c} }}"#));
    let p = col(r#"{ "Regoin": { "only": ["East"] } }"#);
    assert!(
        p.contains("/sheets/0/filter/columns/Regoin") && p.contains("region"),
        "{p}"
    );
    let p = col(r#"{ "Amount": { "only": [1] } }"#);
    assert!(p.contains("several columns") && p.contains("letter"), "{p}");
    let p = col(r#"{ "D": { "only": [1] } }"#);
    assert!(p.contains("no column \"D\""), "{p}");
    let p = col(r#"{ "A": { "only": ["East"] }, "Region": { "when": "blank" } }"#);
    assert!(p.contains("named twice"), "{p}");
    let p = col(r#"{ "A": { "only": ["East"], "when": "blank" } }"#);
    assert!(p.contains("one of the two"), "{p}");
    let p = col(r#"{ "A": {} }"#);
    assert!(p.contains("one of the two"), "{p}");
    let p = col(r#"{ "A": { "only": [] } }"#);
    assert!(p.contains("from 1 to 10000 values"), "{p}");
    let p = col(r#"{ "A": { "when": "contain", "value": "x" } }"#);
    assert!(
        p.contains("is not a condition") && p.contains("contains"),
        "{p}"
    );
    let p = col(r#"{ "B": { "when": "between", "min": 1 } }"#);
    assert!(p.contains("\"min\" and \"max\""), "{p}");
    let p = col(r#"{ "B": { "when": "between", "min": 5, "max": 1 } }"#);
    assert!(p.contains("greater than"), "{p}");
    let p = col(r#"{ "B": { "when": ">" } }"#);
    assert!(p.contains("needs a \"value\""), "{p}");
    let p = col(r#"{ "B": { "when": "blank", "value": 1 } }"#);
    assert!(p.contains("takes no \"value\""), "{p}");
    let p = col(r#"{ "B": { "when": "contains", "value": 5 } }"#);
    assert!(p.contains("compares with a text"), "{p}");
    let p = col(r#"{ "B": { "when": "=", "value": [1] } }"#);
    assert!(p.contains("a number, a text or a date"), "{p}");
    let p = problems(r#"{ "range": "nowhere" }"#);
    assert!(p.contains("is not a range"), "{p}");
    let p = problems(r#"{ "columns": {} }"#);
    assert!(p.contains("range"), "{p}");
    let p = problems("7");
    assert!(p.contains("a range or an object"), "{p}");
}

/// A workbook with a table of sales and, on a second sheet, what `pivot`
/// says.
fn pivot_book(second_sheet: &str) -> String {
    format!(
        r##"{{ "heseb": 1, "sheets": [
          {{ "name": "Data", "tables": [{{ "name": "Sales", "at": "A1", "totals": true,
            "columns": ["Region", "Item", {{ "name": "Volume", "total": "sum" }}, "Month"],
            "rows": [["East","Apple",9000,"July"],["West","Pear",5000,"July"],["North","Apple",3000,"August"],
                     ["East","Grape",8000,"August"],["West","Apple",6000,"September"]] }}] }},
          {{ "name": "Pivot", {second_sheet} }}
        ] }}"##
    )
}

#[test]
fn pivot_tables() {
    let json = pivot_book(
        r##""rows": [["Volume by region"]], "pivots": [
            { "source": "Sales", "at": "A3", "rows": ["region"], "columns": ["Item"], "filters": ["Month"],
              "values": [{ "field": "Volume", "name": "Total volume", "format": "#,##0" },
                         { "field": "Volume", "function": "average" }],
              "style": "medium4", "layout": "tabular", "row_totals": false },
            { "source": "Data!A1:D6", "at": "A30", "rows": ["Item", "Region"], "values": ["Volume"] }
        ]"##,
    );
    let r = heseb::render(&json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    let p = parts(&r.xlsx);
    // The source is the table without its totals row.
    let cache = &p["xl/pivotCache/pivotCacheDefinition1.xml"];
    assert!(
        cache.contains("<worksheetSource ref=\"A1:D6\" sheet=\"Data\"/>"),
        "{cache}"
    );
    assert!(cache.contains("refreshOnLoad=\"1\""), "{cache}");
    for field in ["Region", "Item", "Volume", "Month"] {
        assert!(
            cache.contains(&format!("<cacheField name=\"{field}\"")),
            "{cache}"
        );
    }
    let t = &p["xl/pivotTables/pivotTable1.xml"];
    assert!(t.contains("name=\"PivotTable1\""));
    // The filter stands at A3, the table two rows below.
    assert!(t.contains(" ref=\"A5:G11\""), "{t}");
    assert!(
        t.contains("<rowFields count=\"1\"><field x=\"0\"/></rowFields>"),
        "{t}"
    );
    assert!(t.contains("<pageField fld=\"3\""), "{t}");
    assert!(
        t.contains("<dataField name=\"Total volume\" fld=\"2\""),
        "{t}"
    );
    assert!(
        t.contains("<dataField name=\"Average of Volume\" fld=\"2\" subtotal=\"average\""),
        "{t}"
    );
    assert!(t.contains("name=\"PivotStyleMedium4\""), "{t}");
    // No total at the end of each row. In the file the two names are the
    // other way round from Excel's menu.
    assert!(
        t.contains("colGrandTotals=\"0\"") && !t.contains("rowGrandTotals"),
        "{t}"
    );
    let t2 = &p["xl/pivotTables/pivotTable2.xml"];
    assert!(
        t2.contains("ref=\"A30:B39\" firstDataCol=\"1\" firstHeaderRow=\"0\" firstDataRow=\"1\""),
        "{t2}"
    );
    assert!(
        t2.contains("<rowFields count=\"2\"><field x=\"1\"/><field x=\"0\"/></rowFields>"),
        "{t2}"
    );
    assert!(t2.contains("<dataField name=\"Sum of Volume\""), "{t2}");
    assert!(p["xl/worksheets/_rels/sheet2.xml.rels"].contains("pivotTable1.xml"));
    assert!(p["xl/workbook.xml"].contains("<pivotCaches>"));
    assert!(p["[Content_Types].xml"].contains("pivotTable+xml"));
}

#[test]
fn pivot_tables_that_are_turned_down() {
    let problems = |pivot: &str, more: &str| -> String {
        let json = pivot_book(&format!(r##""pivots": [{pivot}] {more}"##));
        match heseb::render(&json, &Limits::default()) {
            Ok(_) => panic!("expected problems for {pivot}"),
            Err(e) => e.to_string(),
        }
    };
    let p = problems(r#"{ "source": "Sale", "values": ["Volume"] }"#, "");
    assert!(p.contains("/sheets/1/pivots/0/source"), "{p}");
    let p = problems(
        r#"{ "source": "Sales", "rows": ["Regoin"], "values": ["Volume"] }"#,
        "",
    );
    assert!(
        p.contains("no column \"Regoin\"") && p.contains("Region"),
        "{p}"
    );
    let p = problems(r#"{ "source": "Sales", "rows": ["Region"] }"#, "");
    assert!(p.contains("sums up from 1 to 64 fields"), "{p}");
    let p = problems(
        r#"{ "source": "Sales", "rows": ["Region"], "columns": ["REGION"], "values": ["Volume"] }"#,
        "",
    );
    assert!(p.contains("already among the rows"), "{p}");
    let p = problems(
        r#"{ "source": "Sales", "values": ["Volume", { "field": "volume" }] }"#,
        "",
    );
    assert!(p.contains("the same way twice"), "{p}");
    let p = problems(
        r#"{ "source": "Sales", "values": [{ "field": "Volume", "name": "Item" }] }"#,
        "",
    );
    assert!(p.contains("already the header of a column"), "{p}");
    let p = problems(
        r#"{ "source": "Sales", "values": [{ "field": "Volume", "function": "median" }] }"#,
        "",
    );
    assert!(p.contains("/values/0/function"), "{p}");
    let p = problems(
        r#"{ "source": "Sales", "values": ["Volume"], "style": "medium40" }"#,
        "",
    );
    assert!(p.contains("is not a look of a pivot table"), "{p}");
    let p = problems(r#"{ "source": "Data!A1:D1", "values": ["Volume"] }"#, "");
    assert!(p.contains("no rows under its header"), "{p}");
    let p = problems(r#"{ "source": "Data!A1:F6", "values": ["Volume"] }"#, "");
    assert!(p.contains("header cell Data!E1 is empty"), "{p}");
    // Whatever stands where the table will grow is found before Excel does.
    let p = problems(
        r#"{ "source": "Sales", "at": "A3", "rows": ["Region"], "values": ["Volume"] }"#,
        r#", "cells": { "B5": "in the way" }"#,
    );
    assert!(p.contains("would run into the cell B5"), "{p}");
    let p = problems(
        r#"{ "source": "Sales", "at": "A3", "rows": ["Region"], "values": ["Volume"] },
           { "source": "Sales", "at": "B4", "rows": ["Item"], "values": ["Volume"] }"#,
        "",
    );
    assert!(
        p.contains("would run into the pivot table \"PivotTable1\""),
        "{p}"
    );
    // On the sheet of its source it must not reach into it.
    let json = r#"{ "heseb": 1, "sheets": [{ "name": "S", "rows": [["a", "b"], ["x", 1], ["y", 2]],
        "pivots": [{ "source": "A1:B3", "at": "B2", "rows": ["a"], "values": ["b"] }] }] }"#;
    let e = heseb::render(json, &Limits::default())
        .expect_err("problems")
        .to_string();
    assert!(e.contains("its own source"), "{e}");
    // A protected sheet keeps Excel from filling the table: a warning.
    let json = pivot_book(
        r#""protect": true, "pivots": [{ "source": "Sales", "rows": ["Region"], "values": ["Volume"] }]"#,
    );
    let r = heseb::render(&json, &Limits::default()).expect("a workbook");
    assert!(
        r.warnings[0].message.contains("protected sheet"),
        "{:?}",
        r.warnings
    );
}

const THEMED: &str = r##"{
  "heseb": 1,
  "theme": { "name": "House & Co",
    "colors": { "accent1": "#0b6e4f", "text2": "#12303b", "link": "#aa0066" },
    "fonts": { "heading": "Georgia", "body": "Verdana" } },
  "sheets": [
    { "name": "S", "split": "B4", "columns": { "A": { "width": 20 } }, "row_heights": { "1": 30 },
      "rows": [
        [{ "value": "Title", "font": "heading", "color": "text2", "size": 16 }, { "value": "x", "fill": { "base": "accent1", "lighter": 0.8 } }],
        ["plain", { "value": "own", "font": "Arial" }, { "value": "web", "link": "https://example.com" }],
        ["a", 1], ["b", 2]
      ],
      "charts": [{ "type": "column", "at": "D2", "series": [{ "name": "n", "values": "B3:B4", "color": "accent1" }] }] },
    { "name": "T", "split": { "columns": 2 }, "rows": [[1, 2, 3]] }
  ]
}"##;

#[test]
fn themes_and_split_windows() {
    let p = render(THEMED);
    let theme = &p["xl/theme/theme1.xml"];
    for want in [
        " name=\"House &amp; Co\"",
        "<a:accent1><a:srgbClr val=\"0B6E4F\"/></a:accent1>",
        "<a:dk2><a:srgbClr val=\"12303B\"/></a:dk2>",
        // What was not named stays as it is in Excel.
        "<a:accent2><a:srgbClr val=\"C0504D\"/></a:accent2>",
        "<a:hlink><a:srgbClr val=\"AA0066\"/></a:hlink>",
        "<a:majorFont><a:latin typeface=\"Georgia\"/>",
        "<a:minorFont><a:latin typeface=\"Verdana\"/>",
    ] {
        assert!(theme.contains(want), "{want}");
    }
    let styles = &p["xl/styles.xml"];
    for want in [
        "<name val=\"Verdana\"/><family val=\"2\"/><scheme val=\"minor\"/>",
        "<color theme=\"3\"/><name val=\"Georgia\"/><family val=\"2\"/><scheme val=\"major\"/>",
        "<fgColor theme=\"4\" tint=\"0.79998168889431442\"/>",
        "<name val=\"Arial\"/>",
        "FFAA0066",
    ] {
        assert!(styles.contains(want), "{want}\n{styles}");
    }
    assert!(!styles.contains("Calibri"), "{styles}");
    assert!(p["xl/charts/chart1.xml"].contains("<a:schemeClr val=\"accent1\"/>"));

    // 20 characters are 145 pixels; the heights are 30 + 15 + 15 points.
    let s = &p["xl/worksheets/sheet1.xml"];
    assert!(
        s.contains(
            "<pane xSplit=\"2565\" ySplit=\"1500\" topLeftCell=\"B4\" activePane=\"bottomRight\"/>"
        ),
        "{}",
        &s[..900]
    );
    let t = &p["xl/worksheets/sheet2.xml"];
    assert!(
        t.contains("<pane xSplit=\"2310\" topLeftCell=\"C1\" activePane=\"topRight\"/>"),
        "{}",
        &t[..900]
    );
    let a = heseb::render(THEMED, &Limits::default()).expect("a workbook");
    let b = heseb::render(THEMED, &Limits::default()).expect("a workbook");
    assert!(a.xlsx == b.xlsx, "the same input gives the same bytes");
}

#[test]
fn themes_that_are_turned_down() {
    let no = |top: &str, sheet: &str, want: &str| {
        let json = format!(
            r#"{{ "heseb": 1, {top} "sheets": [{{ "name": "S", {sheet} "rows": [[1]] }}] }}"#
        );
        let got = match heseb::render(&json, &Limits::default()) {
            Err(e) => e.to_string(),
            Ok(_) => panic!("expected a problem: {json}"),
        };
        assert!(got.contains(want), "{json}\nexpected: {want}\ngot: {got}");
    };
    no(
        r#""theme": { "colors": { "accent1": "accent2" } },"#,
        "",
        "another colour of the theme",
    );
    no(
        r#""theme": { "colors": { "acent1": "red" } },"#,
        "",
        "accent1",
    );
    no(
        r#""theme": { "fonts": { "body": "a\nb" } },"#,
        "",
        "is not the name of a font",
    );
    no(
        r#""theme": { "fonts": { "body": "heading" } },"#,
        "",
        "is not the name of a font",
    );
    no("", r#""split": "A1","#, "nothing to split");
    no("", r#""split": "A5000","#, "up to 1000");
    no("", r#""split": "A5", "freeze": "A2","#, "either");
}

/// The numbers of the rows that are hidden, up to `last`.
fn hidden_rows(sheet: &str, last: u32) -> Vec<u32> {
    (1..=last)
        .filter(|n| {
            sheet.find(&format!("<row r=\"{n}\"")).is_some_and(|at| {
                let end = at + sheet[at..].find('>').expect("a tag end");
                sheet[at..end].contains("hidden=\"1\"")
            })
        })
        .collect()
}

/// What a formula cell holds.
fn stored(sheet: &str, at: &str) -> String {
    let c = cell(sheet, at);
    let from = c.find("<v>").unwrap_or_else(|| panic!("no value in {c}")) + 3;
    c[from..from + c[from..].find("</v>").expect("an end")].to_owned()
}

#[test]
fn filters_and_sorting_of_tables() {
    let p = render(
        r##"{ "heseb": 1, "sheets": [{ "name": "S", "cells": {
                "H1": { "formula": "=SUM(Orders[Net])" }, "H2": { "formula": "=SUBTOTAL(9,Orders[Net])" }, "H3": { "formula": "=H2*2" },
                "H4": { "formula": "=AGGREGATE(9,5,Orders[Net])" } },
            "tables": [{ "name": "Orders", "at": "B3", "totals": true,
              "columns": [{ "name": "Region", "total_label": "Total" }, { "name": "Net", "total": "sum" },
                { "name": "Double", "formula": "=[@Net]*2", "total": "max" }, { "name": "Day", "format": "date" }],
              "rows": [["East", 10, null, "2026-03-01"], ["West", 30, null, null], ["east", 20, null, "2026-01-05"],
                       ["North", null, null, "2026-02-01"], ["West", 40, null, "2026-05-01"]],
              "sort": ["Region", { "column": "Net", "descending": true }],
              "filter": { "Double": { "when": ">", "value": 20 }, "Region": { "only": ["East", "West"] } } }] }] }"##,
    );
    let s = &p["xl/worksheets/sheet1.xml"];
    // Sorted: east 20, East 10, North, West 40, West 30.
    let nets: Vec<String> = ["C4", "C5", "C7", "C8"]
        .iter()
        .map(|a| stored(s, a))
        .collect();
    assert_eq!(nets, ["20", "10", "40", "30"]);
    // Formulas of the column stay with their rows.
    assert_eq!(stored(s, "D7"), "80");
    // East 10 gives 20, which is not more than 20; North is not listed.
    assert_eq!(hidden_rows(s, 9), [5, 6]);
    // Totals leave the hidden rows out; SUM does not.
    assert_eq!(stored(s, "C9"), "90");
    assert_eq!(stored(s, "D9"), "80");
    assert_eq!(stored(s, "H1"), "100");
    assert_eq!(stored(s, "H2"), "90");
    assert_eq!(stored(s, "H3"), "180");
    assert_eq!(stored(s, "H4"), "90");
    let t = &p["xl/tables/table1.xml"];
    assert!(
        t.contains(concat!(
            "<autoFilter ref=\"B3:E8\">",
            "<filterColumn colId=\"0\"><filters><filter val=\"East\"/><filter val=\"West\"/></filters></filterColumn>",
            "<filterColumn colId=\"2\"><customFilters><customFilter operator=\"greaterThan\" val=\"20\"/></customFilters></filterColumn>",
            "</autoFilter><sortState ref=\"B4:E8\"><sortCondition ref=\"B4:B8\"/>",
            "<sortCondition descending=\"1\" ref=\"C4:C8\"/></sortState><tableColumns"
        )),
        "{t}"
    );
}

#[test]
fn tables_sorted_from_data() {
    // Empty cells come last both ways; dates go by the day; equal rows keep
    // their order.
    let order = |sort: &str| -> Vec<String> {
        let p = render(&format!(
            r##"{{ "heseb": 1, "data": {{ "d": [
                  {{ "n": "a", "day": "2026-10-01" }}, {{ "n": "b" }}, {{ "n": "c", "day": "2026-02-01" }},
                  {{ "n": "d", "day": "2026-10-01" }}] }},
                "sheets": [{{ "name": "S", "tables": [{{ "from": "d", "filter": false, "sort": {sort},
                  "columns": [{{ "name": "Name", "field": "n" }}, {{ "name": "Day", "field": "day", "format": "date" }}] }}] }}] }}"##
        ));
        assert!(!p["xl/tables/table1.xml"].contains("<autoFilter"));
        let texts: Vec<&str> = p["xl/sharedStrings.xml"]
            .split("<t>")
            .skip(1)
            .map(|t| &t[..t.find('<').expect("an end")])
            .collect();
        (2..=5)
            .map(|r| {
                let i: usize = stored(&p["xl/worksheets/sheet1.xml"], &format!("A{r}"))
                    .parse()
                    .expect("a text");
                texts[i].to_owned()
            })
            .collect()
    };
    assert_eq!(order(r#""Day""#), ["c", "a", "d", "b"]);
    assert_eq!(
        order(r#"{ "column": "day", "descending": true }"#),
        ["a", "d", "c", "b"]
    );
    assert_eq!(
        order(r#"["Day", { "column": "Name", "descending": true }]"#),
        ["c", "d", "a", "b"]
    );
}

#[test]
fn subtotals_leave_out_hidden_rows() {
    let p = render(
        r##"{ "heseb": 1, "sheets": [{ "name": "S",
            "cells": { "C1": { "formula": "=SUBTOTAL(9,A2:A5)" }, "C2": { "formula": "=SUBTOTAL(109,A2:A5)" }, "C3": { "formula": "=AGGREGATE(9,4,A2:A5)" }, "C4": { "formula": "=AGGREGATE(9,5,A2:A5)" } },
            "rows": [["n"], [1], { "cells": [10], "hidden": true }, [100], [1000]] }] }"##,
    );
    let s = &p["xl/worksheets/sheet1.xml"];
    assert_eq!(hidden_rows(s, 5), [3]);
    let got: Vec<String> = ["C1", "C2", "C3", "C4"]
        .iter()
        .map(|a| stored(s, a))
        .collect();
    assert_eq!(got, ["1111", "1101", "1111", "1101"]);
    // A filter on a range counts for every number of SUBTOTAL.
    let p = render(
        r##"{ "heseb": 1, "sheets": [{ "name": "S",
            "cells": { "C1": { "formula": "=SUBTOTAL(9,A2:A5)" } }, "filter": { "range": "A1:A5", "columns": { "n": { "when": "<", "value": 50 } } },
            "rows": [["n"], [1], [10], [100], [1000]] }] }"##,
    );
    let s = &p["xl/worksheets/sheet1.xml"];
    assert_eq!(hidden_rows(s, 5), [4, 5]);
    assert_eq!(stored(s, "C1"), "11");
}

#[test]
fn table_filters_and_sorting_that_are_turned_down() {
    let problems = |more: &str| -> String {
        let json = format!(
            r##"{{ "heseb": 1, "sheets": [{{ "name": "S", "tables": [{{
                "columns": ["Region", "Net", {{ "name": "Double", "formula": "=[@Net]*2" }}, {{ "name": "Place", "formula": "=-ROW()" }}, {{ "name": "Chance", "formula": "=RAND()" }}],
                {more} }}] }}] }}"##
        );
        match heseb::render(&json, &Limits::default()) {
            Ok(_) => panic!("expected problems for {more}"),
            Err(e) => e.to_string(),
        }
    };
    let rows = r#""rows": [["East", 1, null], ["West", 2, null]]"#;
    let p = problems(&format!(r#"{rows}, "sort": "Place""#));
    assert!(
        p.contains("/tables/0/sort") && p.contains("change with the order"),
        "{p}"
    );
    let p = problems(&format!(r#"{rows}, "sort": "Chance""#));
    assert!(p.contains("is not calculated here"), "{p}");
    let p = problems(&format!(r#"{rows}, "sort": "Regoin""#));
    assert!(
        p.contains("no column \"Regoin\"") && p.contains("Region"),
        "{p}"
    );
    let p = problems(&format!(r#"{rows}, "sort": ["Net", "net"]"#));
    assert!(p.contains("named twice"), "{p}");
    let p = problems(
        r#""rows": [["East", { "formula": "=SUM(A2:A3)" }], ["West", 1], ["North", 1]], "sort": "Region""#,
    );
    assert!(p.contains("/rows/0") && p.contains("some rows"), "{p}");
    let p = problems(&format!(
        r#"{rows}, "header": false, "filter": {{ "Net": {{ "when": "=", "value": 1 }} }}"#
    ));
    assert!(p.contains("without a header row"), "{p}");
    let p = problems(&format!(
        r#"{rows}, "filter": {{ "Nett": {{ "only": [1] }} }}"#
    ));
    assert!(p.contains("/tables/0/filter/Nett"), "{p}");
    let p = problems(&format!(r#"{rows}, "filter": "Net""#));
    assert!(p.contains("true, false, or an object"), "{p}");
}

#[test]
fn filters_and_results_nobody_knows() {
    // Without a moment nobody knows what is late: the rows stay.
    let json = r##"{ "heseb": 1, "sheets": [{ "name": "S", "tables": [{ "name": "T", "at": "A1",
        "columns": ["Due", { "name": "State", "formula": "=IF([@Due]<TODAY(),\"late\",\"ok\")" }],
        "rows": [[1], [2]], "filter": { "State": { "only": ["late"] } } }] }] }"##;
    let r = heseb::render(json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    let s = &parts(&r.xlsx)["xl/worksheets/sheet1.xml"];
    assert!(!s.contains("hidden=\"1\""), "{s}");
    assert!(
        r.warnings
            .iter()
            .any(|w| w.message.contains("2 rows stay visible")),
        "{:?}",
        r.warnings
    );
}

#[test]
fn filters_tell_texts_from_numbers() {
    // Parts are looked for in texts only, as Excel does.
    assert_eq!(
        filtered(r#"{ "Amount": { "when": "contains", "value": "0" } }"#).1,
        [2, 3, 4, 5, 6]
    );
    assert_eq!(
        filtered(r#"{ "Amount": { "when": "not-contains", "value": "n" } }"#).1,
        [6]
    );
    // A number behind ">" is one, also when it is written as a text.
    let (f, hidden) = filtered(r#"{ "Amount": { "when": ">", "value": "100" } }"#);
    assert_eq!(hidden, [2, 5, 6]);
    assert!(f.contains("operator=\"greaterThan\" val=\"100\""), "{f}");
}

#[test]
fn rows_hidden_by_hand_inside_a_filter() {
    let sheet = |filter: &str| {
        let p = render(&format!(
            r##"{{ "heseb": 1, "sheets": [{{ "name": "S",
                "rows": [["n", "k"], [1, "a"], {{ "cells": [2, "a"], "hidden": true }}, [4, "b"], [8, "a"]],
                "cells": {{ "D1": {{ "formula": "=SUBTOTAL(9,A2:A5)" }} }}{filter} }}] }}"##
        ));
        cell(&p["xl/worksheets/sheet1.xml"], "D1").to_owned()
    };
    assert!(sheet("").contains("<v>15</v>"));
    let got = sheet(r#", "filter": { "range": "A1:B5", "columns": { "k": { "only": ["a"] } } }"#);
    assert!(got.contains("<v>9</v>"), "{got}");
}

#[test]
fn empty_texts_are_empty_cells() {
    let p = render(
        r#"{ "heseb": 1, "sheets": [{ "name": "S", "rows": [["", { "formula": "=COUNTA(A1)" }, { "formula": "=ISBLANK(A1)" }]],
            "tables": [{ "name": "T", "at": "A3", "columns": ["k"], "rows": [[""], ["Zebra"], ["Äpfel"], ["Birne"]], "sort": "k" }] }] }"#,
    );
    let s = &p["xl/worksheets/sheet1.xml"];
    assert!(cell(s, "B1").contains("<v>0</v>"), "{s}");
    assert!(cell(s, "C1").contains("<v>1</v>"), "{s}");
    let strings = &p["xl/sharedStrings.xml"];
    let at = |t: &str| strings.find(t).unwrap_or_else(|| panic!("{t}: {strings}"));
    assert!(at("Äpfel") < at("Birne") && at("Birne") < at("Zebra"));
}

#[test]
fn names_of_sheets_with_spaces_are_quoted() {
    let p = render(
        r#"{ "heseb": 1, "sheets": [{ "name": "My Sheet", "rows": [[5]] }, { "name": "S", "rows": [[{ "formula": "='My Sheet'!Total*2" }]] }],
            "names": { "Total": { "refers": "='My Sheet'!$A$1", "sheet": "My Sheet" } } }"#,
    );
    let c = cell(&p["xl/worksheets/sheet2.xml"], "A1").to_owned();
    assert!(c.contains("<f>'My Sheet'!Total*2</f><v>10</v>"), "{c}");
}

#[test]
fn shapes_and_lines() {
    let p = render(
        r##"{ "heseb": 1, "sheets": [{ "name": "Empty", "rows": [["x"]] }, { "name": "S", "rows": [["a", 1], ["b", 2]],
            "columns": { "C": 20 },
            "charts": [{ "type": "column", "data": "A1:B2", "at": "J1" }],
            "text_boxes": [{ "text": "Box", "at": "B2" }],
            "shapes": [
              { "shape": "arrow-right", "text": "Go <on>", "at": "B2", "fill": "#336699", "color": "#ffffff", "alt": "A way" },
              { "shape": "line", "at": "E6", "to": "B2", "start": "circle", "end": "triangle", "dash": "dashed", "line": "#cc0000", "line_width": 2 },
              { "shape": "line", "at": "A9", "width": 300 },
              { "shape": "pill", "at": "A1" },
              { "shape": "flowChartDecision", "at": "D1", "fill": "#eeeeee", "dash": "dotted" }
            ] }] }"##,
    );
    let d = &p["xl/drawings/drawing1.xml"];
    let anchors: Vec<&str> = d.split("<xdr:twoCellAnchor").skip(1).collect();
    assert_eq!(anchors.len(), 7, "{d}");
    let with = |mark: &str| {
        let found: Vec<&&str> = anchors.iter().filter(|a| a.contains(mark)).collect();
        assert_eq!(found.len(), 1, "{mark}: {d}");
        *found[0]
    };
    assert!(with("<a:t>Box</a:t>").contains("txBox=\"1\"") && d.matches("txBox").count() == 1);
    let a = with("prst=\"rightArrow\"");
    assert!(
        a.contains("Go &lt;on&gt;") && a.contains("descr=\"A way\""),
        "{a}"
    );
    assert!(
        a.contains("<a:srgbClr val=\"336699\"/>") && a.contains("anchor=\"ctr\""),
        "{a}"
    );
    // A line up and to the left: the corners in order, and turned over.
    let l = with("flipH=\"1\" flipV=\"1\"");
    assert!(l.contains("prst=\"line\"") && !l.contains("txBody"), "{l}");
    assert!(
        l.contains("<xdr:from><xdr:col>1</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>1</xdr:row>")
            && l.contains(
                "<xdr:to><xdr:col>4</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>5</xdr:row>"
            ),
        "{l}"
    );
    // B and D have 64 pixels, C has 145; four rows of 20.
    assert!(l.contains("<a:ext cx=\"2600325\" cy=\"762000\"/>"), "{l}");
    assert!(
        l.contains("<a:prstDash val=\"dash\"/><a:headEnd type=\"oval\"/><a:tailEnd type=\"triangle\"/></a:ln>"),
        "{l}"
    );
    let level = with("<a:ext cx=\"2857500\" cy=\"0\"/>");
    assert_eq!(
        level
            .matches("<xdr:row>8</xdr:row><xdr:rowOff>0</xdr:rowOff>")
            .count(),
        2,
        "{level}"
    );
    assert!(l.contains("<a:off x=\"609600\" y=\"190500\"/>"), "{l}");
    assert!(with("val 50000").contains("<a:noFill/>"));
    assert!(with("flowChartDecision").contains("sysDot"));
}

#[test]
fn shapes_that_are_turned_down() {
    for (shape, message) in [
        (r#"{ "shape": "elipse" }"#, "ellipse"),
        (r#"{ "shape": "line", "text": "x" }"#, "no text"),
        (r#"{ "shape": "line", "color": "red" }"#, "\"line\""),
        (r#"{ "shape": "line", "bold": true }"#, "no \"bold\""),
        (r#"{ "shape": "line", "line": false }"#, "cannot be seen"),
        (r#"{ "shape": "rect", "end": "arrow" }"#, "only a line"),
        (
            r#"{ "shape": "line", "at": "B2", "to": "B2" }"#,
            "starts in",
        ),
        (r#"{ "shape": "line", "to": "B2", "width": 3 }"#, "not both"),
        (r#"{ "shape": "line", "width": 0 }"#, "at least one"),
        (r#"{ "shape": "line", "to": "ZZZZ1" }"#, "not a cell"),
        (r#"{ "shape": "rect", "width": 1e9 }"#, "pixels"),
        (r#"{ "dash": "dased" }"#, "dashed"),
        (
            r#"{ "shape": "line", "width": 9, "rotate": 5 }"#,
            "not turned",
        ),
        (r#"{ "rotate": 361 }"#, "-360 to 360"),
    ] {
        let json =
            format!(r#"{{ "heseb": 1, "sheets": [{{ "name": "S", "shapes": [{shape}] }}] }}"#);
        match heseb::render(&json, &Limits::default()) {
            Ok(_) => panic!("accepted: {shape}"),
            Err(e) => assert!(e.to_string().contains(message), "{shape}: {e}"),
        }
    }
}

#[test]
fn comments_name_people() {
    let book = |comment: &str| {
        format!(
            r#"{{ "heseb": 1, "sheets": [{{ "name": "S", "rows": [[{{ "value": 1, "comment": {comment} }}]] }}] }}"#
        )
    };
    let p = render(&book(
        r#"{ "comment": "😀 @Ann and @Ann Lee, not @Anna: see @Ann.", "author": "Bob", "mentions": ["Ann", "@Ann Lee"],
             "replies": [{ "comment": "@Bob yes", "author": "Ann", "mentions": ["Bob"] }] }"#,
    ));
    let t = &p["xl/threadedComments/threadedComment1.xml"];
    for place in [
        "startIndex=\"3\" length=\"4\"",
        "startIndex=\"12\" length=\"8\"",
        "startIndex=\"37\" length=\"4\"",
        "startIndex=\"0\" length=\"4\"",
    ] {
        assert_eq!(t.matches(place).count(), 1, "{place}: {t}");
    }
    assert_eq!(t.matches("<mention ").count(), 4, "{t}");
    assert_eq!(t.matches("<mentions>").count(), 2, "{t}");
    let people = &p["xl/persons/person.xml"];
    assert_eq!(people.matches("<person ").count(), 3, "{people}");
    let signs = format!(
        r#"{{ "comment": "{} @Ann", "mentions": ["Ann"] }}"#,
        "@".repeat(1_000)
    );
    let places = format!(
        r#"{{ "comment": "{}", "mentions": ["A"] }}"#,
        "@A ".repeat(101)
    );
    let names = format!(
        r#"{{ "comment": "@A", "mentions": [{}"A"] }}"#,
        "\"A\",".repeat(100)
    );
    for (comment, message) in [
        (
            r#"{ "comment": "Ann, see", "mentions": ["Ann"] }"#,
            "does not hold \"@Ann\"",
        ),
        (
            r#"{ "comment": "@Anna", "mentions": ["Ann"] }"#,
            "does not hold \"@Ann\"",
        ),
        (
            r#"{ "comment": "@", "mentions": ["@"] }"#,
            "1 to 255 characters",
        ),
        (&signs, "up to 1000 @"),
        (&places, "up to 100 places"),
        (&names, "up to 100 people"),
    ] {
        match heseb::render(&book(comment), &Limits::default()) {
            Ok(_) => panic!("accepted: {comment}"),
            Err(e) => assert!(e.to_string().contains(message), "{comment}: {e}"),
        }
    }
}

#[test]
fn comments_with_answers() {
    let json = r#"{ "heseb": 1, "info": { "author": "Ada <L>", "date": "2026-12-18" }, "sheets": [
        { "name": "Notes", "rows": [[{ "value": 1, "note": "Plain" }]] },
        { "name": "S", "rows": [[{ "value": "x", "comment": "Really & truly?" }, { "value": 2, "note": "Beside" }],
          [{ "value": 3, "comment": { "comment": "Before tax?", "author": "Grace \"G\" Hopper", "date": "2026-12-01T23:59:59.9Z", "resolved": true,
             "replies": [{ "comment": "Yes." }, { "comment": "Good.", "author": "Grace \"G\" Hopper", "date": "2026-12-03" }] } }]] }
        ] }"#;
    let p = render(json);
    let t = &p["xl/threadedComments/threadedComment1.xml"];
    let list: Vec<&str> = t.split("<threadedComment ").skip(1).collect();
    assert_eq!(list.len(), 4, "{t}");
    let word = |s: &str, k: &str| {
        let a = s
            .find(&format!(" {k}=\""))
            .unwrap_or_else(|| panic!("{k}: {s}"))
            + k.len()
            + 3;
        s[a..a + s[a..].find('"').expect("an end")].to_owned()
    };
    let ids: std::collections::BTreeSet<String> = list.iter().map(|c| word(c, "id")).collect();
    assert_eq!(ids.len(), 4);
    assert!(
        list[0].starts_with("ref=\"A1\" dT=\"2026-12-18T00:00:00.00\""),
        "{t}"
    );
    assert!(list[0].contains("<text>Really &amp; truly?</text>"), "{t}");
    assert!(
        list[1].contains("dT=\"2026-12-02T00:00:00.00\"") && list[1].contains(" done=\"1\""),
        "{t}"
    );
    for c in &list[2..] {
        assert_eq!(word(c, "parentId"), word(list[1], "id"));
        assert!(c.starts_with("ref=\"A2\""), "{t}");
    }
    // Two people, each known by a number.
    let people = &p["xl/persons/person.xml"];
    assert_eq!(people.matches("<person ").count(), 2, "{people}");
    assert!(people.contains("displayName=\"Ada &lt;L&gt;\""), "{people}");
    assert!(people.contains(&word(list[1], "personId")), "{people}");
    assert_eq!(word(list[1], "personId"), word(list[3], "personId"));
    // A note beside each comment says which it stands for.
    let notes = &p["xl/comments2.xml"];
    for c in [list[0], list[1]] {
        let id = word(c, "id");
        assert!(
            notes.contains(&format!("<author>tc={id}</author>")),
            "{notes}"
        );
        assert!(notes.contains(&format!("xr:uid=\"{id}\"")), "{notes}");
    }
    assert_eq!(notes.matches("xr:uid=").count(), 2, "{notes}");
    assert!(
        notes.contains("Before tax?\nReply:\n    Yes.\nReply:\n    Good."),
        "{notes}"
    );
    assert!(
        p["xl/worksheets/_rels/sheet2.xml.rels"].contains("threadedComments/threadedComment1.xml")
    );
    assert!(p["xl/_rels/workbook.xml.rels"].contains("persons/person.xml"));
    assert!(p["[Content_Types].xml"].contains("/xl/persons/person.xml"));
    assert!(!p["xl/comments1.xml"].contains("xr:"));
    for (cell, message) in [
        (r#"{ "comment": " " }"#, "says nothing"),
        (r#"{ "comment": "a", "note": "b" }"#, "a note and a comment"),
        (r#"{ "comment": { "author": "A" } }"#, "comment"),
        (
            r#"{ "comment": { "comment": "a", "author": "A\nB" } }"#,
            "on one line",
        ),
        (
            r#"{ "comment": { "comment": "a", "date": "12:30" } }"#,
            "not a date",
        ),
        (
            r#"{ "comment": { "comment": "a", "replies": [{ "comment": "" }] } }"#,
            "says nothing",
        ),
    ] {
        let json =
            format!(r#"{{ "heseb": 1, "sheets": [{{ "name": "S", "rows": [[{cell}]] }}] }}"#);
        match heseb::render(&json, &Limits::default()) {
            Ok(_) => panic!("accepted: {cell}"),
            Err(e) => assert!(e.to_string().contains(message), "{cell}: {e}"),
        }
    }
}

#[test]
fn shapes_are_turned() {
    let p = render(
        r#"{ "heseb": 1, "sheets": [{ "name": "S", "shapes": [
            { "shape": "arrow_right", "at": "E10", "width": 128, "height": 40, "rotate": 30 },
            { "shape": "heart", "at": "E10", "width": 128, "height": 40, "rotate": -90 },
            { "shape": "star", "at": "A1", "width": 128, "height": 40, "rotate": 90.5 },
            { "shape": "plus", "at": "H1", "rotate": 360 }
        ] }] }"#,
    );
    let d = &p["xl/drawings/drawing1.xml"];
    let anchor = |mark: &str| {
        d.split("<xdr:twoCellAnchor")
            .find(|a| a.contains(mark))
            .unwrap_or_else(|| panic!("{mark}: {d}"))
    };
    let at = |name: &str, c: u32, x: u32, r: u32, y: u32| {
        format!(
            "<xdr:{name}><xdr:col>{c}</xdr:col><xdr:colOff>{x}</xdr:colOff><xdr:row>{r}</xdr:row><xdr:rowOff>{y}</xdr:rowOff></xdr:{name}>"
        )
    };
    // Turned a little, the corners are those it had.
    let a = anchor("rightArrow");
    assert!(a.contains("<a:xfrm rot=\"1800000\">"), "{a}");
    assert!(
        a.contains(&at("from", 4, 0, 9, 0)) && a.contains(&at("to", 6, 0, 11, 0)),
        "{a}"
    );
    // On its side it is 40 wide and 128 high around the same middle, here
    // moved by 25 pixels as the second thing in its cell.
    let h = anchor("\"heart\"");
    assert!(h.contains("rot=\"16200000\""), "{h}");
    assert!(h.contains("<a:ext cx=\"1219200\" cy=\"381000\"/>"), "{h}");
    let (x, y) = (256 + 44, 180 - 44);
    let moved = {
        let a = h.find("<a:off x=\"").expect("a place") + 10;
        let x: u32 = h[a..a + h[a..].find('"').expect("an end")]
            .parse()
            .expect("a number");
        x / 9525 - 256
    };
    let place = |name: &str, x: u32, y: u32| at(name, x / 64, x % 64 * 9525, y / 20, y % 20 * 9525);
    assert!(
        h.contains(&place("from", x + moved, y + moved)),
        "{moved} {h}"
    );
    assert!(
        h.contains(&place("to", x + moved + 40, y + moved + 128)),
        "{h}"
    );
    // At the top of the sheet it is moved down.
    let s = anchor("star5");
    assert!(s.contains("rot=\"5430000\""), "{s}");
    assert!(
        s.contains(&place("from", 44, 0)) && s.contains(&place("to", 84, 128)),
        "{s}"
    );
    assert!(s.contains("<a:off x=\"0\" y=\"419100\"/>"), "{s}");
    assert!(!anchor("\"plus\"").contains("rot="));
}

#[test]
fn small_lines_and_lines_from_crowded_or_hidden_cells() {
    let mut shapes = vec![
        r#"{ "shape": "line", "at": "A30", "width": 300, "height": 3 }"#.to_owned(),
        r#"{ "shape": "line", "at": "A40", "width": 1, "height": 200 }"#.to_owned(),
        r#"{ "shape": "line", "at": "D1", "to": "D9", "dash": "dotted" }"#.to_owned(),
    ];
    for _ in 0..25 {
        shapes.push(r#"{ "shape": "line", "at": "B2", "to": "C8" }"#.to_owned());
    }
    let p = render(&format!(
        r#"{{ "heseb": 1, "sheets": [{{ "name": "S", "columns": {{ "D": {{ "hidden": true }} }}, "shapes": [{}] }}] }}"#,
        shapes.join(",")
    ));
    let d = &p["xl/drawings/drawing1.xml"];
    let anchors: Vec<&str> = d.split("<xdr:twoCellAnchor").skip(1).collect();
    assert_eq!(anchors.len(), 28);
    let start = |c: u32, r: u32| {
        format!(
            "<xdr:from><xdr:col>{c}</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{r}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from>"
        )
    };
    // Each starts in its cell, however many start there.
    assert_eq!(d.matches(&start(1, 1)).count(), 25, "{d}");
    let hidden = anchors
        .iter()
        .find(|a| a.contains("sysDot"))
        .expect("a line");
    assert!(hidden.contains(&start(3, 0)), "{hidden}");
    assert!(
        hidden.contains("<a:ext cx=\"0\" cy=\"1524000\"/>"),
        "{hidden}"
    );
    let flat = anchors
        .iter()
        .find(|a| a.contains("<a:ext cx=\"2857500\" cy=\"28575\"/>"))
        .expect("the flat line");
    assert!(
        flat.contains("<xdr:row>29</xdr:row><xdr:rowOff>28575</xdr:rowOff></xdr:to>"),
        "{flat}"
    );
    let thin = anchors
        .iter()
        .find(|a| a.contains("<a:ext cx=\"9525\" cy=\"1905000\"/>"))
        .expect("the thin line");
    assert!(
        thin.contains("<xdr:to><xdr:col>0</xdr:col><xdr:colOff>9525</xdr:colOff>"),
        "{thin}"
    );
}

#[test]
fn words_of_charts_that_do_not_fit() {
    let chart = |chart: &str| {
        heseb::render(
            &format!(
                r#"{{ "heseb": 1, "sheets": [{{ "name": "S", "rows": [["a", 1, 2], ["b", 2, 3]], "charts": [{chart}] }}] }}"#
            ),
            &Limits::default(),
        )
    };
    // The columns beside stacked lines are not stacked.
    let done = chart(
        r#"{ "type": "line", "stacked": true, "series": [{ "values": "B1:B2" }, { "type": "column", "values": "C1:C2", "labels": { "value": true, "position": "outside-end" } }] }"#,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    assert!(done.warnings.is_empty(), "{:?}", done.warnings);
    let done = chart(
        r#"{ "type": "bubble", "smooth": true, "series": [{ "categories": "A1:A2", "values": "B1:B2", "sizes": "C1:C2", "line_width": 2, "markers": true }] }"#,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let said: Vec<&str> = done.warnings.iter().map(|w| w.message.as_str()).collect();
    for word in ["line_width", "smooth", "markers"] {
        assert!(said.iter().any(|w| w.contains(word)), "{word}: {said:?}");
    }
    let long = chart(&format!(
        r#"{{ "type": "column", "data": "A1:C2", "alt": "{}" }}"#,
        "x".repeat(256)
    ));
    assert!(long.is_err_and(|e| e.to_string().contains("up to 255 characters")));
}

/// The cells of a block of a planned sheet as texts, row by row.
fn block(plan: &heseb::Plan, sheet: usize, at: &str) -> Vec<String> {
    use heseb::build::Content;
    let r = heseb::addr::Range::parse(at).expect("a range");
    (r.r1..=r.r2)
        .map(|row| {
            let cells = (r.c1..=r.c2).map(|col| {
                match plan.sheets[sheet]
                    .cells
                    .get(&(row, col))
                    .map(|c| &c.content)
                {
                    None | Some(Content::Blank) => String::new(),
                    Some(Content::Number(n)) => n.to_string(),
                    Some(Content::Text(t)) => t.clone(),
                    Some(Content::Error(e)) => e.as_str().to_owned(),
                    Some(Content::Formula(f)) => match &f.result {
                        Some(heseb::formula::Value::Num(n)) => n.to_string(),
                        Some(heseb::formula::Value::Text(t)) => t.to_string(),
                        other => format!("{other:?}"),
                    },
                    Some(other) => format!("{other:?}"),
                }
            });
            cells.collect::<Vec<_>>().join("|")
        })
        .collect()
}

#[test]
fn pivot_tables_hold_their_numbers() {
    let book = |pivot: &str, more: &str| {
        let json = format!(
            r##"{{ "heseb": 1, {more} "sheets": [
              {{ "name": "Data", "rows": [["Region", "Item", "Month", "Volume"],
                ["North", "Pen", 2, 10], ["south", "Pen", 10, 20], ["NORTH", "Ink", 2, {{ "formula": "=2+3" }}],
                ["East", "Ink", 10, null], [null, "Ink", 2, "none"]] }},
              {{ "name": "P", "pivots": [{{ "source": "Data!A1:D6", {pivot} }}] }}] }}"##
        );
        heseb::plan(&json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"))
    };
    let p = book(
        r#""rows": ["Region"], "values": ["Volume", { "field": "Volume", "function": "count" }]"#,
        "",
    );
    assert_eq!(
        block(&p, 1, "A1:D7"),
        [
            // Several values have a line of their own above, as in Excel.
            "|Values||",
            "Row Labels|Sum of Volume|Count of Volume|",
            // Nothing to add up, and a text that is none.
            "East|||",
            "North|15|2|",
            "south|20|1|",
            "(blank)|0|1|",
            "Grand Total|35|4|",
        ]
    );
    // Numbers in order as numbers; totals switched off.
    let p = book(
        r#""rows": ["Month"], "columns": ["Item"], "values": ["Volume"], "row_totals": false, "column_totals": false, "layout": "tabular""#,
        r#""lang": "de","#,
    );
    assert_eq!(
        block(&p, 1, "A1:D5"),
        [
            "Summe von Volume|Item||",
            "|Ink|Pen|",
            "2|5|10|",
            "10||20|",
            "|||",
        ]
        .map(|l| if l.starts_with("|Ink") {
            "Month|Ink|Pen|"
        } else {
            l
        })
    );
    // Nothing down the side.
    let p = book(
        r#""columns": ["Item"], "values": [{ "field": "Volume", "name": "Total" }]"#,
        "",
    );
    assert_eq!(
        block(&p, 1, "A1:E3"),
        [
            "|Column Labels|||",
            "|Ink|Pen|Grand Total|",
            "Total|5|30|35|"
        ]
    );
    let p = book(
        r#""values": [{ "field": "Volume", "function": "max" }, { "field": "Volume", "function": "min" }, { "field": "Volume", "function": "stdevp" }, { "field": "Volume", "function": "product" }], "at": "C2", "filters": ["Item"]"#,
        "",
    );
    let got = block(&p, 1, "C2:G6");
    assert_eq!(got[0], "Item|(All)|||");
    assert_eq!(got[2], "Values||||");
    assert_eq!(
        got[3],
        "Max of Volume|Min of Volume|StdDevp of Volume|Product of Volume|"
    );
    assert!(
        got[4].starts_with("20|5|6.2360956") && got[4].ends_with("|1000|"),
        "{got:?}"
    );
    // Too few numbers for a spread, and an error in the source.
    let p = book(
        r#""rows": ["Item"], "values": [{ "field": "Volume", "function": "var" }]"#,
        "",
    );
    assert_eq!(block(&p, 1, "A2:B2"), ["Ink|#DIV/0!"]);
}

#[test]
fn what_reads_a_pivot_table_has_a_result() {
    let json = r#"{ "heseb": 1, "sheets": [
        { "name": "Data", "rows": [["k", "v"], ["a", 1], ["b", 2]] },
        { "name": "P", "pivots": [{ "source": "Data!A1:B3", "rows": ["k"], "values": ["v"] }],
          "cells": { "H1": { "formula": "=SUM(B1:B4)" }, "H2": { "formula": "=H1+1" }, "H3": { "formula": "=SUM(Data!B2:B3)" } } }] }"#;
    let p = heseb::plan(json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    let result = |row: u32| match &p.sheets[1].cells[&(row, 7)].content {
        heseb::build::Content::Formula(f) => f.result.clone(),
        other => panic!("{other:?}"),
    };
    let number = |n: f64| Some(heseb::formula::Value::Num(n));
    assert_eq!((result(0), result(1)), (number(6.0), number(7.0)));
    assert_eq!(result(2), number(3.0));
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    // A source that is not known leaves the table to Excel.
    let json = json.replace(r#"["b", 2]"#, r#"["b", { "formula": "=P!B2" }]"#);
    let p = heseb::plan(&json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(block(&p, 1, "A1:B2"), ["|", "|"]);
    assert!(
        p.warnings
            .iter()
            .any(|w| w.message.contains("empty until Excel")),
        "{:?}",
        p.warnings
    );
}

#[test]
fn pivot_tables_and_what_filters_see_of_them() {
    // A filter asks for what formulas read in a pivot table.
    let json = r#"{ "heseb": 1, "sheets": [
        { "name": "Data", "rows": [["k", "v"], ["a", 1], ["b", 2]] },
        { "name": "P", "pivots": [{ "source": "Data!A1:B3", "rows": ["k"], "values": ["v"] }] },
        { "name": "T", "tables": [{ "name": "Seen", "columns": [{ "name": "x" }, { "name": "y" }],
            "filter": { "y": { "when": ">", "value": 0 } },
            "rows": [["a", { "formula": "=P!B2" }], ["b", { "formula": "=P!B3+1" }], ["c", 5], ["d", 0]] }],
          "cells": { "E1": { "formula": "=SUBTOTAL(109,B2:B5)" }, "E2": { "formula": "=SUBTOTAL(109,B4:B5)" } } }] }"#;
    let p = render(json);
    let sheet = &p["xl/worksheets/sheet3.xml"];
    assert_eq!(hidden_rows(sheet, 6), [5]);
    for (at, v) in [("B2", 1), ("B3", 3), ("E1", 9), ("E2", 5)] {
        assert!(cell(sheet, at).contains(&format!("<v>{v}</v>")), "{at}");
    }
    // Nor is a row taken away for a result nobody knows.
    let json = json.replace(r#"["b", 2]"#, r#"["b", { "formula": "=P!B2" }]"#);
    let p = render(&json);
    let sheet = &p["xl/worksheets/sheet3.xml"];
    assert_eq!(hidden_rows(sheet, 6), [5]);
    for at in ["B2", "B3", "E1"] {
        let c = cell(sheet, at);
        assert!(c.contains("<f>") && !c.contains("<v>"), "{c}");
        assert!(!c.contains(" t="), "{c}");
    }
}

#[test]
fn headings_of_pivot_tables_that_are_taken() {
    let book = |head: &str, lang: &str| {
        format!(
            r#"{{ "heseb": 1, "lang": "{lang}", "sheets": [
            {{ "name": "Data", "rows": [["k", "v", "{head}"], ["a", 1, 1], ["b", 2, 1]] }},
            {{ "name": "P", "pivots": [{{ "source": "Data!A1:C3", "rows": ["k"], "values": ["v"] }}] }}] }}"#
        )
    };
    for (head, lang) in [("sum of v", "en"), ("Summe von v", "de")] {
        let p = render(&book(head, lang));
        let t = &p["xl/pivotTables/pivotTable1.xml"];
        let want = if lang == "de" {
            "Summe von v2"
        } else {
            "Sum of v2"
        };
        assert!(t.contains(&format!("name=\"{want}\"")), "{t}");
    }
    // With its own words the heading can become too long.
    let json = book("x", "en").replace("\"v\"", &format!("\"{}\"", "v".repeat(250)));
    let e = heseb::plan(&json, &Limits::default()).map(|_| ());
    assert!(e.is_err_and(|e| e.to_string().contains("longer than 255")));
}

#[test]
fn pivot_tables_sum_up_each_other() {
    let json = |source: &str| {
        format!(
            r#"{{ "heseb": 1, "sheets": [
            {{ "name": "Data", "rows": [["k", "v"], ["a", 1], ["b", 2]] }},
            {{ "name": "P", "cells": {{ "A20": "k", "B20": "v", "A21": "a", "B21": 2 }},
               "pivots": [{{ "source": "Data!A1:B3", "rows": ["k"], "layout": "tabular",
                            "values": [{{ "field": "v", "name": "sum" }}] }}] }},
            {{ "name": "Q", "pivots": [{{ "source": "{source}", "rows": ["k"], "values": ["v"] }}] }}] }}"#
        )
    };
    let problem = |source: &str| match heseb::plan(&json(source), &Limits::default()) {
        Ok(_) => String::new(),
        Err(e) => e.to_string(),
    };
    assert_eq!(problem("P!A20:B21"), "");
    let p = problem("P!A2:B5");
    assert!(p.contains("has no column \"k\""), "{p}");
    let json = json("P!A1:B3").replace(r#""source": "P!A1:B3", "rows": ["k"], "values": ["v"]"#,
        r#""name": "Over", "source": "P!A1:B3", "rows": ["k"], "values": [{ "field": "sum", "function": "max" }]"#);
    let p = heseb::plan(&json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        block(&p, 2, "A1:B4"),
        ["Row Labels|Max of sum", "a|1", "b|2", "Grand Total|2"]
    );
    // Where the first is not worked out, nobody knows what to sum up.
    let json = json.replace(r#"["b", 2]"#, r#"["b", { "formula": "=Q!B2" }]"#);
    let e = heseb::plan(&json, &Limits::default()).map(|_| ());
    let e = e.expect_err("a circle").to_string();
    assert!(e.contains("whose numbers are not known here"), "{e}");
}

#[test]
fn very_long_labels_of_pivot_tables() {
    let long = "x".repeat(32_767);
    let json = format!(
        r#"{{ "heseb": 1, "sheets": [
        {{ "name": "Data", "rows": [["k", "l", "v"], ["{long}", "a", 1], ["{long}", "b", 2]] }},
        {{ "name": "P", "pivots": [{{ "source": "Data!A1:C3", "rows": ["k", "l"], "values": ["v"], "layout": "tabular" }}] }}] }}"#
    );
    render(&json);
}

#[test]
fn results_that_look_like_other_values() {
    let p = render(
        r##"{ "heseb": 1, "sheets": [{ "name": "S", "cells": {
        "A1": { "formula": "=\"in\"&\"f\"" }, "A2": { "formula": "=\"TRUE\"&\"\"" },
        "A3": { "formula": "=\"5\"&\"\"" }, "A4": { "formula": "=\"#N/A\"&\"\"" },
        "A5": { "formula": "=\"􏿽\"&\"\"" }, "A6": { "formula": "=2+3" } } }] }"##,
    );
    let sheet = &p["xl/worksheets/sheet1.xml"];
    for (at, want) in [
        ("A1", "inf"),
        ("A2", "TRUE"),
        ("A3", "5"),
        ("A4", "#N/A"),
        ("A5", "\u{10FFFD}"),
    ] {
        let c = cell(sheet, at);
        assert!(
            c.contains(" t=\"str\"") && c.contains(&format!("<v>{want}</v>")),
            "{c}"
        );
    }
    assert!(!cell(sheet, "A6").contains(" t="));
}

#[test]
fn pivot_tables_describe_their_lines() {
    let book = |pivots: &str| {
        render(&format!(
            r#"{{ "heseb": 1, "sheets": [
            {{ "name": "P", "pivots": [{pivots}] }},
            {{ "name": "Data", "rows": [["Land","Ort","Jahr","Netto","Tag"],
              ["DE","Bonn",2025,10,{{ "date": "2026-01-05" }}],["DE","Bonn",2026,20,{{ "date": "2026-01-03" }}],
              ["DE","K\"öln",2025,30,null],["AT","Wien",2025,5,{{ "date": "2026-01-05" }}],["AT",null,2026,7,null]] }}] }}"#
        ))
    };
    let p = book(
        r#"{ "source": "Data!A1:E6", "at": "A1", "rows": ["Land", "Ort"], "columns": ["Jahr"], "filters": ["Tag"],
             "values": ["Netto", { "field": "Netto", "function": "count" }] },
           { "source": "Data!A1:E6", "at": "A40", "rows": ["Land", "Ort"], "values": ["Netto"], "layout": "tabular" },
           { "source": "Data!A1:E6", "at": "A80", "columns": ["Land", "Ort"], "values": ["Netto", { "field": "Netto", "function": "max" }] }"#,
    );
    // One source for all three, with its labels as they were found.
    assert!(!p.contains_key("xl/pivotCache/pivotCacheDefinition2.xml"));
    let source = &p["xl/pivotCache/pivotCacheDefinition1.xml"];
    for want in [
        r#"<cacheField name="Land" numFmtId="0"><sharedItems count="2"><s v="DE"/><s v="AT"/></sharedItems>"#,
        r#"<sharedItems containsBlank="1" count="4"><s v="Bonn"/><s v="K&quot;öln"/><s v="Wien"/><m/></sharedItems>"#,
        r#"<sharedItems containsSemiMixedTypes="0" containsString="0" containsNumber="1" containsInteger="1" minValue="2025" maxValue="2026" count="2"><n v="2025"/><n v="2026"/></sharedItems>"#,
        r#"<cacheField name="Netto" numFmtId="0"><sharedItems/>"#,
        r#"<cacheField name="Tag" numFmtId="14"><sharedItems containsNonDate="0" containsDate="1" containsString="0" containsBlank="1" minDate="2026-01-03T00:00:00" maxDate="2026-01-06T00:00:00" count="3"><d v="2026-01-05T00:00:00"/><d v="2026-01-03T00:00:00"/><m/></sharedItems>"#,
    ] {
        assert!(source.contains(want), "{want}: {source}");
    }
    let t = &p["xl/pivotTables/pivotTable1.xml"];
    for want in [
        // AT before DE, as shown.
        r#"<items count="3"><item x="1"/><item x="0"/><item t="default"/></items>"#,
        r#"<items count="4"><item x="1"/><item x="0"/><item x="2"/><item t="default"/></items>"#,
        r#"<rowItems count="7"><i><x/></i><i r="1"><x v="2"/></i><i r="1"><x v="3"/></i><i><x v="1"/></i><i r="1"><x/></i><i r="1"><x v="1"/></i><i t="grand"><x/></i></rowItems>"#,
        r#"<colItems count="6"><i><x/><x/></i><i r="1" i="1"><x v="1"/></i><i><x v="1"/><x/></i><i r="1" i="1"><x v="1"/></i><i t="grand"><x/></i><i t="grand" i="1"><x/></i></colItems>"#,
    ] {
        assert!(t.contains(want), "{want}: {t}");
    }
    let t = &p["xl/pivotTables/pivotTable2.xml"];
    assert!(
        t.contains(r#"<rowItems count="7"><i><x/><x v="2"/></i><i r="1"><x v="3"/></i><i t="default"><x/></i><i><x v="1"/><x/></i><i r="1"><x v="1"/></i><i t="default"><x v="1"/></i><i t="grand"><x/></i></rowItems>"#),
        "{t}"
    );
    let t = &p["xl/pivotTables/pivotTable3.xml"];
    assert!(
        t.contains(r#"<colItems count="14"><i><x/><x v="2"/><x/></i><i r="2" i="1"><x v="1"/></i><i r="1"><x v="3"/><x/></i><i r="2" i="1"><x v="1"/></i><i t="default"><x/></i><i t="default" i="1"><x/></i>"#),
        "{t}"
    );
}

#[test]
fn empty_texts_and_new_errors_as_results() {
    let p = render(
        r#"{ "heseb": 1, "sheets": [{ "name": "S", "rows": [
        [{ "formula": "=IF(TRUE,\"\",\"x\")" }, { "formula": "=A1&\"\"" }, { "formula": "=FILTER(E1:E2,E1:E2>5)" }, { "formula": "=\"\u{10FFFD}1\"" }, 1],
        [{ "formula": "=1/0" }, null, null, { "formula": "=\"7\"" }, 2],
        [{ "formula": "=E1:E3/{1;0;1}" }]
    ] }] }"#
            .replace("\\u{10FFFD}", "\u{10FFFD}")
            .as_str(),
    );
    let s = &p["xl/worksheets/sheet1.xml"];
    for at in ["A1", "B1"] {
        let c = cell(s, at);
        assert!(c.contains(" t=\"str\"") && c.contains("<v></v>"), "{c}");
    }
    // What is newer than the form of the file is stored as Excel does it.
    for (at, v) in [("C1", "#VALUE!"), ("A2", "#DIV/0!")] {
        let c = cell(s, at);
        assert!(
            c.contains(" t=\"e\"") && c.contains(&format!("<v>{v}</v>")),
            "{c}"
        );
    }
    let c = cell(s, "D1");
    assert!(c.contains("<v>\u{10FFFD}1</v>"), "{c}");
    assert!(cell(s, "D2").contains(" t=\"str\""));
    // A cell another one fills with an error has no formula of its own.
    let c = cell(s, "A4");
    assert!(c.contains(" t=\"e\"><v>#DIV/0!</v>"), "{c}");
    assert!(!s.contains(" t=\"str\"><v>\u{10FFFD}"), "{s}");
}

#[test]
fn formulas_that_reach_a_pivot_table_in_other_ways() {
    let result = |f: &str| {
        let json = format!(
            r#"{{ "heseb": 1, "names": {{ "Far": "=OFFSET(T!$A$1,0,0)" }}, "sheets": [
            {{ "name": "Data", "rows": [["k", "v"], ["a", 1], ["b", 2]] }},
            {{ "name": "P", "pivots": [{{ "source": "Data!A1:B3", "rows": ["k"], "values": ["v"] }}] }},
            {{ "name": "T", "rows": [[{{ "formula": {f:?} }}]] }}] }}"#
        );
        let p = heseb::plan(&json, &Limits::default()).unwrap_or_else(|e| panic!("{f}: {e}"));
        match &p.sheets[2].cells[&(0, 0)].content {
            heseb::build::Content::Formula(f) => f.result.clone(),
            other => panic!("{other:?}"),
        }
    };
    for (f, v) in [
        ("=INDIRECT(\"P!B2\")", 1.0),
        ("=SUM(OFFSET(P!A1,1,0,3,2))", 6.0),
        ("=SUMIF(P!A1:A4,\"b\",P!B1)", 2.0),
        ("=SUM(INDEX(P!A1:B3,1,1):P!B3)", 3.0),
        ("=ROW(INDIRECT(\"A\"&P!B2))", 1.0),
        ("=SUMIF(Data!A1:A3,\"b\",Data!B1:B3)", 2.0),
        ("=ROW(Data!B3)", 3.0),
        ("=ROWS(Data!A1:A3)+SUM(Data!B2:B3)", 6.0),
    ] {
        assert_eq!(result(f), Some(heseb::formula::Value::Num(v)), "{f}");
    }
}

#[test]
fn pivot_tables_over_rows_a_filter_hides() {
    // Before the filter there is one label, after it there are four.
    let json = |more: &str| {
        format!(
            r##"{{ "heseb": 1, "sheets": [
            {{ "name": "Data", "rows": [["n", "k", "v"],
                [1, {{ "formula": "=IF(SUBTOTAL(103,A2)=1,\"seen\",\"no \"&ROW())" }}, 10],
                [2, {{ "formula": "=IF(SUBTOTAL(103,A3)=1,\"seen\",\"no \"&ROW())" }}, 20],
                [3, {{ "formula": "=IF(SUBTOTAL(103,A4)=1,\"seen\",\"no \"&ROW())" }}, 30],
                [4, {{ "formula": "=IF(SUBTOTAL(103,A5)=1,\"seen\",\"no \"&ROW())" }}, 40]],
              "filter": {{ "range": "A1:C5", "columns": {{ "n": {{ "when": "=", "value": 4 }} }} }} }},
            {{ "name": "P", "pivots": [{{ "source": "Data!A1:C5", "rows": ["k"], "values": ["v"] }}] {more} }}] }}"##
        )
    };
    let p = heseb::plan(&json(""), &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    assert_eq!(
        block(&p, 1, "A2:B6"),
        [
            "no 2|10",
            "no 3|20",
            "no 4|30",
            "seen|40",
            "Grand Total|100"
        ]
    );
    let e = heseb::plan(
        &json(r#", "cells": { "A6": "in the way" }"#),
        &Limits::default(),
    );
    let e = e.map(|_| ()).expect_err("no room").to_string();
    assert!(e.contains("would run into the cell A6"), "{e}");
}

#[test]
fn comments_nobody_sees() {
    let json = r#"{ "heseb": 1, "sheets": [{ "name": "S", "merge": ["A1:B2"],
        "cells": { "A1": "x", "B2": { "comment": { "comment": "hidden", "date": "9999-12-31T23:59:59.9Z" } } } }] }"#;
    let r = heseb::render(json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    assert!(
        r.warnings
            .iter()
            .any(|w| w.message.contains("the cell B2 lies inside")),
        "{:?}",
        r.warnings
    );
    let p = parts(&r.xlsx);
    let c = p
        .iter()
        .find(|p| p.0.starts_with("xl/threadedComments/"))
        .expect("comments");
    assert!(c.1.contains("dT=\"9999-12-31T23:59:59.00\""), "{}", c.1);
}

#[test]
fn dates_at_the_edges_as_labels_of_pivot_tables() {
    let shared = |rows: &str| {
        let json = format!(
            r#"{{ "heseb": 1, "sheets": [{{ "name": "Data", "rows": [["d", "v"], {rows}] }},
            {{ "name": "P", "pivots": [{{ "source": "Data!A1:B3", "rows": ["d"], "values": ["v"] }}] }}] }}"#
        );
        let p = render(&json);
        let c = &p["xl/pivotCache/pivotCacheDefinition1.xml"];
        let from = c.find("<sharedItems").expect("labels");
        c[from..from + c[from..].find("</sharedItems>").expect("an end")].to_owned()
    };
    let s = shared(r#"[{ "date": "2026-01-31" }, 1], [{ "date": "9999-12-31" }, 2]"#);
    assert!(s.contains("maxDate=\"9999-12-31T00:00:00\""), "{s}");
    // Rounded up, the moment is on the next day.
    let day = |n: &str| format!(r#"{{ "value": {n}, "format": "yyyy-mm-dd" }}"#);
    let s = shared(&format!(
        "[{}, 1], [{}, 2]",
        day("46053.9999999"),
        day("46000")
    ));
    assert!(s.contains("<d v=\"2026-02-01T00:00:00\"/>"), "{s}");
    // Two in the same second are told apart as numbers.
    let s = shared(&format!(
        "[{}, 1], [{}, 2]",
        day("46053.000001"),
        day("46053")
    ));
    assert!(!s.contains("<d ") && s.contains("<n v=\"46053\"/>"), "{s}");
}

#[test]
fn error_values_stand_alone() {
    let p =
        render(r##"{ "heseb": 1, "sheets": [{ "name": "S", "rows": [[{ "error": "#N/A" }]] }] }"##);
    let c = cell(&p["xl/worksheets/sheet1.xml"], "A1");
    assert!(c.contains(" t=\"e\"><v>#N/A</v>"), "{c}");
    let json =
        r##"{ "heseb": 1, "sheets": [{ "name": "S", "rows": [[{ "error": "#SPILL!" }]] }] }"##;
    let e = heseb::plan(json, &Limits::default()).map(|_| ());
    assert!(e.is_err_and(|e| e.to_string().contains("is not an error value")));
}

#[test]
fn a_cell_can_be_plain_in_a_row_or_column_with_a_look() {
    let json = |more: &str| {
        format!(
            r#"{{ "heseb": 1, "sheets": [{{ "name": "S", "columns": {{ "A": {{ "bold": true }} }},
            "cells": {{ "A1": {{ "value": 1, "bold": false }}, "A2": 2, "B1": {{ "value": 1, "bold": false }},
            "C1": {{ "rich": [{{ "text": "b", "bold": true }}] }}, "C2": 5 {more} }} }}] }}"#
        )
    };
    // The same in a small sheet and in a large one.
    for more in ["", r#", "F1:Z1000": 7"#] {
        let parts = render(&json(more));
        let sheet = &parts["xl/worksheets/sheet1.xml"];
        let fonts: Vec<&str> = parts["xl/styles.xml"].split("<font>").skip(1).collect();
        let looks = parts["xl/styles.xml"]
            .split("<cellXfs")
            .nth(1)
            .expect("looks");
        let looks: Vec<&str> = looks.split("<xf ").skip(1).collect();
        let bold = |at: &str| {
            let c = cell(sheet, at);
            let s = c
                .split_once(" s=\"")
                .map_or("0", |s| s.1.split_once('"').unwrap().0);
            let font = looks[s.parse::<usize>().unwrap()]
                .split_once("fontId=\"")
                .unwrap()
                .1;
            let font = font.split_once('"').unwrap().0;
            fonts[font.parse::<usize>().unwrap()].contains("<b/>")
        };
        for (at, want) in [
            ("A1", false),
            ("A2", true),
            ("B1", false),
            ("C1", true),
            ("C2", false),
        ] {
            assert_eq!(bold(at), want, "{at} {more}");
        }
    }
}

#[test]
fn merged_cells_stand_in_the_way_of_a_spill() {
    for (merge, value) in [("A4:C4", "#SPILL!"), ("D2:E9", "21")] {
        let json = format!(
            r#"{{ "heseb": 1, "sheets": [{{ "name": "S", "cells": {{ "B2": {{ "formula": "=SEQUENCE(3,2)" }}, "H1": {{ "formula": "=SUM(B2:C4)" }} }}, "merge": ["{merge}"] }}] }}"#
        );
        let plan = heseb::plan(&json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
        let sum = &plan.sheets[0].cells[&(0, 7)].content;
        assert!(
            format!("{sum:?}").contains(if value == "21" { "21" } else { "Spill" }),
            "{sum:?}"
        );
        assert_eq!(
            plan.warnings.is_empty(),
            value == "21",
            "{:?}",
            plan.warnings
        );
    }
}

#[test]
fn looks_of_rows_and_columns_meet_in_empty_cells() {
    let json = r##"{ "heseb": 1, "sheets": [{ "name": "S", "columns": { "A:C": { "fill": "#ffff00" } }, "rows": [{ "bold": true, "cells": ["x"] }, ["y"]] }] }"##;
    let parts = render(json);
    let sheet = &parts["xl/worksheets/sheet1.xml"];
    let look = |at: &str| {
        cell(sheet, at)
            .split_once(" s=\"")
            .map(|s| s.1.split_once('"').unwrap().0.to_owned())
    };
    assert!(look("A1").is_some());
    assert_eq!(look("A1"), look("B1"));
    assert_eq!(look("A1"), look("C1"));
    assert!(!sheet.contains("r=\"B2\""));
}

#[test]
fn many_looks_of_rows_and_columns_are_no_mistake() {
    let columns: Vec<String> = (0..64)
        .map(|i| format!(r##"{{ "color": "#0000{i:02x}" }}"##))
        .collect();
    let rows: Vec<String> = (0..64)
        .map(|i| format!(r##"{{ "fill": "#00{i:02x}00", "cells": [] }}"##))
        .collect();
    let json = format!(
        r#"{{ "heseb": 1, "sheets": [{{ "name": "S", "columns": [{}], "rows": [{}] }}] }}"#,
        columns.join(","),
        rows.join(",")
    );
    let plan = heseb::plan(&json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(plan.warnings.len(), 1, "{:?}", plan.warnings);
}

#[test]
fn looks_that_fit_meet() {
    let columns: Vec<String> = (0..45)
        .map(|i| format!(r##"{{ "color": "#0000{i:02x}" }}"##))
        .collect();
    let rows: Vec<String> = (0..50)
        .map(|i| format!(r##"{{ "fill": "#00{i:02x}00", "cells": [] }}"##))
        .collect();
    let json = format!(
        r#"{{ "heseb": 1, "sheets": [{{ "name": "S", "columns": [{}], "rows": [{}] }}] }}"#,
        columns.join(","),
        rows.join(",")
    );
    let plan = heseb::plan(&json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
    assert_eq!(plan.sheets[0].cells.iter().count(), 45 * 50);
}

#[test]
fn names_may_use_each_other_in_any_order() {
    let p = render(
        r#"{ "heseb": 1,
            "names": { "Alpha": "=Zeta*2", "Zeta": "=21", "Fact": "=LAMBDA(n,IF(n<2,1,n*Fact(n-1)))" },
            "sheets": [{ "name": "S", "rows": [[{ "formula": "=Alpha" }, { "formula": "=Fact(5)" }]] }] }"#,
    );
    let s = &p["xl/worksheets/sheet1.xml"];
    assert!(cell(s, "A1").contains("<v>42</v>"), "{s}");
    assert!(cell(s, "B1").contains("<v>120</v>"), "{s}");
    for names in [
        r#""One": "=Two+1", "Two": "=One+1""#,
        r#""One": "=One+1""#,
        r#""One": "=LAMBDA(x,x)(One)""#,
    ] {
        let json = format!(
            r#"{{ "heseb": 1, "names": {{ {names} }}, "sheets": [{{ "name": "S", "rows": [[1]] }}] }}"#
        );
        let Err(e) = heseb::render(&json, &Limits::default()) else {
            panic!("{names}");
        };
        let got = e.to_string();
        assert_eq!(got.matches("refers to itself").count(), 1, "{got}");
    }
}

#[test]
fn slicers_of_tables() {
    use serde_json::json;
    let table = |name: &str, at: &str| {
        json!({ "name": name, "at": at, "columns": ["Region & Co", "Net"],
            "rows": [["East", 1], ["West", 2]],
            "filter": { "Region & Co": { "only": ["East"] } } })
    };
    let doc = json!({ "heseb": 1, "sheets": [
        { "name": "A", "tables": [table("Tab_1", "A1")] },
        { "name": "B", "tables": [table("Tab_2", "A1"), table("Tab_3", "D1")],
          "conditional": [{ "range": "B2:B3", "bar": "accent1" }],
          "shapes": [{ "shape": "ellipse", "at": "H1" }],
          "slicers": [
            { "table": "Tab_3", "column": "net", "at": "H1", "style": "dark3", "buttons": 2, "title": false },
            { "table": "Tab_2", "column": "Region & Co", "at": "K1", "title": "Where?", "alt": "Choice" },
            { "table": "Tab_3", "column": "Region & Co", "at": "K16" }
        ] }
    ] });
    let file = heseb::render(&doc.to_string(), &heseb::Limits::default())
        .unwrap_or_else(|e| panic!("{e}"));
    let all = parts(&file.xlsx);
    let has = |part: &str, want: &str| {
        let xml = all.get(part).unwrap_or_else(|| panic!("no {part}"));
        assert!(xml.contains(want), "{want} in {part}: {xml}");
    };
    has(
        "xl/slicers/slicer1.xml",
        "name=\"Net\" cache=\"Slicer_Net\" showCaption=\"0\" columnCount=\"2\" style=\"SlicerStyleDark3\"",
    );
    has(
        "xl/slicers/slicer1.xml",
        "name=\"Region &amp; Co\" cache=\"Slicer_Region___Co\" caption=\"Where?\"",
    );
    has("xl/slicers/slicer1.xml", "name=\"Region &amp; Co 1\"");
    has(
        "xl/slicerCaches/slicerCache1.xml",
        "tableId=\"3\" column=\"2\"",
    );
    has(
        "xl/slicerCaches/slicerCache2.xml",
        "tableId=\"2\" column=\"1\"",
    );
    has(
        "xl/worksheets/_rels/sheet2.xml.rels",
        "relationships/slicer\" Target=\"../slicers/slicer1.xml\"",
    );
    has(
        "xl/workbook.xml",
        "<definedName name=\"Slicer_Net\">#N/A</definedName>",
    );
    has(
        "xl/workbook.xml",
        "</x15:slicerCaches></ext></extLst></workbook>",
    );
    has("[Content_Types].xml", "/xl/slicerCaches/slicerCache3.xml");
    let drawing = &all["xl/drawings/drawing1.xml"];
    assert_eq!(drawing.matches("<sle:slicer ").count(), 3, "{drawing}");
    assert_eq!(drawing.matches("<mc:Fallback>").count(), 3);
    assert!(drawing.contains("prst=\"ellipse\""));
    assert_eq!(drawing.matches("editAs=\"oneCell\"").count(), 3);
    // A name that looks like a code for a line break, and a title like one.
    let odd = json!({ "heseb": 1, "sheets": [{ "name": "S",
        "tables": [{ "name": "Tab_1", "at": "A1", "columns": ["a_x000a_½"], "rows": [[1]] }],
        "slicers": [{ "table": "Tab_1", "column": "a_x000a_½", "at": "D1", "title": "_x0041_" }] }] });
    let odd = heseb::render(&odd.to_string(), &heseb::Limits::default()).expect("written");
    let odd = parts(&odd.xlsx);
    let list = &odd["xl/slicers/slicer1.xml"];
    assert!(
        list.contains("name=\"a_X000a_½\" cache=\"Slicer_a_X000a__\" caption=\"_x005F_x0041_\""),
        "{list}"
    );
    let cache = &odd["xl/slicerCaches/slicerCache1.xml"];
    assert!(cache.contains("sourceName=\"a_x005F_x000a_½\""), "{cache}");
    // One list of extensions, also where others are there.
    let sheet = &all["xl/worksheets/sheet2.xml"];
    assert_eq!(
        sheet.matches("<extLst>").count(),
        sheet.matches("</extLst>").count()
    );
    assert!(
        sheet.ends_with("</x14:slicerList></ext></extLst></worksheet>"),
        "{sheet}"
    );
    // Such a file can be changed.
    let change = json!({ "heseb": 1, "tables": { "Tab_2": { "add": [["South", 3]] } } });
    heseb::edit::edit(&file.xlsx, &change.to_string(), &heseb::Limits::default())
        .unwrap_or_else(|e| panic!("{e}"));

    for (slicer, want) in [
        (
            json!({ "table": "Tab_9", "column": "Net" }),
            "no table named",
        ),
        (json!({ "table": "Tab_1", "column": "Nett" }), "no column"),
        (
            json!({ "table": "Tab_1", "column": "Net", "style": "light7" }),
            "not a look",
        ),
        (
            json!({ "table": "Tab_1", "column": "Net", "buttons": 0 }),
            "side by side",
        ),
        (
            json!({ "table": "Tab_1", "column": "Net", "button_height": 2 }),
            "pixels high",
        ),
        (
            json!({ "table": "Tab_1", "column": "Net", "title": "a\nb" }),
            "one line",
        ),
    ] {
        let mut doc = doc.clone();
        doc["sheets"][0]["slicers"] = json!([slicer]);
        let e = heseb::render(&doc.to_string(), &heseb::Limits::default())
            .expect_err(want)
            .to_string();
        assert!(e.contains(want), "{want}: {e}");
    }
}

fn pivot_doc() -> serde_json::Value {
    use serde_json::json;
    json!({ "heseb": 1, "sheets": [
        { "name": "P", "pivots": [
            { "name": "Net & more", "source": "Sales", "at": "A3", "rows": ["Region"], "filters": ["Year"],
              "filter": { "Region": { "only": ["north", null] }, "Year": { "only": [2026] } },
              "values": [{ "field": "Net", "name": "Sum" }] },
            { "source": "Sales", "at": "A20", "rows": ["Year"],
              "filter": { "region": { "only": [null, "North"] } },
              "values": [{ "field": "Net", "function": "count", "name": "Number" }] }
          ] },
        { "name": "S",
          "slicers": [
            { "pivot": ["PivotTable2", "net & MORE"], "column": "region", "at": "A1" },
            { "pivot": "Net & more", "column": "Net", "at": "E1" },
            { "pivot": ["Net & more", "PivotTable2"], "column": "Region", "at": "I1" }
          ],
          "rows": [[{ "formula": "GETPIVOTDATA(\"Sum\",P!A5)" },
                    { "formula": "GETPIVOTDATA(\"Number\",P!A20,\"Year\",2025)" },
                    { "formula": "IFERROR(GETPIVOTDATA(\"Sum\",P!A5,\"Region\",\"South\"),\"gone\")" }]] },
        { "name": "D", "tables": [{ "name": "Sales", "at": "A1", "columns": ["Region", "Year", "Net"],
            "rows": [["South", 2026, 1], ["North", 2025, 2], ["NORTH", 2026, 4], [null, 2026, 8], [null, 2025, 16]] }] }
    ] })
}

#[test]
fn slicers_of_pivot_tables() {
    let file = heseb::render(&pivot_doc().to_string(), &heseb::Limits::default())
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(file.warnings.is_empty(), "{:?}", file.warnings);
    let all = parts(&file.xlsx);
    let has = |part: &str, want: &str| {
        let xml = all.get(part).unwrap_or_else(|| panic!("no {part}"));
        assert!(xml.contains(want), "{want} in {part}: {xml}");
    };
    let table = "xl/pivotTables/pivotTable1.xml";
    has(table, "name=\"Net &amp; more\"");
    // North, South and the empty label, in the order of the source.
    has(
        table,
        "<items count=\"4\"><item x=\"1\"/><item h=\"1\" x=\"0\"/><item x=\"2\"/>",
    );
    has(
        table,
        "<pivotField multipleItemSelectionAllowed=\"1\" axis=\"axisPage\"",
    );
    // A field that is summed up and has a slicer has labels as well.
    has(
        table,
        "<pivotField dataField=\"1\" showAll=\"0\"><items count=\"6\">",
    );
    has(
        "xl/pivotTables/pivotTable2.xml",
        "<pivotField showAll=\"0\"><items count=\"4\"><item x=\"1\"/><item h=\"1\" x=\"0\"/><item x=\"2\"/><item t=\"default\"/></items></pivotField>",
    );
    // The two for the region remember it together.
    has(
        "xl/slicers/slicer1.xml",
        "name=\"Region\" cache=\"Slicer_Region\"",
    );
    has(
        "xl/slicers/slicer1.xml",
        "name=\"Region 1\" cache=\"Slicer_Region\"",
    );
    assert!(!all.contains_key("xl/slicerCaches/slicerCache3.xml"));
    has(
        "xl/slicerCaches/slicerCache1.xml",
        "sourceName=\"Region\"><pivotTables><pivotTable tabId=\"1\" name=\"Net &amp; more\"/><pivotTable tabId=\"1\" name=\"PivotTable2\"/></pivotTables><data><tabular pivotCacheId=\"1\"><items count=\"3\"><i x=\"1\" s=\"1\"/><i x=\"0\"/><i x=\"2\" s=\"1\"/></items></tabular></data>",
    );
    has(
        "xl/pivotCache/pivotCacheDefinition1.xml",
        "<x14:pivotCacheDefinition pivotCacheId=\"1\"/></ext></extLst></pivotCacheDefinition>",
    );
    has("xl/workbook.xml", "<pivotCache cacheId=\"1\"");
    // Excel has slicers since the version it counts as the fourth.
    for part in [
        table,
        "xl/pivotTables/pivotTable2.xml",
        "xl/pivotCache/pivotCacheDefinition1.xml",
    ] {
        has(part, "createdVersion=\"4\"");
    }
    has(
        "xl/workbook.xml",
        "{BBE1A952-AA13-448e-AADC-164F8A28A991}\"",
    );
    assert_eq!(
        all["xl/workbook.xml"]
            .matches(">#N/A</definedName>")
            .count(),
        2
    );
    has(
        "xl/worksheets/sheet2.xml",
        "{A8765BA9-456A-4dab-B4F3-ACF838C121DE}\"",
    );
    let drawing = &all["xl/drawings/drawing1.xml"];
    assert_eq!(drawing.matches("<mc:Choice Requires=\"a14\">").count(), 3);
    // What the cells show, without what is not chosen.
    let sheet = &all["xl/worksheets/sheet1.xml"];
    assert!(cell(sheet, "B3").contains("<v>2026</v>"), "{sheet}");
    assert!(cell(sheet, "B6").contains("<v>4</v>"));
    assert!(cell(sheet, "B7").contains("<v>8</v>"));
    assert!(cell(sheet, "B8").contains("<v>12</v>"));
    assert!(cell(sheet, "B21").contains("<v>2</v>"));
    assert!(cell(sheet, "B23").contains("<v>4</v>"));
    let asked = &all["xl/worksheets/sheet2.xml"];
    assert!(cell(asked, "A1").contains("<v>12</v>"), "{asked}");
    assert!(cell(asked, "B1").contains("<v>2</v>"));
    assert!(cell(asked, "C1").contains("<v>gone</v>"));
}

#[test]
fn what_is_wrong_with_slicers_of_pivot_tables() {
    use serde_json::json;
    let slicer = "/sheets/1/slicers/0";
    let first = "/sheets/0/pivots/0";
    for (place, value, want) in [
        (
            "/sheets/1/slicers/0/pivot",
            json!("Nett"),
            "no pivot table named",
        ),
        ("/sheets/1/slicers/0/pivot", json!([]), "one of the two"),
        (
            "/sheets/1/slicers/0/table",
            json!("Sales"),
            "one of the two",
        ),
        (
            "/sheets/1/slicers/0/column",
            json!("Regio"),
            "has no column \"Regio\"",
        ),
        (
            "/sheets/1/slicers/0/pivot",
            json!("PivotTable2"),
            "has another slicer",
        ),
        ("/sheets/0/pivots/0/filter", json!({}), "in different ways"),
        (
            "/sheets/0/pivots/1/source",
            json!("D!A1:C6"),
            "do not sum up the same cells",
        ),
        (
            "/sheets/0/pivots/0/name",
            json!("pivottable2"),
            "two pivot tables are named",
        ),
        ("/sheets/0/pivots/0/name", json!(" "), "1 to 255 characters"),
        (
            "/sheets/0/pivots/0/filter",
            json!({ "Regon": { "only": ["North"] } }),
            "no column \"Regon\"",
        ),
        (
            "/sheets/0/pivots/0/filter",
            json!({ "Region": { "only": ["Nort"] } }),
            "nothing like \"Nort\"",
        ),
        (
            "/sheets/0/pivots/0/filter",
            json!({ "Region": { "only": [] } }),
            "from 1 to",
        ),
        (
            "/sheets/0/pivots/0/filter",
            json!({ "Region": { "when": "=", "value": "nowhere" } }),
            "no label of",
        ),
        (
            "/sheets/0/pivots/0/filter",
            json!({ "Year": { "only": [null] } }),
            "holds no empty cell",
        ),
        (
            "/sheets/0/pivots/1/filter",
            json!({ "Net": { "only": [1] } }),
            "can be filtered",
        ),
    ] {
        let mut doc = pivot_doc();
        match doc.pointer_mut(place) {
            Some(old) => *old = value.clone(),
            None => doc.pointer_mut(slicer).expect(first)["table"] = value.clone(),
        }
        // The same cells are one source, however they are called.
        if want.contains("same cells") {
            *doc.pointer_mut(place).expect(place) = json!("D!A1:C5");
        }
        let e = heseb::render(&doc.to_string(), &heseb::Limits::default())
            .expect_err(want)
            .to_string();
        assert!(e.contains(want), "{want}: {e}");
    }
    // A combination no row has leaves an empty table.
    let mut doc = pivot_doc();
    doc["sheets"][0]["pivots"][0]["filter"] =
        json!({ "Region": { "only": ["South"] }, "Year": { "only": [2025] } });
    doc["sheets"][1] = json!({ "name": "S" });
    doc["sheets"][0]["pivots"][1]["filter"] = json!({});
    heseb::render(&doc.to_string(), &heseb::Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    // The labels have to be known.
    let mut doc = pivot_doc();
    doc["sheets"][2]["tables"][0]["rows"][0][0] =
        json!({ "formula": "WEBSERVICE(\"https://example.org\")" });
    let e = heseb::render(&doc.to_string(), &heseb::Limits::default())
        .expect_err("unknown")
        .to_string();
    assert!(e.contains("has to be worked out here"), "{e}");
}

/// A workbook with one pivot table over some rows of a label and a number.
fn filtered_pivot(rows: serde_json::Value, only: serde_json::Value) -> serde_json::Value {
    use serde_json::json;
    json!({ "heseb": 1, "sheets": [
        { "name": "P", "pivots": [{ "name": "P", "source": "Data", "at": "A3", "rows": ["L"], "filters": ["F"],
            "filter": { "L": { "only": only } }, "values": [{ "field": "N", "name": "Sum" }] }] },
        { "name": "Z", "rows": [[{ "formula": "GETPIVOTDATA(\"Sum\",P!A5)" }]] },
        { "name": "D", "tables": [{ "name": "Data", "at": "A1", "columns": [" L ", "N", "F"], "rows": rows }] }
    ] })
}

fn total(doc: &serde_json::Value) -> Result<String, String> {
    let file =
        heseb::render(&doc.to_string(), &heseb::Limits::default()).map_err(|e| e.to_string())?;
    let all = parts(&file.xlsx);
    let c = cell(&all["xl/worksheets/sheet2.xml"], "A1").to_owned();
    let v = c.split("<v>").nth(1).and_then(|r| r.split("</v>").next());
    Ok(v.unwrap_or("none").to_owned())
}

#[test]
fn filters_of_pivot_tables_find_their_labels() {
    use serde_json::json;
    let rows = json!([
        ["b", 1, 1], ["b ", 2, 1], ["  ", 4, 1], [null, 8, 1], [{ "formula": "0.1+0.2" }, 16, 1],
        [{ "value": 0.04, "format": "0%" }, 32, 1], [{ "date": "2026-03-01" }, 64, 2], [true, 128, 2], ["4%", 256, 2]
    ]);
    for (only, want) in [
        (json!(["b"]), "1"),
        (json!(["B "]), "2"),
        (json!(["  "]), "4"),
        (json!([""]), "8"),
        (json!([null, "b", null, "b"]), "9"),
        (json!([0.3]), "16"),
        (json!([0.04]), "32"),
        (json!(["4%"]), "288"),
        (json!([{ "date": "2026-03-01" }]), "64"),
        (json!([true]), "128"),
    ] {
        let got = total(&filtered_pivot(rows.clone(), only.clone()));
        assert_eq!(got.as_deref(), Ok(want), "{only}");
    }
}

/// Labels that come from another pivot table are known late.
#[test]
fn filters_of_pivot_tables_wait_for_the_results() {
    use serde_json::json;
    let late = |test: &str| json!([[{ "formula": format!("IF({test}>5,\"big\",\"small\")") }, 1, 1], ["small", 2, 1]]);
    let first = json!({ "name": "First", "tables": [{ "name": "Sub", "at": "H1", "columns": ["K", "V"],
            "rows": [["a", 1], ["b", 9]], "filter": { "K": { "only": ["a"] } } }],
        "pivots": [{ "name": "First", "source": "Sub", "rows": ["K"], "values": [{ "field": "V", "name": "Sum V" }] }] });
    let asked = "GETPIVOTDATA(\"Sum V\",First!A1)";
    for (test, only, want) in [
        (asked, json!(["big", "small"]), Ok("3")),
        (asked, json!(["big"]), Ok("1")),
        // Filters hide rows, and the subtotal with them.
        ("SUBTOTAL(109,First!I2:I3)", json!(["small"]), Ok("3")),
        (
            "SUBTOTAL(109,First!I2:I3)",
            json!(["big"]),
            Err("nothing like"),
        ),
    ] {
        let mut doc = filtered_pivot(late(test), only.clone());
        doc["sheets"]
            .as_array_mut()
            .expect("sheets")
            .push(first.clone());
        match (total(&doc), want) {
            (Ok(got), Ok(want)) => assert_eq!(got, want, "{test} {only}"),
            (Err(got), Err(want)) => assert!(got.contains(want), "{got}"),
            (got, _) => panic!("{test} {only}: {got:?}"),
        }
    }
}

/// Where the filters leave nothing there are no lines, and no list of them.
#[test]
fn pivot_tables_with_nothing_left() {
    use serde_json::json;
    for layout in ["compact", "outline", "tabular"] {
        for totals in [true, false] {
            let mut doc = pivot_doc();
            let p = &mut doc["sheets"][0]["pivots"][0];
            p["rows"] = json!(["Region"]);
            p["columns"] = json!(["Year"]);
            p["filters"] = json!([]);
            p["layout"] = json!(layout);
            p["row_totals"] = json!(totals);
            p["column_totals"] = json!(totals);
            p["filter"] = json!({ "Region": { "only": ["South"] }, "Year": { "only": [2025] } });
            doc["sheets"][1] = json!({ "name": "S" });
            doc["sheets"][0]["pivots"][1]["filter"] = json!({});
            let file = heseb::render(&doc.to_string(), &heseb::Limits::default())
                .unwrap_or_else(|e| panic!("{e}"));
            let xml = &parts(&file.xlsx)["xl/pivotTables/pivotTable1.xml"];
            assert!(!xml.contains("Items count=\"0\""), "{xml}");
            assert_eq!(xml.contains("<rowItems "), totals, "{xml}");
        }
    }
}

/// Any shade of a colour of the theme stays a colour of the theme, wherever
/// colours stand.
#[test]
fn any_shade_of_the_theme() {
    let p = render(
        r##"{ "heseb": 1, "sheets": [{ "name": "S", "tab_color": { "base": "accent3", "lighter": 0.3 },
          "rows": [
            [{ "value": "a", "fill": { "base": "accent1", "lighter": 0.33 }, "color": { "base": "accent1", "darker": 0.7 } }, 1],
            ["rgb=\"FF5A3C17\"", 2], [{ "value": "own", "fill": "#5a3c17" }, 3]
          ],
          "conditional": [{ "range": "B1:B3", "scale": [{ "base": "accent2", "lighter": 0.9 }, "accent2"] }],
          "charts": [{ "type": "column", "at": "D2", "series": [{ "name": "n", "values": "B1:B3", "color": { "base": "accent1", "lighter": 0.1 } }] }]
        }] }"##,
    );
    let sheet = &p["xl/worksheets/sheet1.xml"];
    let styles = &p["xl/styles.xml"];
    for (xml, want) in [
        (sheet, "<tabColor theme=\"6\" tint=\"0.3\"/>"),
        (sheet, "<color theme=\"5\" tint=\"0.9\"/>"),
        (styles, "<fgColor theme=\"4\" tint=\"0.33\"/>"),
        (styles, "<color theme=\"4\" tint=\"-0.7\"/>"),
        (styles, "<fgColor rgb=\"FF5A3C17\"/>"),
        (&p["xl/sharedStrings.xml"], "rgb=\"FF5A3C17\""),
        (
            &p["xl/charts/chart1.xml"],
            "<a:schemeClr val=\"accent1\"><a:lumMod val=\"90000\"/><a:lumOff val=\"10000\"/></a:schemeClr>",
        ),
    ] {
        assert!(xml.contains(want), "{want}\n{xml}");
    }
}

#[test]
fn conditions_filter_pivot_tables() {
    let book = |rows: &str, filter: &str| {
        format!(
            r#"{{ "heseb": 1, "sheets": [
            {{ "name": "Data", "rows": [["k", "m", "v"], ["North", "Mar", 5], ["East", "Jan", 1],
                ["Northwest", "Feb", 3], ["West", "Jan", 3], ["East", "Mar", 1], ["West", "Feb", 1]] }},
            {{ "name": "P", "pivots": [{{ "source": "Data!A1:C7", "rows": ["{rows}"],
                "values": [{{ "field": "v", "name": "Total" }}], "filter": {{ {filter} }} }}] }}] }}"#
        )
    };
    let shown = |rows: &str, filter: &str| {
        let p = heseb::plan(&book(rows, filter), &Limits::default())
            .unwrap_or_else(|e| panic!("{filter}: {e}"));
        assert!(p.warnings.is_empty(), "{:?}", p.warnings);
        let end = p.sheets[1].pivots[0].body.expect("worked out").last();
        block(&p, 1, &format!("A2:{end}"))
    };
    for (filter, want) in [
        (
            r#""k": { "when": "begins-with", "value": "north" }"#,
            &["North|5", "Northwest|3", "Grand Total|8"][..],
        ),
        // Two labels come to 4 or more, and two share the second place.
        (
            r#""k": { "when": ">=", "value": 4, "by": "total" }"#,
            &["North|5", "West|4", "Grand Total|9"],
        ),
        (
            r#""k": { "when": "top", "value": 1 }"#,
            &["North|5", "Grand Total|5"],
        ),
        (
            r#""k": { "when": "bottom", "value": 2, "by": "v" }"#,
            &["East|2", "Northwest|3", "Grand Total|5"],
        ),
    ] {
        assert_eq!(shown("k", filter), want, "{filter}");
    }
    // Months are in the order of the year.
    assert_eq!(
        shown("m", r#""m": { "when": "not-blank" }"#),
        ["Jan|4", "Feb|4", "Mar|6", "Grand Total|14"]
    );
    for (filter, want) in [
        (r#""k": { "when": "=", "value": "South" }"#, "no label of"),
        (
            r#""k": { "when": "top", "value": 0 }"#,
            "how many labels to show",
        ),
        (
            r#""k": { "when": ">", "value": 1, "by": "x" }"#,
            "has no value",
        ),
        (
            r#""k": { "when": ">", "value": "a", "by": "v" }"#,
            "compares with numbers",
        ),
        (
            r#""k": { "only": ["East"], "when": "blank" }"#,
            "one of the two",
        ),
    ] {
        let e = heseb::plan(&book("k", filter), &Limits::default()).map(|_| ());
        let e = e.expect_err(filter).to_string();
        assert!(e.contains(want), "{filter}: {e}");
    }
}

#[test]
fn tables_sorted_by_what_is_calculated() {
    let json = r#"{ "heseb": 1, "sheets": [
        { "name": "S", "tables": [{ "name": "T", "at": "A3", "filter": false,
            "columns": ["k", "v", { "name": "Share", "formula": "=[@v]/SUM([v])", "format": "0%" }, "note"],
            "rows": [["a", 1, null, { "formula": "=A4&A5" }], ["b", { "formula": "=2*4" }],
                     ["c", 3, null, { "formula": "=B6+$F$1" }], ["d", 4, null, { "formula": "=SUM(B4:B7)" }]],
            "sort": { "column": "Share", "descending": true } }],
          "cells": { "F1": 100, "F2": { "formula": "=A4" } } },
        { "name": "Rank", "tables": [{ "columns": ["k", { "name": "n", "formula": "=SUMIF(T[k],[@k],T[v])" }],
            "rows": [["a"], ["b"], ["c"]], "sort": ["n"], "totals": false }] }] }"#;
    let p = heseb::plan(json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    assert_eq!(
        block(&p, 0, "A4:D7"),
        ["b|8|0.5|", "d|4|0.25|16", "c|3|0.1875|103", "a|1|0.0625|ab"]
    );
    assert_eq!(block(&p, 0, "F2:F2"), ["b"]);
    assert_eq!(block(&p, 1, "A2:B4"), ["a|1", "c|3", "b|8"]);
    let x = render(json);
    let t = &x["xl/tables/table1.xml"];
    assert!(
        t.contains("<sortCondition descending=\"1\" ref=\"C4:C7\"/>"),
        "{t}"
    );
    // The formulas follow the rows they name.
    let s = &x["xl/worksheets/sheet1.xml"];
    assert!(cell(s, "D7").contains("A7&amp;A4"), "{s}");
    assert!(cell(s, "D6").contains("B6+$F$1"), "{s}");
}
