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
