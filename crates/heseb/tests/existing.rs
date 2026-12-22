//! Existing workbooks: read and changed.

use heseb::Limits;
use heseb::book::{Book, CellKind, FormulaKind, ReadLimits};

fn example(name: &str) -> Vec<u8> {
    let path = format!("{}/../../examples/{name}.json", env!("CARGO_MANIFEST_DIR"));
    let json = std::fs::read_to_string(path).expect("an example");
    heseb::render(&json, &Limits::default())
        .unwrap_or_else(|e| panic!("{e}"))
        .xlsx
}

#[test]
fn a_workbook_is_read() {
    let file = example("invoices");
    let mut book = Book::open(&file, &ReadLimits::default()).expect("a workbook");
    assert_eq!(book.kind, heseb::book::BookKind::Workbook);
    assert!(!book.date1904);
    assert!(book.sheets.iter().all(|s| s.cells && s.state == "visible"));
    assert!(!book.strings.is_empty());
    let table = book.tables.first().expect("a table").clone();
    assert!(table.header && !table.columns.is_empty(), "{table:?}");
    let sheet = book.sheet(table.sheet).expect("a sheet");
    assert!(sheet.ordered && sheet.prefix.is_empty());
    // Every cell stands where its span says, and says what it holds.
    let mut formulas = 0;
    for c in &sheet.cells {
        let xml = sheet.slice(c.span);
        assert!(xml.starts_with("<c r=\""), "{xml}");
        assert!(xml.ends_with("</c>") || xml.ends_with("/>"), "{xml}");
        assert!(
            xml.contains(&format!(
                "r=\"{}\"",
                heseb::addr::CellRef::new(c.row, c.col)
            )),
            "{xml}"
        );
        if let Some(f) = &c.formula {
            formulas += 1;
            assert!(
                sheet.slice(f.span).starts_with("<f"),
                "{}",
                sheet.slice(f.span)
            );
            assert!(matches!(
                f.kind,
                FormulaKind::Normal | FormulaKind::Array { .. }
            ));
            assert!(!f.text.is_empty());
        }
        if c.kind == CellKind::Shared {
            let i: usize = sheet
                .slice(c.value.expect("an index"))
                .parse()
                .expect("a number");
            assert!(i < book.strings.len());
        }
    }
    assert!(formulas > 10, "{formulas}");
    // The header of the table reads as the table says.
    let head = sheet
        .cell(table.range.r1, table.range.c1)
        .expect("the first header");
    let i: usize = sheet.slice(head.value.expect("v")).parse().expect("index");
    assert_eq!(book.strings[i].text, table.columns[0]);
    for r in &sheet.rows {
        assert!(sheet.slice(r.span).starts_with("<row "));
    }
}

mod fixture;

use fixture::{
    ORDERS, ORDERS_RULES, ORDERS_TABLE, REL, cell, excel_book, excel_parts, table_parts, text,
    unzip, with_table, with_table_and, zip_of,
};
use heseb::Error;
use heseb::edit::{Edited, edit, inspect};

fn change(file: &[u8], json: &str) -> Edited {
    edit(file, json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"))
}

fn problems(file: &[u8], json: &str) -> String {
    match edit(file, json, &Limits::default()) {
        Err(Error::Invalid(p)) => p.iter().map(|p| format!("{p}\n")).collect::<String>(),
        other => panic!("expected problems, got {other:?}"),
    }
}

const CHANGES: &str = r#"{
  "heseb": 1,
  "cells": { "Invoice": { "B1": { "date": "2026-12-18" }, "B3": 20, "A5": null, "C4": { "formula": "=C3*10" } } },
  "names": { "TaxRate": 0.07 }
}"#;

#[test]
fn a_workbook_is_changed_and_calculated_again() {
    let file = excel_book();
    let before = unzip(&file);
    let done = change(&file, CHANGES);
    let after = unzip(&done.xlsx);
    let sheet = text(&after, "xl/worksheets/sheet1.xml");
    let data = text(&after, "xl/worksheets/sheet2.xml");

    // The new content.
    assert_eq!(cell(&sheet, "B3"), r#"<c r="B3"><v>20</v></c>"#);
    assert!(
        !sheet.contains(r#"<c r="A5""#),
        "an emptied cell without a look goes"
    );
    assert_eq!(cell(&sheet, "C4"), r#"<c r="C4"><f>C3*10</f><v>25</v></c>"#);
    assert_eq!(cell(&data, "B1"), r#"<c r="B1"><v>0.07</v></c>"#);
    // A date is a number with a look that shows dates, and keeps the bold
    // font the cell had.
    let serial = heseb::date::parse_iso("2026-12-18").expect("a date");
    assert_eq!(
        cell(&sheet, "B1"),
        format!(r#"<c r="B1" s="2"><v>{serial}</v></c>"#)
    );
    let styles = text(&after, "xl/styles.xml");
    assert!(
        styles.contains(r#"<cellXfs count="3">"#)
            && styles.contains(r#"<xf fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1" numFmtId="14" applyNumberFormat="1"><alignment horizontal="left"/></xf></cellXfs>"#),
        "{styles}"
    );
    // The formulas give what the new numbers make.
    assert_eq!(
        cell(&sheet, "D3"),
        r#"<c r="D3"><f t="shared" ref="D3:D5" si="0">B3*C3</f><v>50</v></c>"#
    );
    assert_eq!(
        cell(&sheet, "D4"),
        r#"<c r="D4"><f t="shared" si="0"/><v>50</v></c>"#
    );
    assert_eq!(
        cell(&sheet, "D5"),
        r#"<c r="D5"><f t="shared" si="0"/><v>6</v></c>"#
    );
    assert_eq!(
        cell(&sheet, "D6"),
        r#"<c r="D6" s="1"><f>SUM(D3:D5)</f><v>106</v></c>"#
    );
    assert_eq!(
        cell(&sheet, "D7"),
        r#"<c r="D7"><f>D6*TaxRate</f><v>7.420000000000001</v></c>"#
    );
    assert_eq!(
        cell(&sheet, "D8"),
        r#"<c r="D8"><f>D6+D7</f><v>113.42</v></c>"#
    );
    assert_eq!(
        cell(&sheet, "A10"),
        r#"<c r="A10" t="str"><f>A3&amp;"!"</f><v>Paper!</v></c>"#
    );

    // A formula Heseb cannot calculate keeps its result while nothing it
    // reads has changed, and loses it otherwise. So does a formula that
    // Heseb does not calculate as the file says.
    assert_eq!(
        cell(&sheet, "D9"),
        r#"<c r="D9"><f>CUBEVALUE("a","b")</f><v>5</v></c>"#
    );
    assert_eq!(
        cell(&sheet, "E9"),
        r#"<c r="E9"><f>CUBEVALUE("a",Data!B2)</f><v>8</v></c>"#
    );
    assert_eq!(
        cell(&sheet, "E13"),
        r#"<c r="E13"><f>E9*2</f><v>16</v></c>"#
    );
    assert_eq!(
        cell(&sheet, "D10"),
        r#"<c r="D10"><f>CUBEVALUE("a",D8)</f></c>"#
    );
    assert_eq!(cell(&sheet, "D11"), r#"<c r="D11"><f>D10+1</f></c>"#);
    assert_eq!(cell(&sheet, "D12"), r#"<c r="D12"><f>B3+1</f></c>"#);
    assert_eq!(cell(&sheet, "D13"), r#"<c r="D13"><f>D12*2</f></c>"#);
    assert_eq!(done.changed, 5);
    assert_eq!(done.left_to_excel, 4);
    assert_eq!(done.kept, 3);
    assert!(
        done.warnings
            .iter()
            .any(|w| w.message.contains("Invoice!D10")),
        "{:?}",
        done.warnings
    );

    // Excel calculates everything when it opens the file, and the list
    // with the old order of calculation is gone, with all that named it.
    let workbook = text(&after, "xl/workbook.xml");
    assert!(
        workbook.contains(r#"<calcPr calcId="191029" fullCalcOnLoad="1"/>"#),
        "{workbook}"
    );
    assert!(!after.contains_key("xl/calcChain.xml"));
    assert!(!text(&after, "xl/_rels/workbook.xml.rels").contains("calcChain"));
    assert!(!text(&after, "[Content_Types].xml").contains("calcChain"));

    // Everything else is as it was, byte for byte.
    for name in [
        "_rels/.rels",
        "xl/worksheets/_rels/sheet1.xml.rels",
        "xl/sharedStrings.xml",
        "xl/drawings/drawing1.xml",
        "customData/item1.bin",
    ] {
        assert_eq!(before[name], after[name], "{name}");
    }
    let start = |s: &str| s[..s.find("<sheetData>").expect("rows")].to_owned();
    assert_eq!(
        start(&sheet),
        start(&text(&before, "xl/worksheets/sheet1.xml"))
    );
    assert!(
        sheet.contains(r#"<row r="1" x14ac:dyDescent="0.25">"#),
        "the spans go, the rest stays"
    );

    // The result reads as a workbook again.
    let mut book = Book::open(&done.xlsx, &ReadLimits::default()).expect("a workbook");
    for i in 0..book.sheets.len() {
        assert!(book.sheet(i).expect("a sheet").ordered);
    }
}

#[test]
fn what_a_workbook_holds() {
    let seen = inspect(&excel_book(), &Limits::default()).expect("a workbook");
    assert_eq!(seen["kind"], "workbook");
    assert_eq!(seen["sheets"][0]["name"], "Invoice");
    assert_eq!(seen["sheets"][0]["used"], "A1:E13");
    assert_eq!(seen["sheets"][0]["formulas"], 14);
    assert_eq!(seen["names"][0]["name"], "TaxRate");
    assert_eq!(seen["names"][0]["refers"], "Data!$B$1");
}

#[test]
fn a_formula_that_cells_share_is_given_to_each() {
    let done = change(
        &excel_book(),
        r#"{ "heseb": 1, "cells": { "Invoice": { "D3": 1 } } }"#,
    );
    let after = unzip(&done.xlsx);
    let sheet = text(&after, "xl/worksheets/sheet1.xml");
    assert_eq!(cell(&sheet, "D3"), r#"<c r="D3"><v>1</v></c>"#);
    assert_eq!(cell(&sheet, "D4"), r#"<c r="D4"><f>B4*C4</f><v>60</v></c>"#);
    assert_eq!(cell(&sheet, "D5"), r#"<c r="D5"><f>B5*C5</f><v>6</v></c>"#);
    assert_eq!(
        cell(&sheet, "D6"),
        r#"<c r="D6" s="1"><f>SUM(D3:D5)</f><v>67</v></c>"#
    );
}

#[test]
fn ranges_kinds_and_new_cells() {
    let done = change(
        &excel_book(),
        r##"{ "heseb": 1, "now": "2026-12-18T09:00:00", "cells": {
            "Invoice": {
              "F3:F5": { "formula": "=B3*2" },
              "G20": "=not a formula",
              "H1": true,
              "H2": { "error": "#N/A" },
              "H3": { "time": "14:30" },
              "H4": { "datetime": "2026-12-18T14:30:00" },
              "H5": { "duration": "36:15:00" },
              "H6": { "formula": "=TODAY()" },
              "H7": { "formula": "=A3&\" & <co>\"" },
              "H8": "  two\nlines "
            },
            "Data": { "A1": "Rate" }
        } }"##,
    );
    let after = unzip(&done.xlsx);
    let sheet = text(&after, "xl/worksheets/sheet1.xml");
    assert_eq!(cell(&sheet, "F3"), r#"<c r="F3"><f>B3*2</f><v>20</v></c>"#);
    assert_eq!(cell(&sheet, "F5"), r#"<c r="F5"><f>B5*2</f><v>10</v></c>"#);
    assert_eq!(
        cell(&sheet, "G20"),
        r#"<c r="G20" t="inlineStr"><is><t xml:space="preserve">=not a formula</t></is></c>"#
    );
    assert!(
        done.warnings
            .iter()
            .any(|w| w.message.contains("stays text"))
    );
    assert_eq!(cell(&sheet, "H1"), r#"<c r="H1" t="b"><v>1</v></c>"#);
    assert_eq!(cell(&sheet, "H2"), r#"<c r="H2" t="e"><v>#N/A</v></c>"#);
    assert!(cell(&sheet, "H3").starts_with(r#"<c r="H3" s="2"><v>0.6041666"#));
    assert!(cell(&sheet, "H4").starts_with(r#"<c r="H4" s="3"><v>"#));
    assert_eq!(
        cell(&sheet, "H5"),
        r#"<c r="H5" s="4"><v>1.5104166666666667</v></c>"#
    );
    let today = heseb::date::parse_iso("2026-12-18").expect("a date");
    assert_eq!(
        cell(&sheet, "H6"),
        format!(r#"<c r="H6"><f>TODAY()</f><v>{today}</v></c>"#)
    );
    assert_eq!(
        cell(&sheet, "H7"),
        r#"<c r="H7" t="str"><f>A3&amp;" &amp; &lt;co&gt;"</f><v>Paper &amp; &lt;co&gt;</v></c>"#
    );
    assert_eq!(
        cell(&sheet, "H8"),
        "<c r=\"H8\" t=\"inlineStr\"><is><t xml:space=\"preserve\">  two\nlines </t></is></c>"
    );
    assert!(
        sheet.contains(r#"<dimension ref="A1:H20"/>"#),
        "the sheet grew"
    );
    let styles = text(&after, "xl/styles.xml");
    assert!(styles.contains(r#"<cellXfs count="5">"#), "{styles}");
    for id in [20, 22, 46] {
        assert!(
            styles.contains(&format!(r#" numFmtId="{id}" applyNumberFormat="1"/>"#)),
            "{id}"
        );
    }
    let data = text(&after, "xl/worksheets/sheet2.xml");
    assert_eq!(
        cell(&data, "A1"),
        r#"<c r="A1" t="inlineStr"><is><t xml:space="preserve">Rate</t></is></c>"#
    );
    // Rows stay in rising order.
    let mut book = Book::open(&done.xlsx, &ReadLimits::default()).expect("a workbook");
    assert!(book.sheet(0).expect("a sheet").ordered);
}

#[test]
fn a_template_becomes_a_workbook() {
    let file = zip_of(&excel_parts(fixture::CT_TEMPLATE, fixture::SHEET1));
    let seen = inspect(&file, &Limits::default()).expect("a template");
    assert_eq!(seen["kind"], "template");
    let done = change(&file, r#"{ "heseb": 1, "cells": { "Data": { "B2": 8 } } }"#);
    let types = text(&unzip(&done.xlsx), "[Content_Types].xml");
    assert!(types.contains(fixture::CT_BOOK) && !types.contains(fixture::CT_TEMPLATE));
}

#[test]
fn nothing_to_do_changes_nothing() {
    let file = excel_book();
    let done = change(&file, r#"{ "heseb": 1 }"#);
    assert_eq!(unzip(&file), unzip(&done.xlsx));
    assert!(
        done.warnings
            .iter()
            .any(|w| w.message.contains("change nothing"))
    );
}

#[test]
fn changes_that_are_turned_down() {
    let file = excel_book();
    let no = |json: &str, want: &str| {
        let got = problems(&file, json);
        assert!(got.contains(want), "{json}\nexpected: {want}\ngot: {got}");
    };
    no(
        r#"{ "heseb": 1, "cells": { "Invoic": { "A1": 1 } } }"#,
        "no sheet \"Invoic\"",
    );
    no(
        r#"{ "heseb": 1, "cells": { "Invoic": { "A1": 1 } } }"#,
        "Invoice",
    );
    no(
        r#"{ "heseb": 1, "names": { "Tax": 1 } }"#,
        "no name \"Tax\"",
    );
    no(
        r#"{ "heseb": 1, "cells": { "Invoice": { "B13": 1 } } }"#,
        "merged",
    );
    no(
        r#"{ "heseb": 1, "cells": { "Invoice": { "A1": { "formula": "=SUM(" } } } }"#,
        "cannot be read",
    );
    no(
        r#"{ "heseb": 1, "cells": { "Invoice": { "A1": { "formula": "=NOSUCH(1)" } } } }"#,
        "NOSUCH",
    );
    no(
        r#"{ "heseb": 1, "cells": { "Invoice": { "A1": { "value": 1, "formula": "=1" } } } }"#,
        "exactly one",
    );
    no(
        r#"{ "heseb": 1, "cells": { "Invoice": { "A1:XFD1048576": 1 } } }"#,
        "at a time",
    );
    no(
        r#"{ "heseb": 1, "cells": { "Invoice": { "ZZZ0": 1 } } }"#,
        "not a cell or a range",
    );
    no(
        r#"{ "heseb": 1, "cells": { "Invoice": { "D6": { "formula": "=D8" } } } }"#,
        "its own result",
    );
    no(
        r#"{ "heseb": 1, "cells": { "Invoice": { "K1": { "formula": "=SEQUENCE(3)" } } } }"#,
        "fills several cells",
    );
    no(
        r#"{ "heseb": 1, "cells": { "Invoice": { "K1": { "date": "2026-02-30" } } } }"#,
        "not a date",
    );
    no(r#"{ "heseb": 2 }"#, "version");
    no(r#"{ "heseb": 1, "cell": {} }"#, "cells");
    assert!(matches!(
        edit(b"not a workbook", r#"{ "heseb": 1 }"#, &Limits::default()),
        Err(Error::Input(_))
    ));
    assert!(matches!(
        edit(&file, "{", &Limits::default()),
        Err(Error::Syntax { .. })
    ));
}

#[test]
fn a_workbook_of_heseb_is_changed() {
    let file = example("budget");
    let seen = inspect(&file, &Limits::default()).expect("a workbook");
    let first = seen["sheets"][0]["name"]
        .as_str()
        .expect("a name")
        .to_owned();
    let json = serde_json::json!({ "heseb": 1, "cells": { first: { "Z99": 5, "Z100": { "formula": "=Z99*2" } } } });
    let done = change(&file, &json.to_string());
    let after = unzip(&done.xlsx);
    let before = unzip(&file);
    let mut differ: Vec<&String> = after
        .keys()
        .filter(|k| before.get(*k) != after.get(*k))
        .collect();
    differ.sort();
    // The workbook already tells Excel to calculate on opening.
    assert_eq!(differ, ["xl/worksheets/sheet1.xml"]);
    let sheet = text(&after, "xl/worksheets/sheet1.xml");
    assert_eq!(
        cell(&sheet, "Z100"),
        r#"<c r="Z100"><f>Z99*2</f><v>10</v></c>"#
    );
    // Heseb calculates its own workbooks as they say: nothing is left to
    // Excel.
    assert_eq!(done.left_to_excel, 0, "{:?}", done.warnings);
}

/// The first sheet with an array formula in F1 that fills F1:F3.
fn with_array() -> Vec<u8> {
    let sheet = fixture::SHEET1
        .replacen(
            r#"<c r="B1" s="1" t="s"><v>1</v></c>"#,
            r#"<c r="B1" s="1" t="s"><v>1</v></c><c r="F1"><f t="array" ref="F1:F3">B3:B5*2</f><v>20</v></c>"#,
            1,
        )
        .replacen(
            r#"<c r="D2" t="s"><v>5</v></c>"#,
            r#"<c r="D2" t="s"><v>5</v></c><c r="F2"><v>4</v></c>"#,
            1,
        )
        .replacen(
            r#"<f t="shared" ref="D3:D5" si="0">B3*C3</f><v>25</v></c>"#,
            r#"<f t="shared" ref="D3:D5" si="0">B3*C3</f><v>25</v></c><c r="F3"><v>10</v></c><c r="G3"><f>SUM(F1:F3)</f><v>34</v></c>"#,
            1,
        );
    zip_of(&excel_parts(fixture::CT_BOOK, &sheet))
}

#[test]
fn array_formulas_fill_their_cells_again() {
    let file = with_array();
    let done = change(
        &file,
        r#"{ "heseb": 1, "cells": { "Invoice": { "B4": 100 } } }"#,
    );
    let sheet = text(&unzip(&done.xlsx), "xl/worksheets/sheet1.xml");
    assert_eq!(
        cell(&sheet, "F1"),
        r#"<c r="F1"><f t="array" ref="F1:F3">B3:B5*2</f><v>20</v></c>"#
    );
    assert_eq!(cell(&sheet, "F2"), r#"<c r="F2"><v>200</v></c>"#);
    assert_eq!(cell(&sheet, "F3"), r#"<c r="F3"><v>10</v></c>"#);
    assert_eq!(
        cell(&sheet, "G3"),
        r#"<c r="G3"><f>SUM(F1:F3)</f><v>230</v></c>"#
    );
    // The two formulas Heseb cannot calculate that read the changed total.
    assert_eq!(done.left_to_excel, 2, "{:?}", done.warnings);

    // One cell of the three cannot be changed alone; all three can.
    let got = problems(
        &file,
        r#"{ "heseb": 1, "cells": { "Invoice": { "F2": 1 } } }"#,
    );
    assert!(got.contains("array formula in F1"), "{got}");
    let done = change(
        &file,
        r#"{ "heseb": 1, "cells": { "Invoice": { "F1:F3": 1 } } }"#,
    );
    let sheet = text(&unzip(&done.xlsx), "xl/worksheets/sheet1.xml");
    assert_eq!(cell(&sheet, "F1"), r#"<c r="F1"><v>1</v></c>"#);
    assert_eq!(
        cell(&sheet, "G3"),
        r#"<c r="G3"><f>SUM(F1:F3)</f><v>3</v></c>"#
    );
}

/// The second sheet with these rows in place of its own.
fn with_data(rows: &str, more: &str) -> Vec<u8> {
    let sheet = format!(
        r#"<worksheet xmlns="{}"><sheetData>{rows}</sheetData>{more}</worksheet>"#,
        fixture::MAIN
    );
    with_part("xl/worksheets/sheet2.xml", &sheet)
}

fn with_part(name: &str, content: &str) -> Vec<u8> {
    let mut parts = excel_parts(fixture::CT_BOOK, fixture::SHEET1);
    let part = parts.iter_mut().find(|p| p.0 == name).expect("a part");
    part.1 = content.as_bytes().to_vec();
    zip_of(&parts)
}

/// What the second sheet says after a change to it.
fn data_after(file: &[u8], cells: &str) -> (String, Edited) {
    let done = change(
        file,
        &format!(r#"{{ "heseb": 1, "cells": {{ "Data": {cells} }} }}"#),
    );
    let sheet = text(&unzip(&done.xlsx), "xl/worksheets/sheet2.xml");
    (sheet, done)
}

#[test]
fn readers_of_filled_cells_know_when_they_change() {
    // An array formula of which only the second cell changes, and a formula
    // Heseb cannot calculate that reads that cell.
    let rows = concat!(
        r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><f t="array" ref="B1:B3">A1:A3*2</f><v>2</v></c>"#,
        r#"<c r="C1"><f>CUBEVALUE("a",B2)</f><v>7</v></c><c r="D1"><f>CUBEVALUE("a",B3)</f><v>8</v></c></row>"#,
        r#"<row r="2"><c r="A2"><v>2</v></c><c r="B2"><v>4</v></c></row>"#,
        r#"<row r="3"><c r="A3"><v>3</v></c><c r="B3"><v>6</v></c></row>"#
    );
    let (s, _) = data_after(&with_data(rows, ""), r#"{ "A2": 5 }"#);
    assert_eq!(cell(&s, "B2"), r#"<c r="B2"><v>10</v></c>"#);
    assert!(!cell(&s, "C1").contains("<v>"), "{s}");
    assert!(cell(&s, "D1").contains("<v>8</v>"), "{s}");

    // An array formula Heseb cannot calculate: its cells are unknown, and
    // so is what reads them.
    let rows = concat!(
        r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><f t="array" ref="B1:B3">CUBESET("a",A1:A3)</f><v>2</v></c>"#,
        r#"<c r="C1" t="str"><f>IF(B3&gt;100,"big","small")</f><v>small</v></c></row>"#,
        r#"<row r="2"><c r="A2"><v>2</v></c><c r="B2"><v>4</v></c></row>"#,
        r#"<row r="3"><c r="A3"><v>3</v></c><c r="B3"><v>6</v></c></row>"#
    );
    let file = with_data(rows, "");
    let (s, _) = data_after(&file, r#"{ "A2": 5 }"#);
    for at in ["B1", "C1"] {
        assert!(!cell(&s, at).contains("<v>"), "{at}: {s}");
    }
    assert!(!s.contains(r#"<c r="B3""#), "{s}");
    // Nothing they read changed: all keep what they had.
    let (s, _) = data_after(&file, r#"{ "Z1": 5 }"#);
    assert!(cell(&s, "B3").contains("<v>6</v>") && cell(&s, "C1").contains("small"));

    // An array formula that fills more cells than are followed.
    let rows = concat!(
        r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><f t="array" ref="B1:B300000">A1*ROW(1:300000)</f><v>1</v></c>"#,
        r#"<c r="C1"><f>SUM(B2:B3)</f><v>5</v></c></row>"#,
        r#"<row r="2"><c r="B2"><v>2</v></c></row><row r="3"><c r="B3"><v>3</v></c></row>"#
    );
    let (s, _) = data_after(&with_data(rows, ""), r#"{ "A1": 2 }"#);
    for at in ["B1", "C1"] {
        assert!(!cell(&s, at).contains("<v>"), "{at}: {s}");
    }
    assert!(
        !s.contains(r#"<c r="B2""#) && !s.contains(r#"<c r="B3""#),
        "{s}"
    );
}

#[test]
fn an_array_formula_is_trusted_only_as_a_whole() {
    // The second cell holds what Heseb would not have given.
    let rows = concat!(
        r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><f t="array" ref="B1:B2">A1:A2*2</f><v>2</v></c></row>"#,
        r#"<row r="2"><c r="A2"><v>2</v></c><c r="B2"><v>99</v></c></row>"#
    );
    let (s, done) = data_after(&with_data(rows, ""), r#"{ "A1": 5 }"#);
    assert!(!cell(&s, "B1").contains("<v>"), "{s}");
    assert!(!s.contains(r#"<c r="B2""#), "{s}");
    assert!(done.left_to_excel >= 1);
}

#[test]
fn data_tables_are_left_to_excel() {
    let rows = concat!(
        r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><f>A1*2</f><v>2</v></c></row>"#,
        r#"<row r="2"><c r="A2"><v>5</v></c><c r="B2"><f t="dataTable" ref="B2:B3" dt2D="0" dtr="0" r1="A1"/><v>10</v></c><c r="C2"><f>B3+1</f><v>13</v></c></row>"#,
        r#"<row r="3"><c r="A3"><v>6</v></c><c r="B3" s="1"><v>12</v></c></row>"#
    );
    let file = with_data(rows, "");
    let (s, _) = data_after(&file, r#"{ "A3": 7 }"#);
    assert!(cell(&s, "B2").contains("dataTable") && !cell(&s, "B2").contains("<v>"));
    assert_eq!(cell(&s, "B3"), r#"<c r="B3" s="1"/>"#);
    assert!(!cell(&s, "C2").contains("<v>"), "{s}");
    for at in ["B2", "B3"] {
        let got = problems(
            &file,
            &format!(r#"{{ "heseb": 1, "cells": {{ "Data": {{ "{at}": 1 }} }} }}"#),
        );
        assert!(got.contains("data table"), "{got}");
    }
}

#[test]
fn what_a_formula_reads_is_found_behind_names_and_ranges() {
    let rows = concat!(
        r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>3</v></c>"#,
        // Not what Heseb calculates, so each stands or falls with its inputs.
        r#"<c r="C1"><f>Taxed(2)</f><v>77</v></c>"#,
        r#"<c r="D1"><f>SUM(A1:INDEX(A:A,3))</f><v>77</v></c>"#,
        r#"<c r="E1"><f>SUMIF(A1:A3,"&gt;0",B1)</f><v>77</v></c>"#,
        r#"<c r="F1"><f>Beside+0</f><v>77</v></c>"#,
        r#"<c r="G1"><f>A1+0</f><v>77</v></c></row>"#,
        r#"<row r="2"><c r="A2"><v>2</v></c><c r="B2"><v>4</v></c></row>"#,
        r#"<row r="3"><c r="A3"><v>3</v></c><c r="B3"><v>5</v></c></row>"#
    );
    let mut parts = excel_parts(fixture::CT_BOOK, fixture::SHEET1);
    for p in &mut parts {
        let t = String::from_utf8_lossy(&p.1).into_owned();
        if p.0 == "xl/workbook.xml" {
            p.1 = t
                .replace(
                    "</definedNames>",
                    "<definedName name=\"Taxed\">LAMBDA(x,x*Data!$B$1)</definedName><definedName name=\"Beside\">Data!B1</definedName></definedNames>",
                )
                .into_bytes();
        } else if p.0 == "xl/worksheets/sheet2.xml" {
            p.1 = format!(
                r#"<worksheet xmlns="{}"><sheetData>{rows}</sheetData></worksheet>"#,
                fixture::MAIN
            )
            .into_bytes();
        }
    }
    let file = zip_of(&parts);
    let lost = |cells: &str| -> Vec<&str> {
        let (s, _) = data_after(&file, cells);
        ["C1", "D1", "E1", "F1", "G1"]
            .into_iter()
            .filter(|at| !cell(&s, at).contains("<v>77</v>"))
            .collect()
    };
    // B1 is read by the function behind the name. What the range, the sum
    // and the moving name read cannot be told, so they go with any change.
    assert_eq!(lost(r#"{ "B1": 9 }"#), ["C1", "D1", "E1", "F1"]);
    assert_eq!(lost(r#"{ "A2": 9 }"#), ["D1", "E1", "F1"]);
    let got = problems(&file, r#"{ "heseb": 1, "names": { "Beside": 1 } }"#);
    assert!(got.contains("another cell for every cell"), "{got}");
}

#[test]
fn formulas_without_a_stored_result_are_calculated_and_named() {
    let rows = r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><f>A1*2</f></c><c r="C1"><f>B1+1</f><v>3</v></c></row>"#;
    let (s, done) = data_after(&with_data(rows, ""), r#"{ "A1": 5 }"#);
    assert_eq!(cell(&s, "B1"), r#"<c r="B1"><f>A1*2</f><v>10</v></c>"#);
    assert_eq!(cell(&s, "C1"), r#"<c r="C1"><f>B1+1</f><v>11</v></c>"#);
    assert_eq!(done.unchecked, 1);
    assert!(
        done.warnings
            .iter()
            .any(|w| w.message.contains("could not be compared"))
    );
}

#[test]
fn cells_that_do_not_say_where_they_stand() {
    let rows = r#"<row r="1"><c><v>1</v></c><c><v>2</v></c><c><f>A1+B1</f><v>3</v></c></row>"#;
    let (s, _) = data_after(&with_data(rows, ""), r#"{ "A1": null }"#);
    assert_eq!(
        &s[s.find("<row").expect("a row")..s.find("</row>").expect("an end")],
        r#"<row r="1"><c r="A1"/><c><v>2</v></c><c><f>A1+B1</f><v>2</v></c>"#
    );
}

#[test]
fn texts_that_look_like_codes_stay_what_they_are() {
    let file = excel_book();
    let (s, done) = data_after(&file, r#"{ "C1": "_x0041_", "C2": "a\u0001b" }"#);
    assert!(cell(&s, "C1").contains(">_x005F_x0041_</t>"), "{s}");
    assert!(cell(&s, "C2").contains(">a_x0001_b</t>"), "{s}");
    let mut book = Book::open(&done.xlsx, &ReadLimits::default()).expect("a workbook");
    let sheet = book.sheet(1).expect("a sheet");
    let read = |r, c| sheet.cell(r, c).and_then(|c| c.inline.as_deref());
    assert_eq!(read(0, 2), Some("_x0041_"));
    assert_eq!(read(1, 2), Some("a\u{1}b"));
}

#[test]
fn hidden_rows_count_in_subtotals_as_in_the_file() {
    // Row 2 is hidden by a filter: SUBTOTAL leaves it out, SUM does not.
    let rows = concat!(
        r#"<row r="1"><c r="A1" t="inlineStr"><is><t>n</t></is></c><c r="C1"><f>SUBTOTAL(9,A2:A4)</f><v>101</v></c><c r="D1"><f>SUM(A2:A4)</f><v>111</v></c></row>"#,
        r#"<row r="2"><c r="A2"><v>1</v></c></row>"#,
        r#"<row r="3" hidden="1"><c r="A3"><v>10</v></c></row>"#,
        r#"<row r="4"><c r="A4"><v>100</v></c></row>"#
    );
    let filter = r#"<autoFilter ref="A1:A4"><filterColumn colId="0"><filters><filter val="1"/><filter val="100"/></filters></filterColumn></autoFilter>"#;
    let (s, done) = data_after(&with_data(rows, filter), r#"{ "A2": 2 }"#);
    assert!(cell(&s, "C1").contains("<v>102</v>"), "{s}");
    assert!(cell(&s, "D1").contains("<v>112</v>"), "{s}");
    assert_eq!(done.left_to_excel, 0, "{:?}", done.warnings);
}

#[test]
fn formulas_that_ask_for_the_time_keep_their_results() {
    // The state of an invoice depends on TODAY(), and each stands in a
    // table whose rows read only themselves.
    let file = example("invoices");
    let sheet = |json: &str| {
        let done = change(&file, json);
        (text(&unzip(&done.xlsx), "xl/worksheets/sheet1.xml"), done)
    };
    let (_, done) = sheet(r#"{ "heseb": 1, "cells": { "Rechnungen": { "Z99": 1 } } }"#);
    assert_eq!(done.left_to_excel, 0, "{:?}", done.warnings);
    assert!(done.kept > 0);
    // With a moment given they are calculated, and counted as unchecked.
    let (s, done) =
        sheet(r#"{ "heseb": 1, "now": "2030-01-01", "cells": { "Rechnungen": { "Z99": 1 } } }"#);
    assert!(
        cell(&s, "I16").contains("überfällig"),
        "{}",
        cell(&s, "I16")
    );
    assert_eq!(done.left_to_excel, 0, "{:?}", done.warnings);
    assert!(done.unchecked > 0);
}

/// The workbook with these rows on the second sheet, more defined names and
/// another element for how it calculates.
fn with_settings(rows: &str, names: &str, calc: &str) -> Vec<u8> {
    let mut parts = excel_parts(fixture::CT_BOOK, fixture::SHEET1);
    for p in &mut parts {
        if p.0 == "xl/workbook.xml" {
            p.1 = String::from_utf8_lossy(&p.1)
                .replace("</definedNames>", &format!("{names}</definedNames>"))
                .replace(r#"<calcPr calcId="191029"/>"#, calc)
                .into_bytes();
        } else if p.0 == "xl/worksheets/sheet2.xml" {
            p.1 = format!(
                r#"<worksheet xmlns="{}"><sheetData>{rows}</sheetData></worksheet>"#,
                fixture::MAIN
            )
            .into_bytes();
        }
    }
    zip_of(&parts)
}

#[test]
fn small_changes_count() {
    let rows = concat!(
        r#"<row r="1"><c r="A1"><v>1000000000000</v></c><c r="B1"><f>A1</f><v>1000000000000</v></c><c r="C1"><f>CUBEVALUE("a",B1)</f><v>7</v></c>"#,
        // Stored with a last digit Heseb gives otherwise.
        r#"<c r="D1"><v>3</v></c><c r="E1"><f>D1/10</f><v>0.30000000000000004</v></c></row>"#
    );
    let (s, _) = data_after(&with_data(rows, ""), r#"{ "A1": 1000000000001 }"#);
    assert!(cell(&s, "B1").contains("<v>1000000000001</v>"), "{s}");
    assert!(!cell(&s, "C1").contains("<v>"), "{s}");
    // What did not change keeps the digits it was stored with.
    assert!(cell(&s, "E1").contains("<v>0.30000000000000004</v>"), "{s}");
}

#[test]
fn new_formulas_that_work_on_arrays_are_stored_as_such() {
    let rows = r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>4</v></c></row><row r="2"><c r="A2"><v>2</v></c><c r="B2"><v>5</v></c></row>"#;
    let file = with_data(rows, "");
    let (s, _) = data_after(
        &file,
        r#"{ "C1": { "formula": "=SUM(A1:A2*B1:B2)" }, "C2": { "formula": "=SUM(A1:A2)" } }"#,
    );
    assert_eq!(
        cell(&s, "C1"),
        r#"<c r="C1"><f t="array" ref="C1">SUM(A1:A2*B1:B2)</f><v>14</v></c>"#
    );
    assert_eq!(cell(&s, "C2"), r#"<c r="C2"><f>SUM(A1:A2)</f><v>3</v></c>"#);
    // A result that finds no room is one of several cells all the same.
    let got = problems(
        &file,
        r#"{ "heseb": 1, "cells": { "Data": { "C1": { "formula": "=A1:A2" }, "C2": 5 } } }"#,
    );
    assert!(got.contains("fills several cells"), "{got}");
}

#[test]
fn formulas_of_one_cell_stay_in_it() {
    let rows = concat!(
        r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><f t="array" ref="B1">A1:A3</f><v>1</v></c><c r="D1"><f>SUM(B1:B3)</f><v>1</v></c></row>"#,
        // Plain, without a stored result: Excel takes the value beside it.
        r#"<row r="2"><c r="C2"><f>A1:A3</f></c><c r="D2"><f>SUM(A1:A3*2)</f></c><c r="E2"><f>SUMPRODUCT(A1:A3*2)</f></c></row>"#
    );
    let (s, _) = data_after(&with_data(rows, ""), r#"{ "A2": 5 }"#);
    assert!(cell(&s, "D1").contains("<v>1</v>"), "{s}");
    assert!(cell(&s, "B1").contains("<v>1</v>"), "{s}");
    assert!(cell(&s, "C2").contains("<v>5</v>"), "{s}");
    assert!(cell(&s, "D2").contains("<v>10</v>"), "{s}");
    assert!(cell(&s, "E2").contains("<v>12</v>"), "{s}");
}

#[test]
fn names_that_cannot_be_followed_are_unknown() {
    let names = concat!(
        r#"<definedName name="Prev">Data!A1</definedName>"#,
        r#"<definedName name="Rate">Data!$A$2</definedName>"#,
        r#"<definedName name="Rate" localSheetId="1">Data!A1</definedName>"#,
        r#"<definedName name="Outer">Prev*2</definedName>"#,
        r#"<definedName name="Own">MyUdf(Data!$A$1)</definedName>"#
    );
    let rows = concat!(
        r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><f>LET(x,Prev,x*2)</f><v>2</v></c>"#,
        r#"<c r="C1"><f>Rate</f><v>1</v></c><c r="D1"><f>Outer</f></c><c r="E1"><f>LET(x,A2,x*CUBEVALUE("a",x))</f><v>3</v></c></row>"#,
        r#"<row r="2"><c r="A2"><v>1</v></c></row>"#
    );
    let file = with_settings(rows, names, "<calcPr/>");
    let (s, _) = data_after(
        &file,
        r#"{ "A1": 9, "F1": { "formula": "=Outer" }, "F2": { "formula": "=Own" } }"#,
    );
    for at in ["B1", "C1", "D1", "F1", "F2"] {
        assert!(!cell(&s, at).contains("<v>"), "{at}: {s}");
    }
    // The name LET gives is no reason to doubt; what it reads is.
    assert!(cell(&s, "E1").contains("<v>3</v>"), "{s}");
    let (s, _) = data_after(&file, r#"{ "A2": 9 }"#);
    assert!(!cell(&s, "E1").contains("<v>"), "{s}");
}

#[test]
fn workbooks_that_calculate_in_another_way() {
    let rows = r#"<row r="1"><c r="A1"><f>A1+B1</f><v>0</v></c><c r="B1"><v>0</v></c><c r="C1"><f>B1+1</f><v>1</v></c></row>"#;
    let (s, _) = data_after(
        &with_settings(rows, "", r#"<calcPr iterate="1"/>"#),
        r#"{ "B1": 5 }"#,
    );
    assert!(!cell(&s, "A1").contains("<v>"), "{s}");
    assert!(cell(&s, "C1").contains("<v>6</v>"), "{s}");
    let (s, _) = data_after(
        &with_settings(rows, "", r#"<calcPr fullPrecision="0"/>"#),
        r#"{ "B1": 5 }"#,
    );
    assert!(!cell(&s, "C1").contains("<v>"), "{s}");
}

#[test]
fn a_given_moment_changes_what_asks_for_it() {
    let rows = r#"<row r="1"><c r="A1"><f>CUBEVALUE("a",TODAY())</f><v>4</v></c></row>"#;
    let file = with_data(rows, "");
    let after = |json: &str| {
        text(
            &unzip(&change(&file, json).xlsx),
            "xl/worksheets/sheet2.xml",
        )
    };
    let s = after(r#"{ "heseb": 1, "cells": { "Data": { "Z9": 1 } } }"#);
    assert!(cell(&s, "A1").contains("<v>4</v>"), "{s}");
    let s = after(r#"{ "heseb": 1, "now": "2030-01-01", "cells": { "Data": { "Z9": 1 } } }"#);
    assert!(!cell(&s, "A1").contains("<v>"), "{s}");
}

#[test]
fn what_is_unknown_is_written_back_as_it_was() {
    // A newer function and a newer error, in formulas that cells share.
    let rows = concat!(
        r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><f t="shared" ref="B1:B2" si="4">CUBEVALUE("a",A1)</f><v>2</v></c><c r="C1"><f t="shared" ref="C1:C2" si="5">_xlfn.NEWFUNC(A1)</f><v>2</v></c></row>"#,
        r#"<row r="2"><c r="A2"><v>1</v></c><c r="B2" t="e"><f t="shared" si="4"/><v>#NEWS!</v></c><c r="C2"><f t="shared" si="5"/><v>3</v></c><c r="D2"><f>IFERROR(B2,1)</f><v>1</v></c></row>"#
    );
    let (s, _) = data_after(&with_data(rows, ""), r#"{ "B1:C1": 5 }"#);
    assert_eq!(
        cell(&s, "B2"),
        r#"<c r="B2" t="e"><f>CUBEVALUE("a",A2)</f><v>#NEWS!</v></c>"#
    );
    // What a function nobody knows reads cannot be told; its name stays.
    assert_eq!(cell(&s, "C2"), r#"<c r="C2"><f>_xlfn.NEWFUNC(A2)</f></c>"#);
    assert!(cell(&s, "D2").contains("<v>1</v>"), "{s}");
}

#[test]
fn a_cell_is_set_once() {
    let got = problems(
        &excel_book(),
        r#"{ "heseb": 1, "cells": { "Data": { "B3": 5, "B3:B9": null } } }"#,
    );
    assert!(got.contains("B3 is set twice"), "{got}");
    assert_eq!(got.lines().count(), 1, "{got}");
}

#[test]
fn rows_are_added_to_a_table() {
    let chart = r#"<c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:f>Data!$B$3:$B$4</c:f><c:f>Data!$B$2</c:f><c:f>Invoice!$B$3:$B$4</c:f></c:chart>"#;
    let file = with_table_and(
        ORDERS,
        ORDERS_TABLE,
        ORDERS_RULES,
        &[("xl/charts/chart1.xml", chart)],
    );
    let done = change(
        &file,
        r#"{ "heseb": 1, "tables": { "orders": { "add": [["Lamp", 5], { "Net": 7, "Item": "Shelf" }] } } }"#,
    );
    assert_eq!(
        (done.rows_added, done.left_to_excel),
        (2, 0),
        "{:?}",
        done.warnings
    );
    let parts = unzip(&done.xlsx);
    let sheet = text(&parts, "xl/worksheets/sheet2.xml");
    let is = |at: &str, xml: &str| assert_eq!(cell(&sheet, at), xml);
    // The new rows, with the looks and the formulas of the row above.
    is(
        "A5",
        r#"<c r="A5" s="1" t="inlineStr"><is><t xml:space="preserve">Lamp</t></is></c>"#,
    );
    is("B6", r#"<c r="B6"><v>7</v></c>"#);
    is("C5", r#"<c r="C5"><f>B5*2</f><v>10</v></c>"#);
    is("C6", r#"<c r="C6"><f>B6*2</f><v>14</v></c>"#);
    is("D6", r#"<c r="D6"><f>SUM(B$3:B6)</f><v>42</v></c>"#);
    // The formulas of the old rows are as they were.
    is("D4", r#"<c r="D4"><f>SUM(B$3:B4)</f><v>30</v></c>"#);
    is("C4", r#"<c r="C4"><f t="shared" si="0"/><v>40</v></c>"#);
    // The totals row has moved.
    is("A7", r#"<c r="A7" t="inlineStr"><is><t>All</t></is></c>"#);
    is(
        "B7",
        r#"<c r="B7" s="1"><f>SUBTOTAL(109,Orders[Net])</f><v>42</v></c>"#,
    );
    is("C7", r#"<c r="C7"><f>SUM(C3:C6)</f><v>84</v></c>"#);
    // Formulas beside the table follow it.
    is("F3", r#"<c r="F3"><f>SUM(B3:B6)</f><v>42</v></c>"#);
    is("F4", r#"<c r="F4"><f>B7*2</f><v>84</v></c>"#);
    is("G4", r#"<c r="G4"><f>B4</f><v>20</v></c>"#);
    is("F5", r#"<c r="F5"><f>ROWS(Orders[Net])</f><v>4</v></c>"#);
    assert!(
        sheet.contains(r#"<conditionalFormatting sqref="B3:B6">"#),
        "{sheet}"
    );
    assert!(
        sheet.contains("<formula>B3&gt;AVERAGE($B$3:$B$6)</formula>"),
        "{sheet}"
    );
    assert!(sheet.contains(r#"sqref="A3:G4 A5:D6""#), "{sheet}");
    assert!(sheet.contains(r#"sqref="B7:C7""#), "{sheet}");
    assert!(sheet.contains("<formula>B7&gt;5</formula>"), "{sheet}");
    assert!(sheet.contains("<formula1>$A$3:$A$6</formula1>"), "{sheet}");
    assert!(
        sheet.contains(r#"<hyperlink location="A1" ref="A7"/>"#),
        "{sheet}"
    );
    let table = text(&parts, "xl/tables/table1.xml");
    for part in [
        r#"ref="A2:D7""#,
        r#"<autoFilter ref="A2:D6"/>"#,
        r#"<sortState ref="A3:D6"><sortCondition ref="B3:B6"/>"#,
        "<calculatedColumnFormula>B3*2<",
        "<totalsRowFormula>SUM(C3:C6)<",
    ] {
        assert!(table.contains(part), "{part}: {table}");
    }
    let book = text(&parts, "xl/workbook.xml");
    assert!(book.contains(">Data!$B$3:$B$6<"), "{book}");
    assert!(book.contains(">Data!$B$7<"), "{book}");
    assert!(book.contains(">Data!$A$1:$G$7<"), "{book}");
    let chart = text(&parts, "xl/charts/chart1.xml");
    assert!(
        chart.contains("<c:f>Data!$B$3:$B$6</c:f><c:f>Data!$B$2</c:f><c:f>Invoice!$B$3:$B$4</c:f>"),
        "{chart}"
    );
    // The file that was written can be changed again.
    let again = change(
        &done.xlsx,
        r#"{ "heseb": 1, "tables": { "Orders": { "add": [["Sofa", 8]] } }, "cells": { "Data": { "B3": 0 } } }"#,
    );
    let sheet = text(&unzip(&again.xlsx), "xl/worksheets/sheet2.xml");
    assert_eq!(
        cell(&sheet, "B8"),
        r#"<c r="B8" s="1"><f>SUBTOTAL(109,Orders[Net])</f><v>40</v></c>"#
    );
}

#[test]
fn empty_rows_of_a_table_are_filled_first() {
    let rows = ORDERS
        .replace("<t>Chair</t>", "<t></t>")
        .replace(r#"<c r="B4"><v>20</v></c>"#, r#"<c r="B4" s="1"/>"#)
        // The results of the file with the empty row.
        .replace(
            r#"<f t="shared" si="0"/><v>40<"#,
            r#"<f t="shared" si="0"/><v>0<"#,
        )
        .replace("<f>SUM(B$3:B4)</f><v>30<", "<f>SUM(B$3:B4)</f><v>10<")
        .replace("<f>SUM(B3:B4)</f><v>30<", "<f>SUM(B3:B4)</f><v>10<")
        .replace("<f>B5*2</f><v>60<", "<f>B5*2</f><v>20<")
        .replace("<f>B4</f><v>20<", "<f>B4</f><v>0<")
        .replace("Orders[Net])</f><v>30<", "Orders[Net])</f><v>10<")
        .replace("<f>SUM(C3:C4)</f><v>60<", "<f>SUM(C3:C4)</f><v>20<");
    let file = with_table(&rows, ORDERS_TABLE, "");
    let done = change(
        &file,
        r#"{ "heseb": 1, "tables": { "Orders": { "add": [["Lamp", 5]] } } }"#,
    );
    let parts = unzip(&done.xlsx);
    let sheet = text(&parts, "xl/worksheets/sheet2.xml");
    assert_eq!(cell(&sheet, "B4"), r#"<c r="B4" s="1"><v>5</v></c>"#);
    assert!(cell(&sheet, "C4").contains("<v>10</v>"), "{sheet}");
    assert!(cell(&sheet, "B5").contains("<v>15</v>"), "{sheet}");
    assert!(text(&parts, "xl/tables/table1.xml").contains(r#"ref="A2:D5""#));
    let done = change(
        &file,
        r#"{ "heseb": 1, "tables": { "Orders": { "add": [["Lamp", 5], ["Sofa", 6]] } } }"#,
    );
    let sheet = text(&unzip(&done.xlsx), "xl/worksheets/sheet2.xml");
    assert_eq!(
        cell(&sheet, "B5"),
        r#"<c r="B5"><v>6</v></c>"#.replace("\"B5\"", "\"B5\" s=\"1\"")
    );
    assert!(cell(&sheet, "B6").contains("<v>21</v>"), "{sheet}");
}

#[test]
fn dates_in_new_rows_of_a_table() {
    let rows = r#"<row r="1"><c r="A1" t="inlineStr"><is><t>Day</t></is></c></row><row r="2"><c r="A2" s="1"><v>46000</v></c></row>"#;
    let table = r#"<table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" id="1" name="Days" displayName="Days" ref="A1:A2"><tableColumns count="1"><tableColumn id="1" name="Day"/></tableColumns></table>"#;
    let file = with_table(rows, table, "");
    let add = r#"{ "heseb": 1, "tables": { "Days": { "add": [[{ "date": "2026-01-31" }], ["2026-02-01"]] } } }"#;
    let first = change(&file, add);
    let sheet = text(&unzip(&first.xlsx), "xl/worksheets/sheet2.xml");
    assert_eq!(cell(&sheet, "A3"), r#"<c r="A3" s="2"><v>46053</v></c>"#);
    assert!(cell(&sheet, "A4").contains("2026-02-01"), "{sheet}");
    // Now the column ends with a date, and a text that is one becomes one.
    let one = change(&file, &add.replace(r#", ["2026-02-01"]"#, ""));
    let two = change(
        &one.xlsx,
        r#"{ "heseb": 1, "tables": { "Days": { "add": [["2026-02-01"], ["soon"]] } } }"#,
    );
    let sheet = text(&unzip(&two.xlsx), "xl/worksheets/sheet2.xml");
    assert_eq!(cell(&sheet, "A4"), r#"<c r="A4" s="2"><v>46054</v></c>"#);
    assert!(
        two.warnings
            .iter()
            .any(|w| w.message.contains("not a date")),
        "{:?}",
        two.warnings
    );
}

#[test]
fn rows_that_cannot_be_added() {
    let file = with_table(ORDERS, ORDERS_TABLE, "");
    let says = |file: &[u8], tables: &str, more: &str, what: &str| {
        let got = problems(
            file,
            &format!(r#"{{ "heseb": 1, "tables": {tables}{more} }}"#),
        );
        assert!(got.contains(what), "{what}: {got}");
    };
    let one = r#"{ "Orders": { "add": [["a", 1]] } }"#;
    says(
        &file,
        r#"{ "Order": { "add": [[1]] } }"#,
        "",
        "no table \"Order\"",
    );
    says(
        &file,
        r#"{ "Orders": { "add": [[1]] }, "orders": { "add": [[1]] } }"#,
        "",
        "named twice",
    );
    says(
        &file,
        r#"{ "Orders": { "add": [{ "Nett": 1 }] } }"#,
        "",
        "no column \"Nett\"",
    );
    says(
        &file,
        r#"{ "Orders": { "add": [[1, 2, 3]] } }"#,
        "",
        "calculated by its formula",
    );
    says(
        &file,
        r#"{ "Orders": { "add": [[1, 2, null, null, 5]] } }"#,
        "",
        "has 5 cells",
    );
    says(&file, r#"{ "Orders": { "add": [7] } }"#, "", "a row");
    says(
        &file,
        one,
        r#", "cells": { "Data": { "B6": 1 } }"#,
        "B6 is taken by the rows",
    );
    // Rows put in would cut through what keeps together.
    let cut = with_table(
        &ORDERS
            .replace(
                r#"<c r="F5">"#,
                r#"<c r="E5"><f t="array" ref="E5:E12">F3:F10</f><v>1</v></c><c r="F5">"#,
            )
            .replace("r=\"9\"", "r=\"7\"")
            .replace("A9", "A7"),
        ORDERS_TABLE,
        "",
    );
    let two = r#"{ "Orders": { "add": [[1], [1]] } }"#;
    says(
        &cut,
        two,
        "",
        "cut through the cells that one formula fills in E5:E12",
    );
    let end = with_table(
        &format!("{ORDERS}<row r=\"1048576\"><c r=\"H1048576\"><v>1</v></c></row>"),
        ORDERS_TABLE,
        "",
    );
    let five = r#"{ "Orders": { "add": [[1], [1], [1], [1], [1]] } }"#;
    says(&end, five, "", "would move below row 1048576");
    let note = with_table_and(
        ORDERS,
        ORDERS_TABLE,
        "",
        &[(
            "xl/comments1.xml",
            r#"<comments xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><commentList><comment ref="B5" authorId="0"/></commentList></comments>"#,
        )],
    );
    says(&note, one, "", "has a note");
    let odd = with_table(&ORDERS.replace("SUM(B$3:B4)", "SUM((("), ORDERS_TABLE, "");
    says(
        &odd,
        one,
        "",
        "cannot carry on the formula of the column \"Sum\"",
    );
}

#[test]
fn formulas_of_a_column_heseb_does_not_know_are_carried_on() {
    let rows = ORDERS.replace("SUM(B$3:B4)", "CUBEVALUE(\"a\",B4)");
    let done = change(
        &with_table(&rows, ORDERS_TABLE, ""),
        r#"{ "heseb": 1, "tables": { "Orders": { "add": [["a", 1]] } } }"#,
    );
    let sheet = text(&unzip(&done.xlsx), "xl/worksheets/sheet2.xml");
    assert_eq!(
        cell(&sheet, "D5"),
        r#"<c r="D5"><f>CUBEVALUE("a",B5)</f></c>"#
    );
    assert_eq!(
        cell(&sheet, "D4"),
        r#"<c r="D4"><f>CUBEVALUE("a",B4)</f><v>30</v></c>"#
    );
    assert_eq!(done.left_to_excel, 1);
    // The same for one it does not calculate as the file says.
    let rows = ORDERS.replace("<f>SUM(B$3:B4)</f><v>30</v>", "<f>SUM(B$3:B4)</f><v>31</v>");
    let done = change(
        &with_table(&rows, ORDERS_TABLE, ""),
        r#"{ "heseb": 1, "tables": { "Orders": { "add": [["a", 1]] } } }"#,
    );
    let sheet = text(&unzip(&done.xlsx), "xl/worksheets/sheet2.xml");
    assert_eq!(cell(&sheet, "D5"), r#"<c r="D5"><f>SUM(B$3:B5)</f></c>"#);
}

#[test]
fn formulas_stored_by_a_new_excel_in_one_cell_are_calculated() {
    let rows = r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>3</v></c><c r="C1" cm="1"><f t="array" ref="C1">SUM(A1:A2*B1:B2)</f><v>11</v></c><c r="D1"><f>C1+1</f><v>12</v></c></row><row r="2"><c r="A2"><v>2</v></c><c r="B2"><v>4</v></c></row>"#;
    let (sheet, done) = data_after(&with_data(rows, ""), r#"{ "A1": 2 }"#);
    assert_eq!(
        cell(&sheet, "C1"),
        r#"<c r="C1" cm="1"><f t="array" ref="C1">SUM(A1:A2*B1:B2)</f><v>14</v></c>"#
    );
    assert!(cell(&sheet, "D1").contains("<v>15</v>"), "{sheet}");
    assert!(
        !done
            .warnings
            .iter()
            .any(|w| w.message.contains("no stored result"))
    );
}

#[test]
fn new_formulas_that_cannot_be_calculated_are_stored_as_arrays() {
    let rows = r#"<row r="1"><c r="A1"><v>1</v></c></row>"#;
    let file = with_settings(
        rows,
        r#"<definedName name="Rel">Data!A1:A3</definedName>"#,
        "",
    );
    let (sheet, _) = data_after(&file, r#"{ "F1": { "formula": "=SUM(Rel*2)" } }"#);
    assert_eq!(
        cell(&sheet, "F1"),
        r#"<c r="F1"><f t="array" ref="F1">SUM(Rel*2)</f></c>"#
    );
    let shown = with_settings(rows, "", r#"<calcPr fullPrecision="0"/>"#);
    let (sheet, done) = data_after(
        &shown,
        r#"{ "F1": { "formula": "=UNIQUE(A1:A9)" }, "G1": { "formula": "=SUM(A1:A9)" } }"#,
    );
    assert!(cell(&sheet, "F1").contains("t=\"array\""), "{sheet}");
    assert!(!cell(&sheet, "G1").contains("t=\"array\""), "{sheet}");
    let said = done
        .warnings
        .iter()
        .filter(|w| w.message.contains("fills several cells"));
    assert_eq!(
        said.map(|w| w.path.as_str()).collect::<Vec<_>>(),
        ["/cells/Data/F1"]
    );
}

#[test]
fn index_takes_whole_ranges_only_to_pick_from() {
    let row = |f: &str| {
        format!(
            r#"<row r="1"><c r="A1"><v>7</v></c><c r="B1"><v>1</v></c><c r="C1"><v>2</v></c><c r="F1"><f>{f}</f></c></row><row r="2"><c r="F2"><f>{f}</f></c></row>"#
        )
    };
    let (sheet, _) = data_after(
        &with_data(&row("INDEX(A1:A5,MATCH(1,(B1:B5=1)*(C1:C5=2),0))"), ""),
        r#"{ "A1": 8 }"#,
    );
    // What a plain MATCH looks through in a comparison is left to Excel.
    for c in ["F1", "F2"] {
        assert!(!cell(&sheet, c).contains("<v>"), "{sheet}");
    }
    let (sheet, _) = data_after(&with_data(&row("SUM(ROW(A1:A3))"), ""), r#"{ "A1": 8 }"#);
    assert!(!cell(&sheet, "F1").contains("<v>"), "{sheet}");
    let (sheet, _) = data_after(
        &with_data(&row("INDEX(A1:A5,MATCH(1,B1:B5,0))"), ""),
        r#"{ "A1": 8 }"#,
    );
    assert!(cell(&sheet, "F1").contains("<v>8</v>"), "{sheet}");
}

/// Adds rows to the table on the second sheet and gives that sheet, all
/// parts and the warnings.
fn grown(
    file: &[u8],
    tables: &str,
) -> (String, std::collections::BTreeMap<String, Vec<u8>>, Edited) {
    let done = change(file, &format!(r#"{{ "heseb": 1, "tables": {tables} }}"#));
    let parts = unzip(&done.xlsx);
    (text(&parts, "xl/worksheets/sheet2.xml"), parts, done)
}

fn warned(done: &Edited, what: &str) -> bool {
    done.warnings.iter().any(|w| w.message.contains(what))
}

/// A table of shares in A1:C4, its totals in row 5, and what stands beside.
const SHARES: &str = r#"<row r="1"><c r="A1" t="inlineStr"><is><t>Name</t></is></c><c r="B1" t="inlineStr"><is><t>Part</t></is></c><c r="C1" t="inlineStr"><is><t>Share</t></is></c></row><row r="2"><c r="A2"><v>1</v></c><c r="B2"><v>1</v></c><c r="C2"><f>B2/B5</f><v>0.25</v></c><c r="E2"><f>SUM(B$2:B2)</f><v>1</v></c><c r="F2"><f>B2/SUM(B2:B4)</f><v>0.25</v></c></row><row r="3"><c r="A3"><v>2</v></c><c r="B3"><v>1</v></c><c r="C3"><f>B3/B5</f><v>0.25</v></c><c r="E3"><f>SUM(B$2:B3)</f><v>2</v></c><c r="F3"><f>B3/SUM(B2:B4)</f><v>0.25</v></c></row><row r="4"><c r="A4"><v>3</v></c><c r="B4"><v>2</v></c><c r="C4"><f>B4/B5</f><v>0.5</v></c><c r="E4"><f>SUM(B$2:B4)</f><v>4</v></c><c r="F4"><f>B4/SUM(B2:B4)</f><v>0.5</v></c></row><row r="5"><c r="B5"><f>SUM(B2:B4)</f><v>4</v></c></row>"#;

const SHARES_TABLE: &str = r#"<table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" id="1" name="Shares" displayName="Shares" ref="A1:C5" totalsRowCount="1"><tableColumns count="3"><tableColumn id="1" name="Name"/><tableColumn id="2" name="Part" totalsRowFunction="custom"><totalsRowFormula>SUM(B2:B4)</totalsRowFormula></tableColumn><tableColumn id="3" name="Share"/></tableColumns></table>"#;

#[test]
fn references_without_dollars_follow_or_go_along() {
    let file = with_table(SHARES, SHARES_TABLE, "");
    let (sheet, _, done) = grown(&file, r#"{ "Shares": { "add": [[4, 4], [5, 8]] } }"#);
    let is =
        |at: &str, inner: &str| assert_eq!(cell(&sheet, at), format!("<c r=\"{at}\">{inner}</c>"));
    // Every row names the same totals, which have moved; so do the new rows.
    is("C2", "<f>B2/B7</f><v>0.0625</v>");
    is("C4", "<f>B4/B7</f><v>0.125</v>");
    is("C5", "<f>B5/B7</f><v>0.25</v>");
    is("C6", "<f>B6/B7</f><v>0.5</v>");
    is("B7", "<f>SUM(B2:B6)</f><v>16</v>");
    // Sums up to the own row stay what they are, beside the table as well.
    is("E4", "<f>SUM(B$2:B4)</f><v>4</v>");
    is("F2", "<f>B2/SUM(B2:B6)</f><v>0.0625</v>");
    is("F4", "<f>B4/SUM(B2:B6)</f><v>0.125</v>");
    // Only the other sheet has formulas worth a word.
    let holds = |w: &&heseb::Problem| w.message.starts_with("the workbook holds");
    let held = done.warnings.iter().filter(holds).count();
    assert_eq!(done.warnings.len() - held, 1, "{:?}", done.warnings);
    assert!(!warned(&done, "reference"), "{:?}", done.warnings);
}

#[test]
fn a_table_of_one_row_grows() {
    let rows = r#"<row r="1"><c r="A1" t="inlineStr"><is><t>Name</t></is></c><c r="B1" t="inlineStr"><is><t>Part</t></is></c><c r="C1" t="inlineStr"><is><t>Share</t></is></c></row><row r="2"><c r="A2"><v>1</v></c><c r="B2"><v>4</v></c><c r="C2"><f>B2/B3</f><v>1</v></c><c r="E2"><f>SUM(A2:B2)</f><v>5</v></c></row><row r="3"><c r="B3"><f>SUM(B2)</f><v>4</v></c><c r="C3"><f>SUM(C2:C2)</f><v>1</v></c></row><row r="9"><c r="E9"><f>B2*2</f><v>8</v></c><c r="F9"><f>SUM(B2)</f><v>4</v></c><c r="G9"><f>SUM(B2:B2)</f><v>4</v></c></row>"#;
    let table = SHARES_TABLE
        .replace("A1:C5", "A1:C3")
        .replace("SUM(B2:B4)", "SUM(B2)");
    let chart = r#"<c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:ser><c:tx><c:strRef><c:f>Data!$B$1</c:f></c:strRef></c:tx><c:cat><c:numRef><c:f>Data!$A$2</c:f></c:numRef></c:cat><c:val><c:numRef><c:f>Data!$B$2</c:f><c:extLst><c:ext><c15:formulaRef xmlns:c15="x"><c15:sqref>Data!$B$2</c15:sqref></c15:formulaRef></c:ext></c:extLst></c:numRef></c:val></c:ser><c:ser><c:tx><c:strRef><c:f>Data!$A$2</c:f></c:strRef></c:tx><c:val><c:numRef><c:f>Data!$A$2:$B$2</c:f></c:numRef></c:val></c:ser></c:chart>"#;
    let mut parts = table_parts(rows, &table, "", &[("xl/odd/one.xml", chart)]);
    for p in &mut parts {
        let all = String::from_utf8_lossy(&p.1).into_owned();
        if p.0 == "xl/workbook.xml" {
            p.1 = all
                .replace("Data!$B$3:$B$4", "Data!$B$2")
                .replace("Data!$B$5", "Data!$B$2:$B$2")
                .into_bytes();
        } else if p.0 == "[Content_Types].xml" {
            p.1 = all
                .replace("</Types>", r#"<Override PartName="/xl/odd/one.xml" ContentType="application/vnd.openxmlformats-officedocument.drawingml.chart+xml"/></Types>"#)
                .into_bytes();
        }
    }
    let (sheet, parts, done) = grown(&zip_of(&parts), r#"{ "Shares": { "add": [[2, 12]] } }"#);
    let is =
        |at: &str, inner: &str| assert_eq!(cell(&sheet, at), format!("<c r=\"{at}\">{inner}</c>"));
    is("C2", "<f>B2/B4</f><v>0.25</v>");
    is("C3", "<f>B3/B4</f><v>0.75</v>");
    is("B4", "<f>SUM(B2:B3)</f><v>16</v>");
    is("C4", "<f>SUM(C2:C3)</f><v>1</v>");
    is("E2", "<f>SUM(A2:B2)</f><v>5</v>");
    is("E9", "<f>B2*2</f><v>8</v>");
    is("F9", "<f>SUM(B2)</f><v>4</v>");
    is("G9", "<f>SUM(B2:B3)</f><v>16</v>");
    // Found by what the file says it is; its data follow, its names do not.
    let chart = text(&parts, "xl/odd/one.xml");
    for f in [
        "<c:cat><c:numRef><c:f>Data!$A$2:$A$3<",
        "<c:val><c:numRef><c:f>Data!$B$2:$B$3<",
        "<c:strRef><c:f>Data!$A$2<",
        "<c15:sqref>Data!$B$2:$B$3<",
        "<c:val><c:numRef><c:f>Data!$A$2:$B$2<",
    ] {
        assert!(chart.contains(f), "{f}: {chart}");
    }
    let book = text(&parts, "xl/workbook.xml");
    assert!(book.contains("\"Nets\">Data!$B$2<"), "{book}");
    assert!(book.contains("\"Total\">Data!$B$2:$B$3<"), "{book}");
    assert!(text(&parts, "xl/tables/table1.xml").contains("<totalsRowFormula>SUM(B2:B3)<"));
    // The name, and the sum far below.
    assert!(
        warned(&done, "2 reference(s) name one cell"),
        "{:?}",
        done.warnings
    );
}

#[test]
fn rules_links_and_fields_follow_a_table() {
    let rules = r##"<conditionalFormatting sqref="B3:B4"><cfRule type="colorScale" priority="1"><colorScale><cfvo type="min"/><cfvo type="formula" val="$B$5"/><color rgb="FF000000"/><color rgb="FFFFFFFF"/></colorScale></cfRule></conditionalFormatting><conditionalFormatting sqref="H1"><cfRule type="expression" priority="2"><formula>B5&gt;SUM(B3:B4)</formula></cfRule></conditionalFormatting><conditionalFormatting sqref="H1:H4"><cfRule type="expression" priority="3"><formula>B5&gt;1</formula></cfRule></conditionalFormatting><hyperlinks><hyperlink ref="H1" location="Data!B5"/><hyperlink ref="H2" location="no such place"/></hyperlinks><extLst><ext><x14:conditionalFormattings xmlns:x14="u" xmlns:xm="v"><x14:conditionalFormatting><x14:cfRule type="expression"><xm:f>B5&gt;1</xm:f></x14:cfRule><xm:sqref>H2</xm:sqref></x14:conditionalFormatting><x14:conditionalFormatting><x14:cfRule type="expression"><xm:f>B5&gt;2</xm:f></x14:cfRule><xm:sqref>H2:H3</xm:sqref></x14:conditionalFormatting></x14:conditionalFormattings></ext></extLst>"##;
    let mut parts = table_parts(
        ORDERS,
        ORDERS_TABLE,
        rules,
        &[(
            "xl/ctrlProps/ctrlProp1.xml",
            r#"<formControlPr xmlns="u" objectType="Drop" fmlaLink="$H$9" fmlaRange="$A$3:$A$4"/>"#,
        )],
    );
    for p in &mut parts {
        if p.0 == "xl/worksheets/_rels/sheet2.xml.rels" {
            p.1 = String::from_utf8_lossy(&p.1)
                .replace("</Relationships>", &format!(r#"<Relationship Id="rId9" Type="{REL}/ctrlProp" Target="../ctrlProps/ctrlProp1.xml"/></Relationships>"#))
                .into_bytes();
        }
    }
    let (sheet, parts, done) = grown(&zip_of(&parts), r#"{ "Orders": { "add": [["a", 1]] } }"#);
    for part in [
        r#"<cfvo type="formula" val="$B$6"/>"#,
        "<formula>B6&gt;SUM(B3:B5)</formula>",
        // For several rows it means another cell in each.
        "<formula>B5&gt;1</formula>",
        r#"location="Data!B6""#,
        r#"location="no such place""#,
        "<xm:f>B6&gt;1</xm:f>",
        "<xm:f>B5&gt;2</xm:f>",
    ] {
        assert!(sheet.contains(part), "{part}: {sheet}");
    }
    assert!(
        warned(&done, "2 reference(s) in rules"),
        "{:?}",
        done.warnings
    );
    assert!(!warned(&done, "cannot be read"), "{:?}", done.warnings);
    let field = text(&parts, "xl/ctrlProps/ctrlProp1.xml");
    assert!(field.contains(r#"fmlaRange="$A$3:$A$5""#), "{field}");
    assert!(field.contains(r#"fmlaLink="$H$9""#), "{field}");
}

#[test]
fn what_hangs_on_a_table_that_grows() {
    let one = r#"{ "Orders": { "add": [["a", 1]] } }"#;
    // Ranges that start with the totals, whole rows, several sheets.
    let rows = ORDERS.replace(
        r#"<c r="A9" t="inlineStr"><is><t>below</t></is></c>"#,
        r#"<c r="E9"><f>SUM(B5:B8)</f><v>30</v></c><c r="F9"><f>SUM(3:4)</f></c><c r="G9"><f>SUM(Invoice:Data!B3:B4)</f></c>"#,
    );
    let (sheet, _, done) = grown(&with_table(&rows, ORDERS_TABLE, ""), one);
    assert_eq!(
        cell(&sheet, "E9"),
        r#"<c r="E9"><f>SUM(B6:B8)</f><v>31</v></c>"#
    );
    assert!(
        warned(&done, "2 reference(s) name whole rows"),
        "{:?}",
        done.warnings
    );
    // A data table that puts its input into the totals.
    let rows = ORDERS.replace(
        r#"<c r="A9" t="inlineStr"><is><t>below</t></is></c>"#,
        r#"<c r="F9"><f t="dataTable" ref="F9:F10" dt2D="0" dtr="0" r1="B5"/><v>1</v></c>"#,
    );
    let got = problems(
        &with_table(&rows, ORDERS_TABLE, ""),
        &format!(r#"{{ "heseb": 1, "tables": {one} }}"#),
    );
    assert!(got.contains("puts its inputs into B5"), "{got}");
    // A row that waited for its first content, and a row that is hidden.
    let rows = r#"<row r="1"><c r="A1" t="inlineStr"><is><t>Day</t></is></c></row><row r="2" hidden="1"/>"#;
    let table = r#"<table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" id="1" name="Days" displayName="Days" ref="A1:A2" insertRow="1"><tableColumns count="1"><tableColumn id="1" name="Day"/></tableColumns></table>"#;
    let (_, parts, done) = grown(
        &with_table(rows, table, ""),
        r#"{ "Days": { "add": [[1]] } }"#,
    );
    let table = text(&parts, "xl/tables/table1.xml");
    assert!(
        table.contains(r#"ref="A1:A2""#) && table.contains(r#"insertRow="0""#),
        "{table}"
    );
    assert!(warned(&done, "rows that are hidden"), "{:?}", done.warnings);
    // A picture with a size but no second corner, four rows high.
    let drawing = r#"<xdr:wsDr xmlns:xdr="d"><xdr:oneCellAnchor><xdr:from><xdr:col>1</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>2</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from><xdr:ext cx="609600" cy="HIGH"/><xdr:sp/></xdr:oneCellAnchor></xdr:wsDr>"#;
    for (high, over) in [("762000", true), ("571500", false)] {
        let mut parts = table_parts(
            ORDERS,
            ORDERS_TABLE,
            "",
            &[("xl/drawings/drawing9.xml", &drawing.replace("HIGH", high))],
        );
        for p in &mut parts {
            if p.0 == "xl/worksheets/_rels/sheet2.xml.rels" {
                p.1 = String::from_utf8_lossy(&p.1)
                    .replace("</Relationships>", &format!(r#"<Relationship Id="rId9" Type="{REL}/drawing" Target="../drawings/drawing9.xml"/></Relationships>"#))
                    .into_bytes();
            }
        }
        let (_, _, done) = grown(&zip_of(&parts), one);
        assert_eq!(
            warned(&done, "lie over the new rows"),
            over,
            "{:?}",
            done.warnings
        );
    }
}

#[test]
fn carried_formulas_keep_what_they_say_of_themselves() {
    let rows = r#"<row r="1"><c r="A1" t="inlineStr"><is><t>N</t></is></c><c r="B1" t="inlineStr"><is><t>M</t></is></c></row><row r="2"><c r="A2"><v>2</v></c><c r="B2" cm="1"><f t="array" ref="B2">SUM(A2*{1,2})</f><v>6</v></c></row><row r="3"><c r="A3"><v>3</v></c><c r="B3" cm="1"><f t="array" ref="B3">SUM(A3*{1,2})</f></c></row>"#;
    let table = r#"<table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" id="1" name="T" displayName="T" ref="A1:B3"><tableColumns count="2"><tableColumn id="1" name="N"/><tableColumn id="2" name="M"/></tableColumns></table>"#;
    let (sheet, _, done) = grown(&with_table(rows, table, ""), r#"{ "T": { "add": [[4]] } }"#);
    assert_eq!(
        cell(&sheet, "B4"),
        r#"<c r="B4" cm="1"><f t="array" ref="B4">SUM(A4*{1,2})</f><v>12</v></c>"#
    );
    // The last row had no result to compare with.
    assert_eq!(done.unchecked, 2, "{:?}", done.warnings);
}

#[test]
fn times_in_new_rows_of_a_table() {
    let rows = r#"<row r="1"><c r="A1" t="inlineStr"><is><t>Day</t></is></c><c r="B1" t="inlineStr"><is><t>From</t></is></c></row><row r="2"><c r="A2"><v>46000</v></c><c r="B2"><v>0.5</v></c></row>"#;
    let table = r#"<table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" id="1" name="Days" displayName="Days" ref="A1:B2"><tableColumns count="2"><tableColumn id="1" name="Day"/><tableColumn id="2" name="From"/></tableColumns></table>"#;
    let first = change(
        &with_table(rows, table, ""),
        r#"{ "heseb": 1, "tables": { "Days": { "add": [[{ "date": "2026-01-31" }, { "time": "08:00" }]] } } }"#,
    );
    let (sheet, _, done) = grown(
        &first.xlsx,
        r#"{ "Days": { "add": [["2026-02-01", "12:00"], ["12:00", "36:00"]] } }"#,
    );
    assert!(cell(&sheet, "A4").contains("<v>46054</v>"), "{sheet}");
    assert!(cell(&sheet, "B4").contains("<v>0.5</v>"), "{sheet}");
    // A time without a day is no date.
    assert!(cell(&sheet, "A5").contains(">12:00<"), "{sheet}");
    assert!(cell(&sheet, "B5").contains("<v>1.5</v>"), "{sheet}");
    assert!(warned(&done, "not a date"), "{:?}", done.warnings);
}

#[test]
fn what_is_left_and_running_totals_follow_a_table() {
    // B2:B$4, B3:B$4 and B4:B$4 beside the table: what is left from there.
    let left = [("2", 4), ("3", 3), ("4", 2)];
    let rows = left.iter().fold(SHARES.to_owned(), |s, (r, v)| {
        let at = s.find(&format!("<c r=\"E{r}\">")).unwrap();
        let end = at + s[at..].find("</c>").unwrap();
        let new = format!("<c r=\"E{r}\"><f>SUM(B{r}:B$4)</f><v>{v}</v>");
        format!("{}{new}{}", &s[..at], &s[end..])
    });
    // Running totals below, and one sum of everything.
    let rows = format!(
        "{rows}<row r=\"20\"><c r=\"E20\"><f>SUM(B$2:B2)</f></c></row><row r=\"21\"><c r=\"E21\"><f>SUM(B$2:B3)</f></c></row><row r=\"22\"><c r=\"E22\"><f>SUM(B$2:B4)</f></c></row><row r=\"23\"><c r=\"E23\"><f>SUM(B2:B4)</f></c></row>"
    );
    let file = with_table(&rows, SHARES_TABLE, "");
    let (sheet, _, done) = grown(&file, r#"{ "Shares": { "add": [[4, 4], [5, 8]] } }"#);
    let is = |at: &str, f: &str, v: &str| {
        let c = cell(&sheet, at);
        assert!(c.contains(&format!("<f>{f}</f><v>{v}</v>")), "{c}");
    };
    is("E2", "SUM(B2:B$6)", "16");
    is("E3", "SUM(B3:B$6)", "15");
    is("E4", "SUM(B4:B$6)", "14");
    is("E22", "SUM(B$2:B4)", "4");
    is("E23", "SUM(B2:B6)", "16");
    assert!(!warned(&done, "reference"), "{:?}", done.warnings);

    // In a column of the table the new rows go on with it.
    let rows = left.iter().fold(SHARES.to_owned(), |s, (r, v)| {
        let share = if *r == "4" { "0.5" } else { "0.25" };
        s.replace(
            &format!("B{r}/B5</f><v>{share}</v>"),
            &format!("SUM(B{r}:B$4)</f><v>{v}</v>"),
        )
    });
    let file = with_table(&rows, SHARES_TABLE, "");
    let (sheet, _, _) = grown(&file, r#"{ "Shares": { "add": [[4, 4], [5, 8]] } }"#);
    for (at, f, v) in [
        ("C3", "SUM(B3:B$6)", "15"),
        ("C5", "SUM(B5:B$6)", "12"),
        ("C6", "SUM(B6:B$6)", "8"),
    ] {
        let c = cell(&sheet, at);
        assert!(c.contains(&format!("<f>{f}</f><v>{v}</v>")), "{c}");
    }
}

#[test]
fn the_printed_area_takes_in_tables_side_by_side() {
    let table = |name: &str, at: &str| {
        format!(
            r#"{{ "name": "{name}", "at": "{at}", "columns": [{{ "name": "x" }}, {{ "name": "y" }}], "rows": [["a", 1], ["b", 2]] }}"#
        )
    };
    let json = format!(
        r#"{{ "heseb": 1, "sheets": [{{ "name": "S", "tables": [{}, {}], "print": {{ "area": "A1:E3" }} }}] }}"#,
        table("Left", "A1"),
        table("Right", "D1")
    );
    let book = heseb::render(&json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    let edit = r#"{ "heseb": 1, "tables": { "Left": { "add": [["c", 3]] }, "Right": { "add": [["c", 3], ["d", 4], ["e", 5]] } } }"#;
    let parts = unzip(&change(&book.xlsx, edit).xlsx);
    let wb = text(&parts, "xl/workbook.xml");
    assert!(wb.contains("S!$A$1:$E$6<"), "{wb}");
}

#[test]
fn new_rows_come_from_data() {
    let file = with_table(SHARES, SHARES_TABLE, "");
    let edit = |json: &str, data: Option<&str>| {
        heseb::edit::edit_with_data(&file, json, data, &Limits::default())
    };
    let json = r#"{ "heseb": 1, "data": { "new": [{ "x": 9 }] },
        "tables": { "shares": { "from": "new", "fields": { "Part": "amount" } } } }"#;
    let data = r#"{ "new": { "columns": ["amount", "NAME", "other"], "rows": [[4, 4, "x"], [8, null, "y"]] } }"#;
    let done = edit(json, Some(data)).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(done.rows_added, 2);
    let sheet = text(&unzip(&done.xlsx), "xl/worksheets/sheet2.xml");
    assert_eq!(cell(&sheet, "A5"), "<c r=\"A5\"><v>4</v></c>");
    assert_eq!(cell(&sheet, "C6"), "<c r=\"C6\"><f>B6/B7</f><v>0.5</v></c>");
    assert!(warned(
        &done,
        "nothing for 1 column(s) of the table \"shares\": Share"
    ));

    let error = |json: &str, data: Option<&str>| match edit(json, data) {
        Ok(_) => panic!("expected problems for {json}"),
        Err(e) => e.to_string(),
    };
    for (change, want) in [
        (r#"{ "from": "nwe" }"#, "there is no data named \"nwe\""),
        (r#"{ "from": "new" }"#, "no column of the data"),
        (r#"{ "from": "new", "add": [[1]] }"#, "not from both"),
        (
            r#"{ "fields": { "Part": "x" } }"#,
            "belongs to rows from data",
        ),
        (
            r#"{ "from": "new", "fields": { "Prat": "x" } }"#,
            "has no column \"Prat\"",
        ),
        (
            r#"{ "from": "new", "fields": { "Part": "y" } }"#,
            "the data has no column \"y\"",
        ),
    ] {
        let json = format!(
            r#"{{ "heseb": 1, "data": {{ "new": [{{ "x": 9 }}] }}, "tables": {{ "Shares": {change} }} }}"#
        );
        let e = error(&json, None);
        assert!(e.contains(want), "{e}");
    }
    let e = error(json, Some("[1]"));
    assert!(e.contains("/data: the data handed over is"), "{e}");
    let e = error(json, Some("{"));
    assert!(e.contains("not valid JSON"), "{e}");
}

/// What stands below the table of [`SHARES`]: a second table, a merged cell,
/// formulas that name it from above, below and the other sheet.
const BELOW: &str = r#"<row r="7" ht="30" customHeight="1" s="1" customFormat="1"><c r="A7" s="1" t="inlineStr"><is><t>Notes</t></is></c></row><row r="8"><c r="A8" t="inlineStr"><is><t>k</t></is></c><c r="B8" t="inlineStr"><is><t>v</t></is></c><c r="H8"><f t="shared" ref="H8:H9" si="3">B9+1</f><v>8</v></c></row><row r="9"><c r="A9"><v>1</v></c><c r="B9"><v>7</v></c><c r="H9"><f t="shared" si="3"/><v>1</v></c></row><row r="12"><c r="A12"><f>SUM(B9:B9)+B5</f><v>11</v></c><c r="B12"><f t="array" ref="B12:B13">B9:B10*2</f><v>14</v></c><c r="C12"><f>ROW()</f><v>12</v></c></row><row r="13"><c r="B13"><v>0</v></c></row>"#;

#[test]
fn what_stands_below_a_table_moves_down() {
    let rows = SHARES
        .replace("<f>SUM(B$2:B2)</f><v>1</v>", "<f>SUM(B2:B20)</f><v>15</v>")
        .replace("<f>SUM(B$2:B3)</f><v>2</v>", "<f>$B$9</f><v>7</v>");
    let rules = r##"<mergeCells count="1"><mergeCell ref="A7:C7"/></mergeCells><conditionalFormatting sqref="B9:B10 D1"><cfRule type="expression" priority="1"><formula>B9&gt;$B$9</formula></cfRule></conditionalFormatting><dataValidations count="1"><dataValidation type="list" sqref="G2"><formula1>$A$8:$A$9</formula1></dataValidation></dataValidations><hyperlinks><hyperlink ref="A12" location="B9"/></hyperlinks><rowBreaks count="2"><brk id="3" max="16383"/><brk id="11" max="16383"/></rowBreaks>"##;
    let drawing = r#"<xdr:wsDr xmlns:xdr="d"><xdr:twoCellAnchor><xdr:from><xdr:col>1</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>13</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from><xdr:to><xdr:col>2</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>20</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to><xdr:sp textlink="Data!$B$9"/></xdr:twoCellAnchor><xdr:twoCellAnchor editAs="oneCell"><xdr:from><xdr:row>2</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from><xdr:to><xdr:row>8</xdr:row><xdr:rowOff>5</xdr:rowOff></xdr:to><xdr:sp/></xdr:twoCellAnchor><xdr:twoCellAnchor><xdr:from><xdr:row>2</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from><xdr:to><xdr:row>6</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to><xdr:sp/></xdr:twoCellAnchor></xdr:wsDr>"#;
    let note = r#"<comments xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><authors><author>a</author></authors><commentList><comment ref="A2" authorId="0"><text/></comment><comment ref="B9" authorId="0"><text/></comment></commentList></comments>"#;
    let boxes = r##"<xml xmlns:v="v" xmlns:x="x"><v:shape><x:ClientData ObjectType="Note"><x:Anchor>1, 15, 7, 2, 3, 15, 11, 4</x:Anchor><x:Row>8</x:Row><x:Column>1</x:Column></x:ClientData></v:shape></xml>"##;
    let second = r#"<table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" id="2" name="Second" displayName="Second" ref="A8:B10"><autoFilter ref="A8:B10"/><tableColumns count="2"><tableColumn id="1" name="k"/><tableColumn id="2" name="v"/></tableColumns></table>"#;
    let chart = r#"<c:chart xmlns:c="c"><c:val><c15:fullRef xmlns:c15="x"><c15:sqref>Data!$B$9:$B$10</c15:sqref></c15:fullRef></c:val><c:f>Data!$B$9:$B$10</c:f></c:chart>"#;
    let sources = r#"<pivotCacheDefinition xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><cacheSource type="consolidation"><consolidation><rangeSets count="2"><rangeSet ref="A8:B10" sheet="Data"/><rangeSet ref="A1:B4" sheet="Data"/></rangeSets></consolidation></cacheSource></pivotCacheDefinition>"#;
    let mut parts = table_parts(
        &format!("{rows}{BELOW}"),
        SHARES_TABLE,
        rules,
        &[
            ("xl/drawings/drawing9.xml", drawing),
            ("xl/drawings/vmlDrawing9.vml", boxes),
            ("xl/comments1.xml", note),
            ("xl/tables/table2.xml", second),
            ("xl/charts/chart9.xml", chart),
            ("xl/pivotCache/pivotCacheDefinition9.xml", sources),
        ],
    );
    for p in &mut parts {
        let s = String::from_utf8_lossy(&p.1).into_owned();
        p.1 = match p.0.as_str() {
            "xl/worksheets/_rels/sheet2.xml.rels" => s.replace(
                "</Relationships>",
                &format!(
                    r#"<Relationship Id="rId9" Type="{REL}/drawing" Target="../drawings/drawing9.xml"/><Relationship Id="rId8" Type="{REL}/vmlDrawing" Target="../drawings/vmlDrawing9.vml"/><Relationship Id="rId7" Type="{REL}/table" Target="../tables/table2.xml"/></Relationships>"#
                ),
            ),
            "xl/workbook.xml" => s.replace(
                "</definedNames>",
                "<definedName name=\"Low\">Data!$B$9</definedName></definedNames>",
            ),
            _ => continue,
        }
        .into_bytes();
    }
    let file = zip_of(&parts);
    // Two rows for the first table, two for the second, and cells named by
    // where they stood.
    let json = r#"{ "heseb": 1,
        "tables": { "Shares": { "add": [[4, 4], [5, 8]] }, "Second": { "add": [[2, 3], [4, 5], [6, { "formula": "=B9" }]] } },
        "cells": { "Data": { "D12": { "formula": "=B9+B2" }, "J12:J13": 5 } } }"#;
    let done = change(&file, json);
    let parts = unzip(&done.xlsx);
    let sheet = text(&parts, "xl/worksheets/sheet2.xml");
    let has = |at: &str, what: &str| {
        let c = cell(&sheet, at);
        assert!(c.contains(what), "{at}: {c}");
    };
    // Two rows before row 7, two before row 12.
    has("A9", "Notes");
    assert!(
        sheet.contains(r#"<row r="9" ht="30" customHeight="1" s="1" customFormat="1">"#),
        "{sheet}"
    );
    has("B7", "<f>SUM(B2:B6)</f><v>16</v>");
    has("B11", "<v>7</v>");
    has("H10", "<f>B11+1</f><v>8</v>");
    has("H11", "<f>B12+1</f><v>4</v>");
    has("A16", "<f>SUM(B11:B11)+B7</f><v>23</v>");
    has("B16", "<f t=\"array\" ref=\"B16:B17\">B11:B14*2</f>");
    has("C16", "<f>ROW()</f><v>16</v>");
    has("D16", "<f>B11+B2</f><v>8</v>");
    has("J17", "<v>5</v>");
    has("B14", "<f>B11</f><v>7</v>");
    has("E2", "<f>SUM(B2:B24)</f>");
    has("E3", "<f>$B$11</f><v>7</v>");
    for want in [
        r#"<mergeCell ref="A9:C9"/>"#,
        r#"sqref="B11:B14 D1""#,
        "<formula>B11&gt;$B$11</formula>",
        "<formula1>$A$10:$A$11</formula1>",
        r#"<hyperlink ref="A16" location="B11"/>"#,
        r#"<brk id="3" max="16383"/><brk max="16383" id="15"/>"#,
    ] {
        assert!(sheet.contains(want), "{want}: {sheet}");
    }
    let part = |name: &str| text(&parts, name);
    let table = part("xl/tables/table2.xml");
    assert!(
        table.contains("displayName=\"Second\" ref=\"A10:B14\"><autoFilter ref=\"A10:B14\""),
        "{table}"
    );
    assert!(part("xl/comments1.xml").contains("ref=\"B11\""));
    let v = part("xl/drawings/vmlDrawing9.vml");
    assert!(
        v.contains("<x:Anchor>1, 15, 9, 2, 3, 15, 13, 4</x:Anchor><x:Row>10</x:Row>"),
        "{v}"
    );
    let d = part("xl/drawings/drawing9.xml");
    let rows: Vec<&str> = d
        .split("<xdr:row>")
        .skip(1)
        .map(|s| &s[..s.find('<').unwrap()])
        .collect();
    assert_eq!(rows, ["17", "24", "2", "8", "2", "6"]);
    assert!(d.contains("textlink=\"Data!$B$11\""), "{d}");
    let c = part("xl/charts/chart9.xml");
    assert_eq!(c.matches("Data!$B$11:$B$14").count(), 2, "{c}");
    let c = part("xl/pivotCache/pivotCacheDefinition9.xml");
    assert!(
        c.contains("ref=\"A10:B14\"") && c.contains("ref=\"A1:B6\""),
        "{c}"
    );
    assert!(part("xl/workbook.xml").contains("\"Low\">Data!$B$11<"));
    assert!(warned(&done, "2 row(s) were put in above row 7"));
    assert!(warned(&done, "row 12 of the sheet \"Data\""));
    // What the calculator gives for the new file is what is stored.
    let again = change(&done.xlsx, r#"{ "heseb": 1 }"#);
    assert_eq!(again.recalculated, 0, "{:?}", again.warnings);
}

#[test]
fn lists_beside_a_growing_table_keep_their_form() {
    let f = |at: &str, f: &str| format!("<c r=\"{at}\"><f>{f}</f></c>");
    let rows = format!(
        "{SHARES}<row r=\"20\">{}{}{}{}</row><row r=\"22\">{}</row><row r=\"24\">{}{}</row><row r=\"26\">{}{}</row><row r=\"28\">{}</row><row r=\"40\">{}</row>",
        // Running totals side by side, and in every second row.
        f("A20", "SUM(B$2:B3)"),
        f("B20", "SUM(B$2:B4)"),
        f("E20", "SUM(B$2:B2)"),
        f("G20", "SUM(B2:B$4)"),
        f("E22", "SUM(B$2:B3)"),
        f("E24", "SUM(B$2:B4)"),
        f("G24", "SUM(B3:B$4)"),
        f("C26", "SUM(B$2:B4)"),
        f("G26", "SUM(B4:B$4)"),
        f("I28", "SUM(B$2:B4)"),
        f("C40", "SUM(B3:B$4)"),
    );
    // The first of a list has the others below it.
    let rows = format!(
        "{rows}<row r=\"60\">{}</row><row r=\"61\">{}</row>",
        f("C60", "SUM(B3:B$4)"),
        f("C61", "SUM(B4:B$4)"),
    );
    let file = with_table(&rows, SHARES_TABLE, "");
    let (sheet, _, done) = grown(&file, r#"{ "Shares": { "add": [[4, 4], [5, 8]] } }"#);
    for (at, f) in [
        ("A20", "SUM(B$2:B3)"),
        ("B20", "SUM(B$2:B4)"),
        ("E20", "SUM(B$2:B2)"),
        ("E22", "SUM(B$2:B3)"),
        ("E24", "SUM(B$2:B4)"),
        // What is left from each row on.
        ("G20", "SUM(B2:B$6)"),
        ("G24", "SUM(B3:B$6)"),
        ("G26", "SUM(B4:B$6)"),
        // These stand alone: the first means all, the other is told.
        ("I28", "SUM(B$2:B6)"),
        ("C40", "SUM(B3:B$4)"),
        ("C60", "SUM(B3:B$6)"),
        ("C61", "SUM(B4:B$6)"),
    ] {
        let c = cell(&sheet, at);
        assert!(c.contains(&format!("<f>{f}</f>")), "{at}: {c}");
    }
    assert!(warned(&done, "reference"), "{:?}", done.warnings);
}

/// A table in A1:B5 with three rows and totals, and something in A9:B9.
fn small_book(more: &str) -> Vec<u8> {
    let json = format!(
        r#"{{ "heseb": 1, "sheets": [{{ "name": "S", "tables": [{{ "name": "T", "at": "A1", "columns": [{{ "name": "k" }}, {{ "name": "n", "total": "sum" }}], "rows": [["a", 1], ["b", 2], ["c", 3]] }}], "cells": {{ "A9": "x", "B9": 7 {more} }} }}] }}"#
    );
    let r = heseb::render(&json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    r.xlsx
}

#[test]
fn formulas_in_the_instructions_name_what_the_file_had() {
    for (rows, more) in [
        (r#"["d", 4]"#, 1),
        (r#"["d", 4], ["e", 5], ["f", 6], ["g", 7], ["h", 8]"#, 5),
    ] {
        let edit = format!(
            r#"{{ "heseb": 1, "tables": {{ "T": {{ "add": [{rows}] }} }}, "cells": {{ "S": {{
            "H1": {{ "formula": "=B5" }}, "H2": {{ "formula": "=B9" }}, "H3": {{ "formula": "=SUM(B2:B4)" }}, "H4": {{ "formula": "=B4" }} }} }} }}"#
        );
        let done = change(&small_book(""), &edit);
        let s = text(&unzip(&done.xlsx), "xl/worksheets/sheet1.xml");
        let sum: u32 = (1..=3 + more).sum();
        let below = if more > 3 { 9 + more } else { 9 };
        for (at, f, v) in [
            ("H1", format!("B{}", 5 + more), sum),
            ("H2", format!("B{below}"), 7),
            ("H3", format!("SUM(B2:B{})", 4 + more), sum),
            ("H4", "B4".to_owned(), 3),
        ] {
            let c = cell(&s, at);
            assert!(c.contains(&format!("<f>{f}</f><v>{v}</v>")), "{c}");
        }
    }
}

#[test]
fn rules_that_name_their_own_row_give_no_warning() {
    let json = |rule: &str| {
        format!(
            r##"{{ "heseb": 1, "sheets": [{{ "name": "S", "tables": [{{ "name": "T", "at": "A1", "columns": [{{ "name": "k" }}], "rows": [["a"], ["b"]] }}], "cells": {{ "A6": "x" }},
            "conditional": [{{ "range": "E2:E12", "formula": "={rule}", "fill": "#ff0000" }}] }}] }}"##
        )
    };
    for (rule, told) in [("E2=\"Total\"", false), ("E5=1", true), ("$E$5=1", false)] {
        let json = json(&rule.replace('"', "\\\""));
        let book = heseb::render(&json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
        let add = r#"{ "heseb": 1, "tables": { "T": { "add": [["c"], ["d"], ["e"], ["f"]] } } }"#;
        let done = change(&book.xlsx, add);
        assert!(warned(&done, "put in above row"), "{:?}", done.warnings);
        assert_eq!(
            warned(&done, "reference"),
            told,
            "{rule}: {:?}",
            done.warnings
        );
    }
}

#[test]
fn what_looks_for_a_place_in_whole_columns_is_not_kept() {
    let file =
        small_book(r#", "G1": { "formula": "=IF(LEN(PHONETIC(B1))>=0,MATCH(\"x\",A:A,0))" }"#);
    let mut parts: Vec<(String, Vec<u8>)> = unzip(&file).into_iter().collect();
    for p in &mut parts {
        if p.0 == "xl/workbook.xml" {
            let t = String::from_utf8(p.1.clone()).unwrap();
            let new = if t.contains("<workbookPr ") {
                t.replace("<workbookPr ", "<workbookPr date1904=\"1\" ")
            } else {
                t.replace("<workbookPr", "<workbookPr date1904=\"1\"")
            };
            p.1 = new.into_bytes();
        }
    }
    let add =
        r#"{ "heseb": 1, "tables": { "T": { "add": [["d", 1], ["e", 1], ["f", 1], ["g", 1]] } } }"#;
    let done = change(&fixture::zip_of(&parts), add);
    let s = text(&unzip(&done.xlsx), "xl/worksheets/sheet1.xml");
    let c = cell(&s, "G1");
    assert!(c.contains("<f") && !c.contains("<v>9</v>"), "{c}");
}

#[test]
fn a_table_at_the_end_of_the_sheet_stays_whole() {
    let json = r#"{ "heseb": 1, "sheets": [{ "name": "S", "tables": [
        { "name": "T", "at": "A1", "columns": [{ "name": "k" }], "rows": [["a"]] },
        { "name": "U", "at": "C1048574", "columns": [{ "name": "u" }], "rows": [[null], [null]] }],
        "cells": { "A4": "x" } }] }"#;
    let book = heseb::render(json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    let add = r#"{ "heseb": 1, "tables": { "T": { "add": [["b"], ["c"], ["d"]] } } }"#;
    let e = heseb::edit::edit(&book.xlsx, add, &Limits::default()).map(|_| ());
    let e = e.expect_err("no room").to_string();
    assert!(e.contains("no room for more rows"), "{e}");
}

/// A formula of a cell after two rows were added to a table with data in
/// B2:B5 and totals in row 6, with more cells set at the same time.
fn after_growing(file: &str, cells: &str, at: &str) -> (String, Edited) {
    let json = format!(
        r#"{{ "heseb": 1, "sheets": [{{ "name": "S", "tables": [{{ "name": "T", "at": "A1", "columns": [{{ "name": "k" }}, {{ "name": "n", "total": "sum" }}, {{ "name": "m" }}], "rows": [["a", 5, 1], ["b", 2, 1], ["c", 1, 1], ["d", 2, 1]] }}], "cells": {{ {file} }} }}] }}"#
    );
    let book = heseb::render(&json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    let edit = format!(
        r#"{{ "heseb": 1, "tables": {{ "T": {{ "add": [["e", 10], ["f", 7]] }} }}, "cells": {{ "S": {{ {cells} }} }} }}"#
    );
    let done = change(&book.xlsx, &edit);
    let s = text(&unzip(&done.xlsx), "xl/worksheets/sheet1.xml");
    let c = cell(&s, at);
    let f = c.split_once("<f>").and_then(|f| f.1.split_once("</f>"));
    (f.unwrap_or_else(|| panic!("{at}: {c}")).0.to_owned(), done)
}

#[test]
fn lists_in_the_instructions_follow_as_those_of_the_file() {
    let one = |at: &str, f: &str| format!(r#""{at}": {{ "formula": "={f}" }}"#);
    for (file, cells, want) in [
        // Running totals beside the table, below it and in it.
        (
            String::new(),
            one("F2:F5", "SUM(B$2:B2)"),
            vec![("F2", "SUM(B$2:B2)"), ("F5", "SUM(B$2:B5)")],
        ),
        (
            String::new(),
            one("F20:F23", "SUM(B$2:B2)"),
            vec![("F23", "SUM(B$2:B5)")],
        ),
        (
            String::new(),
            one("C2:C5", "SUM(B$2:B2)"),
            vec![("C5", "SUM(B$2:B5)")],
        ),
        // What is left from each row on.
        (
            String::new(),
            one("F2:F5", "SUM(B2:B$5)"),
            vec![
                ("F2", "SUM(B2:B$7)"),
                ("F3", "SUM(B3:B$7)"),
                ("F5", "SUM(B5:B$7)"),
            ],
        ),
        // One by one, and after those of the file.
        (
            String::new(),
            format!("{}, {}", one("F4", "SUM(B$2:B4)"), one("F5", "SUM(B$2:B5)")),
            vec![("F5", "SUM(B$2:B5)")],
        ),
        (
            one("F2:F4", "SUM(B$2:B2)"),
            one("F5", "SUM(B$2:B5)"),
            vec![("F5", "SUM(B$2:B5)")],
        ),
        (
            one("F2:F4", "SUM(B2:B$5)"),
            one("F5", "SUM(B5:B$5)"),
            vec![("F4", "SUM(B4:B$7)"), ("F5", "SUM(B5:B$7)")],
        ),
        // A total is one, alone or in each cell.
        (
            String::new(),
            one("F9", "SUM(B2:B5)"),
            vec![("F9", "SUM(B2:B7)")],
        ),
        (
            String::new(),
            one("F2:F5", "B2/SUM(B$2:B$5)"),
            vec![("F2", "B2/SUM(B$2:B$7)"), ("F5", "B5/SUM(B$2:B$7)")],
        ),
    ] {
        for (at, f) in want {
            assert_eq!(after_growing(&file, &cells, at).0, f, "{cells}: {at}");
        }
    }
}

#[test]
fn formulas_of_the_instructions_that_cannot_follow_are_told() {
    for (f, what) in [("SUM(A2:E5)", "beside it"), ("SUM(2:5)", "whole rows")] {
        let cells = format!(r#""H20": {{ "formula": "={f}" }}"#);
        let (same, done) = after_growing("", &cells, "H20");
        assert_eq!(same, f);
        assert!(warned(&done, what), "{:?}", done.warnings);
    }
    let file = small_book("");
    let add =
        r#"{ "heseb": 1, "tables": { "T": { "add": [["d", { "formula": "=SUM(B2:B4)" }]] } } }"#;
    let s = text(&unzip(&change(&file, add).xlsx), "xl/worksheets/sheet1.xml");
    assert!(cell(&s, "B5").contains("<f>SUM(B2:B4)</f><v>6</v>"), "{s}");
}

#[test]
fn rows_put_in_between_two_blocks_tear_no_rule() {
    for (range, names, told) in [
        ("H20:H22", "H2", false),
        ("H2:H4", "H20", false),
        ("H2:H12", "H4", true),
    ] {
        let json = format!(
            r##"{{ "heseb": 1, "sheets": [{{ "name": "S", "tables": [{{ "name": "T", "at": "A1", "columns": [{{ "name": "k" }}], "rows": [["a"], ["b"]] }}], "cells": {{ "A8": "x" }},
            "conditional": [{{ "range": "{range}", "formula": "={names}>0", "fill": "#ff0000" }}] }}] }}"##
        );
        let book = heseb::render(&json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
        let rows = [r#"["c"]"#; 6].join(",");
        let add = format!(r#"{{ "heseb": 1, "tables": {{ "T": {{ "add": [{rows}] }} }} }}"#);
        let done = change(&book.xlsx, &add);
        assert!(warned(&done, "put in above row"), "{:?}", done.warnings);
        assert_eq!(
            warned(&done, "reference"),
            told,
            "{range}: {:?}",
            done.warnings
        );
    }
}

#[test]
fn one_new_row_is_enough_for_lists_to_follow() {
    let change_one = |file: &str, cells: &str| {
        let json = format!(
            r#"{{ "heseb": 1, "sheets": [{{ "name": "S", "tables": [{{ "name": "T", "at": "A1", "columns": [{{ "name": "k" }}, {{ "name": "n", "total": "sum" }}], "rows": [["a", 5], ["b", 2], ["c", 1], ["d", 2]] }}], "cells": {{ {file} }} }}] }}"#
        );
        let book = heseb::render(&json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
        let edit = format!(
            r#"{{ "heseb": 1, "tables": {{ "T": {{ "add": [["e", 10]] }} }}, "cells": {{ "S": {{ {cells} }} }} }}"#
        );
        let done = change(&book.xlsx, &edit);
        text(&unzip(&done.xlsx), "xl/worksheets/sheet1.xml")
    };
    let s = change_one(
        r#""G12": { "formula": "=SUM(B$2:B5)" }, "F2:F4": { "formula": "=SUM(B2:B$5)" }"#,
        r#""G13": { "formula": "=SUM(B$2:B5)" }, "F5": { "formula": "=SUM(B5:B$5)" }"#,
    );
    for (at, f, v) in [
        ("G12", "SUM(B$2:B6)", 20),
        ("G13", "SUM(B$2:B6)", 20),
        ("F4", "SUM(B4:B$6)", 13),
        ("F5", "SUM(B5:B$6)", 12),
    ] {
        let c = cell(&s, at);
        assert!(c.contains(&format!("<f>{f}</f><v>{v}</v>")), "{at}: {c}");
    }
}

#[test]
fn formulas_of_new_rows_follow_by_their_neighbours() {
    let book = |total: &str, below: &str| {
        let json = format!(
            r#"{{ "heseb": 1, "sheets": [{{ "name": "S", "tables": [
            {{ "name": "T", "at": "A1", "columns": [{{ "name": "k" }}, {{ "name": "n" {total} }}, {{ "name": "run" }}], "rows": [["a", 1], ["b", 2]] }},
            {{ "name": "U", "at": "A30", "columns": [{{ "name": "k" }}, {{ "name": "n" }}], "rows": [["x", 1]] }}],
            "cells": {{ "H1": 1 {below} }} }}] }}"#
        );
        let r = heseb::render(&json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
        r.xlsx
    };
    let is = |s: &str, at: &str, want: &str| {
        let c = cell(s, at);
        assert!(c.contains(want), "{at}: {c}");
    };
    let sum = r#", "total": "sum""#;
    // Alone, with totals that move, and with rows put in.
    for (total, below, on) in [
        ("", "", ""),
        (sum, "", "S!"),
        (sum, r#", "A6": "x""#, ""),
        (sum, r#", "A6": "x""#, "s!"),
    ] {
        let file = book(total, below);
        let run = |r: u32| format!(r#"{{ "formula": "=SUM({on}B$2:B{r})" }}"#);
        let add = format!(
            r#"{{ "heseb": 1, "tables": {{ "T": {{ "add": [["c", 10, {}], ["d", 20, {}], ["e", 30, {}]] }} }} }}"#,
            run(4),
            run(5),
            run(6)
        );
        let s = text(
            &unzip(&change(&file, &add).xlsx),
            "xl/worksheets/sheet1.xml",
        );
        is(&s, "C4", &format!("<f>SUM({on}B$2:B4)</f><v>13</v>"));
        is(&s, "C5", &format!("<f>SUM({on}B$2:B5)</f><v>33</v>"));
        is(&s, "C6", &format!("<f>SUM({on}B$2:B6)</f><v>63</v>"));
        // The rows before the own one.
        let add = format!(
            r#"{{ "heseb": 1, "tables": {{ "T": {{ "add": [["c", 10, {}], ["d", 20, {}], ["e", 30, {}], ["f", 1, {}]] }} }} }}"#,
            run(3),
            run(4),
            run(5),
            run(6)
        );
        let s = text(
            &unzip(&change(&file, &add).xlsx),
            "xl/worksheets/sheet1.xml",
        );
        is(&s, "C4", &format!("<f>SUM({on}B$2:B3)</f><v>3</v>"));
        is(&s, "C5", &format!("<f>SUM({on}B$2:B4)</f><v>13</v>"));
        is(&s, "C7", &format!("<f>SUM({on}B$2:B6)</f><v>63</v>"));
    }
    // A new row of another table follows as well.
    let add = r#"{ "heseb": 1, "tables": { "T": { "add": [["c", 10], ["d", 20]] }, "U": { "add": [["sum", { "formula": "=SUM($B$2:$B$3)" }]] } } }"#;
    let s = text(
        &unzip(&change(&book("", ""), add).xlsx),
        "xl/worksheets/sheet1.xml",
    );
    is(&s, "B32", "<f>SUM($B$2:$B$5)</f><v>33</v>");
    // What is left, alone.
    let add = r#"{ "heseb": 1, "tables": { "T": { "add": [["c", 10, { "formula": "=SUM(B3:B$3)" }]] } } }"#;
    let done = change(&book("", ""), add);
    assert!(warned(&done, "reference"), "{:?}", done.warnings);
}

#[test]
fn new_rows_carry_on_the_formula_the_instructions_set() {
    let json = r#"{ "heseb": 1, "sheets": [{ "name": "S", "tables": [{ "name": "T", "at": "A1", "columns": [{ "name": "k" }, { "name": "n", "total": "sum" }, { "name": "m", "formula": "=B2*2" }, { "name": "s" }], "rows": [["a", 1], ["b", 2]] }] }] }"#;
    let book = heseb::render(json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    for (cells, want) in [
        (
            r#""C2:C3": { "formula": "=B2*3" }"#,
            [("C4", "B4*3"), ("C5", "B5*3")],
        ),
        // A value ends what the last row had, but not a calculated column.
        (r#""C3": 7"#, [("C4", "B4*2"), ("C5", "B5*2")]),
        // One exception is none for the column.
        (
            r#""C3": { "formula": "=B3*3" }"#,
            [("C3", "B3*3"), ("C4", "B4*2")],
        ),
        (
            r#""D2": { "formula": "=B2/B4" }, "D3": { "formula": "=B3/B4" }"#,
            [("D3", "B3/B6"), ("D5", "B5/B6")],
        ),
    ] {
        let add = format!(
            r#"{{ "heseb": 1, "tables": {{ "T": {{ "add": [["c", 3], ["d", 4]] }} }}, "cells": {{ "S": {{ {cells} }} }} }}"#
        );
        let s = text(
            &unzip(&change(&book.xlsx, &add).xlsx),
            "xl/worksheets/sheet1.xml",
        );
        for (at, f) in want {
            let c = cell(&s, at);
            assert!(c.contains(&format!("<f>{f}</f>")), "{cells}: {at}: {c}");
        }
    }
}

#[test]
fn running_totals_in_a_table_that_moved_down() {
    let json = r#"{ "heseb": 1, "sheets": [{ "name": "S", "tables": [
        { "name": "T", "at": "A1", "columns": ["k", "n", "r"], "rows": [["a", 1, 1], ["b", 2, { "formula": "=B3*2" }]] },
        { "name": "U", "at": "A10", "columns": ["k", "n", "r"], "rows": [["a", 1], ["b", 2]] }],
        "cells": { "A5": "y", "A14": "z" } }] }"#;
    let book = heseb::render(json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    let add = r#"{ "heseb": 1, "cells": { "S": { "C3": 7 } }, "tables": {
        "T": { "add": [["c", 1], ["d", 1], ["e", 1]] },
        "U": { "add": [["c", 10, { "formula": "=SUM(B$11:B13)" }], ["d", 20, { "formula": "=SUM(B$11:B14)" }], ["e", 30, { "formula": "=SUM(B$11:B15)" }]] } } }"#;
    let s = text(
        &unzip(&change(&book.xlsx, add).xlsx),
        "xl/worksheets/sheet1.xml",
    );
    let sums: Vec<&str> = s
        .split("<f>SUM(")
        .skip(1)
        .map(|f| f.split_once("</v>").unwrap().0)
        .collect();
    assert_eq!(sums.len(), 3, "{s}");
    let top: u32 = sums[0]
        .split_once("B$")
        .unwrap()
        .1
        .split_once(':')
        .unwrap()
        .0
        .parse()
        .unwrap();
    for (i, v) in [13, 33, 63].into_iter().enumerate() {
        assert_eq!(
            sums[i],
            format!("B${top}:B{})</f><v>{v}", top + 2 + i as u32)
        );
    }
    // The formula of the last row is gone, and no new row has one.
    assert!(!s.contains("*2</f>"), "{s}");
}

#[test]
fn a_run_that_begins_in_a_new_row_keeps_its_start() {
    for below in ["", r#", "A6": "x""#] {
        let json = format!(
            r#"{{ "heseb": 1, "sheets": [{{ "name": "S", "tables": [{{ "name": "T", "at": "A1", "columns": ["k", "n", "r"], "rows": [["a", 1], ["b", 2]] }}], "cells": {{ "H1": 1 {below} }} }}] }}"#
        );
        let book = heseb::render(&json, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
        let add = r#"{ "heseb": 1, "tables": { "T": { "add": [["c", 10], ["d", 20], ["e", 30], ["f", 40, { "formula": "=SUM(B$5:B7)" }], ["g", 50, { "formula": "=SUM(B$6:B8)" }]] } } }"#;
        let s = text(
            &unzip(&change(&book.xlsx, add).xlsx),
            "xl/worksheets/sheet1.xml",
        );
        for (at, want) in [
            ("C7", "<f>SUM(B$5:B7)</f><v>90</v>"),
            ("C8", "<f>SUM(B$6:B8)</f><v>120</v>"),
        ] {
            let c = cell(&s, at);
            assert!(c.contains(want), "{below} {at}: {c}");
        }
    }
}

#[test]
fn calls_of_named_functions_keep_their_mark() {
    let rows = concat!(
        r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><f>_xlfn.LET(_xlpm.f,_xlfn.LAMBDA(_xlpm.x,_xlpm.x*2),_xlpm.f(A3))</f><v>6</v></c></row>"#,
        r#"<row r="2"><c r="A2"><v>2</v></c></row><row r="3"><c r="A3"><v>3</v></c></row>"#
    );
    let done = change(
        &with_data(rows, ""),
        r#"{ "heseb": 1, "data": { "l": [1, 2] }, "rows": { "Data": [{ "at": 2, "in": "l", "as": "i" }] } }"#,
    );
    let s = text(&unzip(&done.xlsx), "xl/worksheets/sheet2.xml");
    assert!(
        cell(&s, "B1").contains(
            "<f>_xlfn.LET(_xlpm.f,_xlfn.LAMBDA(_xlpm.x,_xlpm.x*2),_xlpm.f(A4))</f><v>6</v>"
        ),
        "{s}"
    );
}

#[test]
fn what_asks_for_the_formula_of_a_cell_is_calculated_again() {
    let rows = concat!(
        r#"<row r="1"><c r="A1"><f>1+1</f><v>2</v></c><c r="B1" t="str"><f>_xlfn.FORMULATEXT(A1)</f><v>=1+1</v></c>"#,
        r#"<c r="C1" t="b"><f>_xlfn.ISFORMULA(A1)</f><v>1</v></c></row>"#,
        // Asks for the column it stands in, which is no circle.
        r#"<row r="2"><c r="A2"><f>CELL("width",A:A)</f><v>10</v></c></row>"#
    );
    let (sheet, _) = data_after(&with_data(rows, ""), r#"{ "A1": { "formula": "=2+2" } }"#);
    assert!(cell(&sheet, "B1").contains("<v>=2+2</v>"), "{sheet}");
    let (sheet, done) = data_after(&with_data(rows, ""), r#"{ "A1": 5 }"#);
    assert!(cell(&sheet, "C1").contains("<v>0</v>"), "{sheet}");
    assert!(!cell(&sheet, "A2").contains("<v>0</v>"), "{sheet}");
    assert!(
        done.warnings.iter().all(|w| !w.message.contains("circ")),
        "{:?}",
        done.warnings
    );
}

#[test]
fn formulas_with_days_count_from_1904() {
    let rows = concat!(
        r#"<row r="1"><c r="A1"><v>2</v></c><c r="B1"><f>A1*2</f><v>4</v></c>"#,
        r#"<c r="C1"><f>YEAR(A1)</f><v>1904</v></c>"#,
        r#"<c r="D1" t="str"><f>TEXT(A1,"yyyy-mm-dd")</f><v>1904-01-03</v></c></row>"#
    );
    let mut parts: Vec<(String, Vec<u8>)> = unzip(&with_data(rows, "")).into_iter().collect();
    for p in &mut parts {
        if p.0 == "xl/workbook.xml" {
            let t = String::from_utf8(p.1.clone()).unwrap();
            let at = t.find("<sheets").unwrap();
            let t = format!("{}<workbookPr date1904=\"1\"/>{}", &t[..at], &t[at..]);
            p.1 = t.into_bytes();
        }
    }
    let (sheet, _) = data_after(&fixture::zip_of(&parts), r#"{ "A1": 400 }"#);
    assert!(cell(&sheet, "B1").contains("<v>800</v>"), "{sheet}");
    assert!(cell(&sheet, "C1").contains("<v>1905</v>"), "{sheet}");
    assert!(cell(&sheet, "D1").contains("<v>1905-02-04</v>"), "{sheet}");
}

#[test]
fn a_line_end_in_a_file_is_one_character() {
    let rows = "<row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>a\r\nb</t></is></c>\
        <c r=\"B1\"><f>LEN(A1)+C1</f><v>3</v></c><c r=\"C1\"><v>0</v></c></row>";
    let (sheet, _) = data_after(&with_data(rows, ""), r#"{ "C1": 10 }"#);
    assert!(cell(&sheet, "B1").contains("<v>13</v>"), "{sheet}");
}

#[test]
fn newer_functions_written_plainly_give_one_value() {
    let rows = concat!(
        r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>7</v></c>"#,
        r#"<c r="C1"><f>_xlfn.XLOOKUP(2,A1:A2,B1:B2)</f><v>8</v></c></row>"#,
        r#"<row r="2"><c r="A2"><v>2</v></c><c r="B2"><v>8</v></c></row>"#
    );
    let (sheet, _) = data_after(&with_data(rows, ""), r#"{ "B2": 9 }"#);
    assert!(cell(&sheet, "C1").contains("<v>9</v>"), "{sheet}");
}

#[test]
fn a_result_that_grows_is_not_taken_for_empty() {
    let rows = concat!(
        r#"<row r="1"><c r="A1" cm="1"><f t="array" ref="A1:A2">SEQUENCE(B1)</f><v>1</v></c><c r="B1"><v>2</v></c>"#,
        r#"<c r="D1"><f>A3+10</f><v>10</v></c><c r="E1"><f>SUM(A3:A9)</f><v>0</v></c><c r="F1"><f>SUM(A20:A30)</f><v>0</v></c><c r="H1"><v>5</v></c></row>"#,
        r#"<row r="2"><c r="A2"><v>2</v></c></row>"#,
    );
    let file = with_data(rows, "");
    let (s, _) = data_after(&file, r#"{ "B1": 4, "G1": { "formula": "=SUM(A3:A9)" } }"#);
    for c in ["D1", "E1", "G1"] {
        assert!(!cell(&s, c).contains("<v>"), "{c}: {s}");
    }
    // Four cells never reach so far.
    assert!(cell(&s, "F1").contains("<v>0</v>"), "{s}");
    // Nothing it reads has changed.
    let (s, _) = data_after(&file, r#"{ "H1": 4 }"#);
    for (c, v) in [("D1", "<v>10</v>"), ("E1", "<v>0</v>")] {
        assert!(cell(&s, c).contains(v), "{c}: {s}");
    }
}

#[test]
fn days_written_as_dates_count_from_1904_too() {
    let rows = r#"<row r="1"><c r="A1" t="d"><v>2026-01-31</v></c></row>"#;
    let mut parts = unzip(&with_data(rows, ""));
    let book =
        text(&parts, "xl/workbook.xml").replace("<workbookPr ", "<workbookPr date1904=\"1\" ");
    parts.insert("xl/workbook.xml".into(), book.into_bytes());
    let parts: Vec<(String, Vec<u8>)> = parts.into_iter().collect();
    let (s, _) = data_after(&zip_of(&parts), r#"{ "B1": { "formula": "=A1+1" } }"#);
    assert!(cell(&s, "B1").contains("<v>44592</v>"), "{s}");
}

/// The changes may name the workbook they are for, as one of the files.
#[test]
fn the_changes_may_name_their_workbook() {
    use heseb::edit::{edit_named, edit_with_files};
    use heseb::{Files, Handed};
    let limits = Limits::default();
    let book = |n: u32| {
        let doc = format!(r#"{{ "heseb": 1, "sheets": [{{ "name": "S", "rows": [[{n}]] }}] }}"#);
        heseb::render(&doc, &limits).expect("a workbook").xlsx
    };
    let mut files = Files::new();
    assert!(files.insert("report.xlsx", book(1)));
    let change = r#"{ "heseb": 1, "edit": "report.xlsx", "cells": { "S": { "B1": 5 } } }"#;
    let plain = r#"{ "heseb": 1, "cells": { "S": { "B1": 5 } } }"#;
    let named = edit_named(change, Handed::default(), &files, &limits).expect("changed");
    let same = edit(&book(1), plain, &limits).expect("changed");
    assert_eq!(named.xlsx, same.xlsx);
    // A workbook that is handed over itself counts, whatever the name says.
    for files in [&files, &Files::new()] {
        let done = edit_with_files(&book(2), change, Handed::default(), files, &limits);
        let want = edit(&book(2), plain, &limits).expect("changed").xlsx;
        assert_eq!(done.expect("changed").xlsx, want);
    }
    let refused =
        |json: &str, files: &Files| match edit_named(json, Handed::default(), files, &limits) {
            Err(Error::Invalid(p)) => p[0].clone(),
            other => panic!("{other:?}"),
        };
    let p = refused(&change.replace("report", "reprot"), &files);
    assert_eq!(p.path, "/edit");
    assert!(p.message.contains("no file named \"reprot.xlsx\""), "{p}");
    assert!(p.hint.is_some_and(|h| h.contains("report.xlsx")));
    let p = refused(plain, &files);
    assert!(p.message.contains("do not say which workbook"), "{p}");
    refused(change, &Files::new());
    assert_eq!(
        refused(&change.replace("\"report.xlsx\"", "7"), &files).path,
        "/edit"
    );
}
