//! What a practice test with language models found: files that were right in
//! themselves and still said something else than was meant.

use std::io::Read;
use std::time::Instant;

use heseb::edit::Edited;
use heseb::{Limits, Rendered};
use serde_json::{Value, json};

fn book(all: Value) -> Rendered {
    heseb::render(&all.to_string(), &Limits::default()).unwrap_or_else(|e| panic!("{e}"))
}

fn edited(xlsx: &[u8], change: Value) -> Edited {
    heseb::edit::edit(xlsx, &change.to_string(), &Limits::default())
        .unwrap_or_else(|e| panic!("{e}"))
}

fn part(xlsx: &[u8], name: &str) -> String {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(xlsx)).expect("an archive");
    let mut text = String::new();
    zip.by_name(name)
        .expect(name)
        .read_to_string(&mut text)
        .expect("text");
    text
}

fn names(xlsx: &[u8]) -> Vec<String> {
    let zip = zip::ZipArchive::new(std::io::Cursor::new(xlsx)).expect("an archive");
    zip.file_names()
        .map(|n| n.expect("a name").into_owned())
        .collect()
}

/// The number format of a cell on the first sheet.
fn code(xlsx: &[u8], cell: &str) -> String {
    let sheet = part(xlsx, "xl/worksheets/sheet1.xml");
    let c = sheet.split_once(&format!("<c r=\"{cell}\"")).expect(cell).1;
    let c = c.split('>').next().unwrap();
    let style: usize = c
        .split_once(" s=\"")
        .map_or(0, |s| s.1.split('"').next().unwrap().parse().unwrap());
    let styles = part(xlsx, "xl/styles.xml");
    let looks = styles.split_once("<cellXfs").unwrap().1;
    let look = looks.split("<xf ").nth(style + 1).unwrap();
    let id = look.split_once("numFmtId=\"").unwrap().1;
    let id = id.split('"').next().unwrap();
    match id {
        "0" => return "General".into(),
        "4" => return "#,##0.00".into(),
        "9" => return "0%".into(),
        "10" => return "0.00%".into(),
        _ => {}
    }
    let list = styles
        .split_once(&format!("<numFmt numFmtId=\"{id}\" formatCode=\""))
        .unwrap_or_else(|| panic!("{cell}: format {id}"))
        .1;
    list.split('"').next().unwrap().to_owned()
}

fn told(warnings: &[heseb::Problem]) -> Vec<String> {
    warnings
        .iter()
        .map(|w| format!("{}: {}", w.path, w.message))
        .collect()
}

#[test]
fn percent_shows_the_decimals_a_value_has() {
    let p = |v: f64| json!({ "value": v, "format": "percent" });
    let f = |f: &str| json!({ "formula": f, "format": "percent" });
    let done = book(json!({ "heseb": 1, "sheets": [{ "name": "A", "rows": [
        ["Rate", p(0.036), p(0.19), p(0.0375), p(0.00125), p(0.123_456_789), p(0.07), p(-0.005)],
        ["Calc", null, f("=1/3"), f("=B1"), f("=1/4"), f("=1/800"), f("=2/7000"), p(1e12)],
        [null, null, null, { "value": 0.036, "format": "0%" }, { "value": 0.036, "format": "percent1" }]
    ] }] }));
    for (cell, want) in [
        ("B1", "0.0%"),
        // One value of the column needs a decimal, so that all have it.
        ("C1", "0.0%"),
        ("C2", "0.0%"),
        ("D1", "0.00%"),
        ("D2", "0.00%"),
        ("E1", "0.000%"),
        ("E2", "0.000%"),
        ("F1", "0.00%"),
        ("G1", "0.00%"),
        ("H1", "0.0%"),
        ("H2", "0.0%"),
        // What was asked for outright stays.
        ("D3", "0%"),
        ("E3", "0.0%"),
    ] {
        assert_eq!(code(&done.xlsx, cell), want, "{cell}");
    }
    assert!(done.warnings.is_empty(), "{:?}", told(&done.warnings));
}

#[test]
fn percent_of_columns_styles_and_tables_follows_too() {
    let done = book(json!({ "heseb": 1,
        "styles": { "share": { "format": "Percent", "bold": true } },
        "sheets": [{ "name": "A",
            "columns": { "A": { "format": "percent" }, "E": { "format": "percent" } },
            "rows": [[0.5, { "value": 0.125, "style": "share" }], [0.036]],
            "cells": { "E1": { "formula": "=SEQUENCE(3,1,0.01,0.005)" } },
            "tables": [{ "name": "T", "at": "G1", "columns": [
                { "name": "Part", "format": "percent" }, "Of" ],
                "rows": [[0.5, 1], [0.025, 2]] }] }] }));
    for (cell, want) in [
        ("A1", "0.0%"),
        ("A2", "0.0%"),
        ("B1", "0.0%"),
        ("E1", "0.0%"),
        ("E2", "0.0%"),
        ("G2", "0.0%"),
        ("G3", "0.0%"),
        ("H2", "General"),
    ] {
        assert_eq!(code(&done.xlsx, cell), want, "{cell}");
    }
    // The word itself never gets into a file.
    let styles = part(&done.xlsx, "xl/styles.xml").to_lowercase();
    assert!(!styles.contains("formatcode=\"percent"), "{styles}");
}

#[test]
fn filters_go_by_the_percent_that_is_shown() {
    let done = book(json!({ "heseb": 1, "sheets": [{ "name": "A", "tables": [{
        "name": "T", "columns": [{ "name": "Part", "format": "percent" }],
        "rows": [[0.036], [0.04]], "filter": { "Part": { "only": ["3.6%"] } } }] }] }));
    let sheet = part(&done.xlsx, "xl/worksheets/sheet1.xml");
    let hidden: Vec<&str> = sheet
        .split("<row ")
        .skip(1)
        .filter(|r| r.split('>').next().unwrap().contains("hidden"))
        .collect();
    assert_eq!(hidden.len(), 1, "{sheet}");
    assert!(hidden[0].contains("0.04"), "{}", hidden[0]);
}

#[test]
fn percent_in_changes_shows_the_decimals_too() {
    let old = book(json!({ "heseb": 1, "sheets": [{ "name": "A",
        "rows": [[1, 0.036], [2, 0.5]] }] }));
    let done = edited(
        &old.xlsx,
        json!({ "heseb": 1, "cells": { "A": {
            "B1:B2": { "format": "percent" },
            "C1": { "value": 0.0375, "format": "percent" },
            "C2": { "formula": "=B2/4", "format": "percent" },
            "D1": { "formula": "=1/3", "format": "percent" },
            "E1": { "value": 0.19, "format": "percent" },
            "F1": { "format": "percent" }
        } } }),
    );
    for (cell, want) in [
        ("B1", "0.0%"),
        ("B2", "0.0%"),
        ("C1", "0.00%"),
        ("C2", "0.00%"),
        ("D1", "0.0%"),
        ("E1", "0%"),
        ("F1", "0%"),
    ] {
        assert_eq!(code(&done.xlsx, cell), want, "{cell}");
    }
}

#[test]
fn what_points_to_empty_cells_is_named() {
    let done = book(json!({ "heseb": 1,
        "names": { "Rate": "Help!$B$2", "Good": "Help!$B$1" },
        "sheets": [
            { "name": "A", "rows": [
                ["Net", { "formula": "=SUM(D1:D2)" }],
                ["Tax", { "formula": "=ROUND(D1*Rate,2)" }],
                ["Fine", { "formula": "=Good*2" }]
            ] },
            { "name": "Help", "rows": [["Tax rate", 0.19]] }
        ] }));
    let all = told(&done.warnings);
    assert_eq!(
        all,
        [
            "/names/Rate: the name \"Rate\" stands for Help!B2, which is empty",
            "/sheets/0/rows/0/1: the formula in B1 reads D1:D2, where every cell is empty",
            "/sheets/0/rows/1/1: the formula in B2 reads D1, which is empty",
        ]
    );
    let hint = done.warnings[0].hint.as_deref().unwrap();
    assert_eq!(hint, "Help!B1 close by holds 0.19");
}

#[test]
fn empty_cells_that_are_meant_are_not_named() {
    let done = book(
        json!({ "heseb": 1, "names": { "Input": "A!$H$1", "Twice": "=2*3" },
        "sheets": [{ "name": "A",
        "rows": [[1, 2], [3, null]],
        "cells": {
            "D1": { "formula": "=IF(F1=\"\",\"\",F1*2)" },
            "D2": { "formula": "=IF(ISBLANK(F2),0,F2*2)" },
            "D3": { "formula": "=IF(F3,F3*2,0)" },
            "D4": { "formula": "=COUNTA(F1:F9)+ROW(F20)+COLUMNS(F1:G1)" },
            "D5": { "formula": "=SUM(A1:B2)" },
            "D6": { "formula": "=H1*Input" },
            "D7": { "formula": "=SUM(J1:J3)" },
            "D8": { "formula": "=I5*2" },
            "D9": { "formula": "=SUM(A1:INDEX(A:A,2))" },
            "J1": { "formula": "=SEQUENCE(3)" },
            "D10": { "formula": "=J3" },
            "I5": { "locked": false }
        },
        "protect": true, "validations": [{ "range": "H1", "allow": "decimal", "min": 0, "max": 9 }] }] }),
    );
    assert!(done.warnings.is_empty(), "{:?}", told(&done.warnings));
}

#[test]
fn many_empty_cells_are_told_in_few_words() {
    // A formula filled down is told once.
    let filled = book(
        json!({ "heseb": 1, "sheets": [{ "name": "A", "rows": [["x"]],
        "cells": { "B1:B500": { "formula": "=C1*2" } } }] }),
    );
    let all = told(&filled.warnings);
    assert_eq!(all.len(), 1, "{all:?}");
    assert!(
        all[0].ends_with("C1, which is empty; 499 more formulas do the like"),
        "{all:?}"
    );
    // Others are counted after the tenth.
    let rows: Vec<Value> = (1..=40)
        .map(|i| json!([{ "formula": format!("=C{i}*2") }]))
        .collect();
    let own = book(json!({ "heseb": 1, "sheets": [{ "name": "A", "rows": rows }] }));
    let all = told(&own.warnings);
    assert_eq!(all.len(), 11, "{all:?}");
    assert_eq!(all[10], ": 30 more formulas read cells that are empty");
}

#[test]
fn new_formulas_in_changes_that_read_nothing_are_named() {
    let old = book(json!({ "heseb": 1, "sheets": [{ "name": "A",
        "rows": [["Net", 100], ["Old", { "formula": "=B1" }]] }] }));
    let done = edited(
        &old.xlsx,
        json!({ "heseb": 1, "cells": { "A": {
            "C1": { "formula": "=C5*2" }, "C2": { "formula": "=B1*2" },
            "C3": 7, "C4": { "formula": "=C3" }
        } } }),
    );
    assert_eq!(
        told(&done.warnings),
        ["/cells/A/C1: the formula in C1 reads C5, which is empty"]
    );
    assert_eq!(
        done.warnings[0].hint.as_deref(),
        Some("C4 close by holds 7")
    );
}

#[test]
fn looking_for_empty_cells_is_quick() {
    // Wide areas, each another one, over a sheet with many columns.
    let wide: Vec<Value> = (0..4000).map(|_| json!("")).collect();
    let formulas: Vec<Value> = (0..4000)
        .map(|i| json!([{ "formula": format!("=SUM(A{}:XFD{})", 9000 + i, 9000 + i) }]))
        .collect();
    let mut rows = vec![json!(wide)];
    rows.extend(formulas);
    let begun = Instant::now();
    let done = book(json!({ "heseb": 1, "sheets": [{ "name": "A", "rows": rows }] }));
    assert!(!done.warnings.is_empty());
    assert!(begun.elapsed().as_secs() < 20, "{:?}", begun.elapsed());
}

#[test]
fn a_lambda_named_in_let_is_no_way_out() {
    let limits = Limits {
        closed: true,
        ..Limits::default()
    };
    let all = json!({ "heseb": 1, "sheets": [{ "name": "A", "rows": [
        [{ "formula": "=LET(f,LAMBDA(x,x*2),f(4))" }],
        [{ "formula": "=LET(tax,LAMBDA(n,r,ROUND(n*r,2)),tax(100,0.19)+tax(50,0.07))" }]
    ] }] });
    let done = heseb::render(&all.to_string(), &limits).unwrap();
    let sheet = part(&done.xlsx, "xl/worksheets/sheet1.xml");
    assert!(sheet.contains("_xlpm.f(4)"), "{sheet}");
    let change = json!({ "heseb": 1, "cells": { "A": { "C1": { "value": 1 } } } });
    heseb::edit::edit(&done.xlsx, &change.to_string(), &limits).unwrap();
}

#[test]
fn the_header_of_a_table_stands_out_unless_told_otherwise() {
    let sheet = |t: Value| {
        let mut table = json!({ "columns": ["A", "B"], "rows": [[1, 2]] });
        table
            .as_object_mut()
            .unwrap()
            .extend(t.as_object().unwrap().clone());
        let done = book(json!({ "heseb": 1, "sheets": [{ "name": "S", "tables": [table] }] }));
        part(&done.xlsx, "xl/tables/table1.xml")
    };
    let usual = sheet(json!({}));
    assert!(usual.contains("name=\"TableStyleMedium2\""), "{usual}");
    assert!(!usual.contains("headerRowCount=\"0\""), "{usual}");
    let none = sheet(json!({ "style": "none" }));
    assert!(!none.contains("TableStyleMedium2"), "{none}");
    // Over cells that are there already as well.
    let old =
        book(json!({ "heseb": 1, "sheets": [{ "name": "S", "rows": [["A", "B"], [1, 2]] }] }));
    let change = json!({ "heseb": 1, "layout": { "S": { "tables": [{ "range": "A1:B2" }] } } });
    let done = edited(&old.xlsx, change);
    let table = part(&done.xlsx, "xl/tables/table1.xml");
    assert!(table.contains("name=\"TableStyleMedium2\""), "{table}");
}

/// A change goes by what the cells hold in the end, and by the smallest range
/// that says something of a cell.
#[test]
fn percent_in_changes_is_settled_last() {
    let old = book(json!({ "heseb": 1, "sheets": [{ "name": "A", "rows": [
        [100, 0.5, { "formula": "=B1" }, null, 0.036],
        [200, 0.5, { "formula": "=B2" }, null, 0.5],
        [300, 0.25, { "formula": "=B3" }]] }] }));
    let done = edited(
        &old.xlsx,
        json!({ "heseb": 1,
            "cells": { "A": {
                "D1:D3": { "value": 0.036, "format": "percent" },
                "D2": { "format": "#,##0.00" },
                "D3": { "format": "0%" },
                "B1": 0.0125,
                "A1:C3": { "format": "percent" }
            } },
            "columns": { "A": { "E": { "format": "percent" } } } }),
    );
    for (cell, want) in [
        ("A1", "0%"),
        ("B1", "0.00%"),
        ("B2", "0.00%"),
        ("C1", "0.00%"),
        ("D1", "0.0%"),
        ("D2", "#,##0.00"),
        ("D3", "0%"),
        ("E1", "0.0%"),
        ("E2", "0.0%"),
    ] {
        assert_eq!(code(&done.xlsx, cell), want, "{cell}");
    }
    // The column too, for what is typed into it later.
    let sheet = part(&done.xlsx, "xl/worksheets/sheet1.xml");
    let cols = sheet.split("<sheetData").next().unwrap();
    assert!(cols.contains("min=\"5\" max=\"5\""), "{cols}");
    heseb::edit::inspect(&done.xlsx, &Limits::default()).unwrap();
}

/// Each look is kept once, so that a workbook with many still fits.
#[test]
fn percent_makes_no_more_looks_than_needed() {
    let rows: Vec<Value> = (0..3500)
        .map(|i| json!([{ "value": 0.036, "format": "percent", "color": format!("#{i:06x}") }]))
        .collect();
    let done = book(json!({ "heseb": 1, "sheets": [{ "name": "A", "rows": rows }] }));
    assert_eq!(code(&done.xlsx, "A1"), "0.0%");
    assert_eq!(code(&done.xlsx, "A3500"), "0.0%");
}

#[test]
fn percent_counts_what_results_fill_and_what_filters_leave() {
    let spilled = book(json!({ "heseb": 1, "sheets": [{ "name": "A", "cells": {
        "A1": { "formula": "=SEQUENCE(3,1,0.01,0.005)" },
        "A1:A3": { "format": "percent" } } }] }));
    for cell in ["A1", "A2", "A3"] {
        assert_eq!(code(&spilled.xlsx, cell), "0.0%", "{cell}");
    }
    let filtered = book(json!({ "heseb": 1, "sheets": [{ "name": "A",
        "tables": [{ "name": "T", "columns": ["K", "V"], "rows": [["a", 0.875], ["b", 0.125]],
            "filter": { "K": { "only": ["b"] } } }],
        "cells": { "D1": { "formula": "=SUBTOTAL(109,B2:B3)", "format": "percent" } } }] }));
    assert_eq!(code(&filtered.xlsx, "D1"), "0.0%");
    let pivot = book(json!({ "heseb": 1, "sheets": [{ "name": "A",
        "tables": [{ "name": "T", "columns": ["K", "V"], "rows": [["a", 0.036], ["b", 0.5]] }],
        "pivots": [{ "source": "T", "at": "E1", "rows": ["K"], "values": ["V"] }],
        "cells": { "J1": { "formula": "=F2", "format": "percent" } } }] }));
    assert_eq!(code(&pivot.xlsx, "J1"), "0.0%");
}

#[test]
fn who_asks_whether_a_cell_is_empty_is_not_warned() {
    let formulas = [
        "=IF(A!E1=\"\",0,E1)",
        "=IF(COUNT(E1:F1)=2,E1*F1,\"\")",
        "=IF(COUNTA(E1:E9)=0,\"\",E1)",
        "=LET(x,E1,IF(x=\"\",0,x))",
        "=IF(E1>0,E1,\"\")",
        "=IF(0=E1,\"\",E1)",
        "=IF(EXACT(E1,\"\"),0,E1)",
        "=COUNTIF(E1:E9,\"x\")",
        "=SUBTOTAL(103,E1:E9)",
        "=AGGREGATE(3,5,E1:E9)",
        "=IF(Inp=\"\",0,Inp)",
    ];
    let rows: Vec<Value> = formulas.iter().map(|f| json!([{ "formula": f }])).collect();
    let done = book(json!({ "heseb": 1, "names": { "Inp": "A!$H$1" },
        "sheets": [{ "name": "A", "rows": rows }] }));
    assert!(done.warnings.is_empty(), "{:?}", told(&done.warnings));
    // Gaps in a list that is read row by row.
    let f = |f: &str| json!({ "formula": f });
    let ledger = book(json!({ "heseb": 1, "sheets": [{ "name": "A", "rows": [
        ["Date", "In", "Out", "Balance"],
        ["a", 100, null, f("=B2-C2")],
        ["b", null, 30, f("=D2+B3-C3")]] }] }));
    assert!(ledger.warnings.is_empty(), "{:?}", told(&ledger.warnings));
}

#[test]
fn cells_left_open_for_input_are_not_named() {
    let f = |f: &str| json!({ "formula": f });
    let done = book(
        json!({ "heseb": 1, "sheets": [{ "name": "A", "protect": true,
        "columns": { "B": { "locked": false } },
        "rows": [["Hours", null, f("=B1*2"), f("=SUM(B1:B9)")]] }] }),
    );
    assert!(done.warnings.is_empty(), "{:?}", told(&done.warnings));
    let old = book(json!({ "heseb": 1, "names": { "Rt": "A!$B$7" },
        "sheets": [{ "name": "A", "protect": true,
        "rows": [["a", null], ["b", { "locked": false }]],
        "validations": [{ "range": "B1", "allow": "decimal", "min": 0, "max": 9 }] }] }));
    let done = edited(
        &old.xlsx,
        json!({ "heseb": 1, "cells": { "A": {
            "C1": f("=B1*2"), "C2": f("=B2*2"), "C3": f("=Rt*2") } } }),
    );
    let all = told(&done.warnings);
    assert_eq!(
        all,
        ["/cells/A/C3: the formula in C3 reads \"Rt\", which stands for B7, which is empty"]
    );
}

#[test]
fn hints_never_lead_to_the_formula_itself_and_names_are_capped() {
    let done = book(json!({ "heseb": 1, "sheets": [{ "name": "A",
        "rows": [["Net", null], ["Tax", { "formula": "=B1*0.19" }], [{ "formula": "=SUM(E:E)" }]] }] }));
    let hint = done.warnings[0].hint.as_deref().unwrap();
    assert!(hint.starts_with("Excel takes empty cells as 0"), "{hint}");
    assert!(
        done.warnings[1].message.contains(" E:E, "),
        "{:?}",
        told(&done.warnings)
    );
    let names: serde_json::Map<String, Value> = (1..=50)
        .map(|i| (format!("name_{i}"), json!(format!("A!$C${i}"))))
        .collect();
    let many = book(
        json!({ "heseb": 1, "names": names, "sheets": [{ "name": "A",
        "rows": [[{ "formula": "=Z1" }]] }] }),
    );
    let all = told(&many.warnings);
    assert_eq!(all.len(), 12, "{all:?}");
    assert!(all[10].contains("A1 reads Z1"), "{all:?}");
    assert_eq!(all[11], ": 40 more names stand for cells that are empty");
}

#[test]
fn empty_cells_beside_many_rules_are_found_quickly() {
    let rows: Vec<Value> = (1..=20_000)
        .map(|i| json!([{ "formula": format!("=C{i}*2") }]))
        .collect();
    let rules: Vec<Value> = (0..200)
        .map(|r| {
            let ranges: Vec<String> = (1..=500)
                .map(|i| format!("Z{}", r * 1000 + i * 2))
                .collect();
            json!({ "range": ranges, "allow": "decimal", "min": 0, "max": 9 })
        })
        .collect();
    let begun = Instant::now();
    let done = book(json!({ "heseb": 1, "sheets": [{ "name": "A", "rows": rows,
        "validations": rules }] }));
    assert!(!done.warnings.is_empty());
    assert!(begun.elapsed().as_secs() < 15, "{:?}", begun.elapsed());
}

#[test]
fn changes_with_percent_give_the_same_file_each_time() {
    let sheets: Vec<Value> = (0..6)
        .map(|i| json!({ "name": format!("S{i}"), "rows": [[0.5]] }))
        .collect();
    let old = book(json!({ "heseb": 1, "sheets": sheets }));
    let cells: serde_json::Map<String, Value> = (0..6)
        .map(|i| {
            let v = [0.5, 0.036, 0.0375][i % 3];
            let look = json!({ "value": v, "format": "percent", "bold": i > 2 });
            (format!("S{i}"), json!({ "A1": look }))
        })
        .collect();
    let change = json!({ "heseb": 1, "cells": cells });
    let first = edited(&old.xlsx, change.clone()).xlsx;
    for _ in 0..12 {
        assert!(edited(&old.xlsx, change.clone()).xlsx == first);
    }
}

#[test]
fn percent_reaches_mixed_looks_and_pivot_tables() {
    let done = book(json!({ "heseb": 1, "sheets": [{ "name": "A",
        "columns": { "A": { "format": "percent" } },
        "rows": [[{ "formula": "=SEQUENCE(3,1,0.01,0.005)" }],
            { "cells": [], "bold": true }, { "cells": [], "italic": true }] }] }));
    for cell in ["A1", "A2", "A3"] {
        assert_eq!(code(&done.xlsx, cell), "0.0%", "{cell}");
    }
    let pivot = book(json!({ "heseb": 1, "sheets": [{ "name": "A",
        "rows": [["k", "v"], ["a", 0.036], ["b", 0.5]],
        "columns": { "F": { "format": "percent" } },
        "pivots": [{ "at": "E1", "source": "A1:B3", "rows": ["k"], "values": ["v"] }] }] }));
    assert_eq!(code(&pivot.xlsx, "F2"), "0.0%");
}

#[test]
fn slips_are_named_also_where_something_else_is_asked() {
    for f in [
        "=LET(x,E1,x*2)",
        "=COUNTIF(B1:B5,E9)",
        "=COUNTIFS(B1:B5,\"a\",B1:B5,E9)",
        "=EXACT(B1,E1)",
        "=IF(E1>5,1,2)",
    ] {
        let done = book(json!({ "heseb": 1, "sheets": [{ "name": "A",
            "rows": [[{ "formula": f }, "a"]] }] }));
        assert_eq!(done.warnings.len(), 1, "{f}: {:?}", told(&done.warnings));
    }
    // One number somewhere in the column makes no list.
    let f = |f: &str| json!({ "formula": f });
    let done = book(json!({ "heseb": 1, "sheets": [{ "name": "A", "rows": [
        ["Year", null, 2026], ["Item", "Qty"],
        ["Desk", 2, null, f("=B3*C3")], ["Lamp", 3, null, f("=B4*C4")]] }] }));
    assert_eq!(done.warnings.len(), 2, "{:?}", told(&done.warnings));
}

#[test]
fn input_cells_in_the_middle_and_odd_rules_count() {
    let done = book(
        json!({ "heseb": 1, "sheets": [{ "name": "A", "protect": true, "cells": {
        "B3:B7": { "locked": false }, "H5": { "formula": "=SUM(B2:B8)" } } }] }),
    );
    assert!(done.warnings.is_empty(), "{:?}", told(&done.warnings));
    let old = book(
        json!({ "heseb": 1, "sheets": [{ "name": "A", "rows": [["a"]],
        "validations": [{ "range": "F1", "allow": "decimal", "min": 0, "max": 9,
            "prompt": "a > b" }] }] }),
    );
    let done = edited(
        &old.xlsx,
        json!({ "heseb": 1, "cells": { "A": {
        "C1": { "formula": "=F1*2" }, "C2": { "formula": "=F2*2" } } } }),
    );
    assert_eq!(
        told(&done.warnings),
        ["/cells/A/C2: the formula in C2 reads F2, which is empty"]
    );
}

/// A workbook whose cells have these formats.
fn with_formats(formats: &[&str]) -> Vec<u8> {
    let row: Vec<Value> = formats
        .iter()
        .map(|f| json!({ "value": 1.5, "format": f }))
        .collect();
    book(json!({ "heseb": 1, "sheets": [{ "name": "A", "rows": [["k", "v"], ["a", 2], row] }] }))
        .xlsx
}

#[test]
fn the_currency_of_a_workbook_is_taken_where_none_is_named() {
    let change = json!({ "heseb": 1,
        "styles": { "sum": { "format": "accounting" } },
        "cells": { "A": { "E1": { "value": 0, "format": "currency" }, "E2": { "value": 5, "style": "sum" } } },
        "columns": { "A": { "G": { "format": "currency" } } },
        "add": { "A": {
            "charts": [{ "type": "column", "data": "A1:B2", "at": "K9", "y_axis": { "format": "currency" } }],
            "pivots": [{ "source": "A1:B2", "at": "K1", "rows": ["k"],
                "values": [{ "field": "v", "format": "currency" }] }] } } });
    for (formats, sign, want) in [
        (vec!["#,##0.00 \"€\"", "0%"], "€", "#,##0.00 &quot;€&quot;"),
        // The same currency, spelled in two ways; that of more cells counts.
        (
            vec!["#,##0 [$€-407]", "#,##0 [$€-407]", "\"EUR\" 0.00"],
            "€",
            "#,##0.00 &quot;€&quot;",
        ),
        (
            vec!["[$CHF-807] #,##0.00"],
            "CHF",
            "&quot;CHF &quot;#,##0.00",
        ),
        (vec!["$#,##0.00"], "$", "&quot;$&quot;#,##0.00"),
        (vec!["\"¥\"#,##0"], "¥", "&quot;¥&quot;#,##0"),
    ] {
        let done = edited(&with_formats(&formats), change.clone());
        assert_eq!(done.currency.as_deref(), Some(sign));
        assert!(done.warnings.is_empty(), "{:?}", told(&done.warnings));
        assert_eq!(code(&done.xlsx, "E1"), want, "{formats:?}");
        let styles = part(&done.xlsx, "xl/styles.xml");
        assert!(
            sign == "$" || !styles.contains('$') || formats[0].contains('$'),
            "{styles}"
        );
        let pivot = names(&done.xlsx)
            .into_iter()
            .find(|n| n.starts_with("xl/pivotTables/pivot"));
        assert!(pivot.is_some());
        assert!(part(&done.xlsx, "xl/charts/chart1.xml").contains(sign));
    }
}

#[test]
fn a_currency_that_is_not_plain_is_asked_for() {
    let change = json!({ "heseb": 1,
        "cells": { "A": { "E1": { "value": 0, "format": "Currency" } } } });
    for (formats, why) in [
        (
            vec!["0.00"],
            "the cells of the workbook show none that Heseb knows",
        ),
        (
            vec!["0.00 \"€\"", "$0.00"],
            "the workbook uses several: €, $",
        ),
    ] {
        let done = edited(&with_formats(&formats), change.clone());
        assert_eq!(done.currency, None);
        assert_eq!(done.warnings.len(), 1, "{:?}", told(&done.warnings));
        assert!(
            done.warnings[0].message.contains(why),
            "{:?}",
            told(&done.warnings)
        );
        assert!(
            done.warnings[0]
                .hint
                .as_deref()
                .unwrap()
                .contains("\"currency\": \"EUR\"")
        );
        assert_eq!(code(&done.xlsx, "E1"), "&quot;$&quot;#,##0.00");
    }
    // Who names it is not asked, and nor is who needs none.
    let old = with_formats(&["$0.00", "0.00 \"€\""]);
    for (key, value) in [("currency", "GBP"), ("lang", "de"), ("region", "CH")] {
        let mut said = change.clone();
        said[key] = json!(value);
        let done = edited(&old, said);
        assert!(done.warnings.is_empty() && done.currency.is_none(), "{key}");
    }
    let none = edited(
        &old,
        json!({ "heseb": 1, "data": { "x": [{ "format": "currency" }] },
        "cells": { "A": { "E1": { "value": 0.5, "format": "number" } } } }),
    );
    assert!(none.warnings.is_empty() && none.currency.is_none());
}

#[test]
fn spellings_of_a_currency_are_told_apart() {
    let change = json!({ "heseb": 1,
        "cells": { "A": { "E1": { "value": 1234.5, "format": "currency" } } } });
    // What is written, or what the warning says.
    for (formats, want) in [
        (vec!["0.00 \"NOK\"", "0.00 \"SEK\""], "several: NOK, SEK"),
        (
            vec!["0.00 \"kr\"", "0.00 \"NOK\"", "0.00 \"SEK\""],
            "several: kr, NOK, SEK",
        ),
        (
            vec!["0.00 \"kr\"", "0.00 \"kr\"", "0.00 \"NOK\""],
            "#,##0.00 \"kr\"",
        ),
        (vec!["[$JPY] 0", "[$CNY] 0.00"], "several: JPY, CNY"),
        (vec!["\"￥\"#,##0", "\"¥\"#,##0"], "\"￥\"#,##0"),
        (vec!["\"C$\"0.00", "\"CA$\"0.00"], "\"C$\"#,##0.00"),
        (vec!["0.00 \"₽\"", "0.00 [$RUB]"], "#,##0.00 \"₽\""),
        (vec!["\"HK$\"0.00", "\"HKD\" 0.00"], "\"HK$\"#,##0.00"),
        (vec!["\"BZ$\"0.00", "[$BZD] 0.00"], "\"BZ$\"#,##0.00"),
        (
            vec!["0.00 \"€\"", "\"TOP \"0", "\"R\"0.0"],
            "#,##0.00 \"€\"",
        ),
        (vec!["#,##0 \"TEUR\""], "#,##0.00 \"EUR\""),
        (vec!["#,##0.00 \"R\""], "#,##0.00 \"R\""),
        (vec!["\"R\"#,##0.00"], "\"R\"#,##0.00"),
        (vec!["#,##0.00\\ \"kr.\""], "#,##0.00 \"kr.\""),
        (vec!["#,##0 \"₫\""], "#,##0 \"₫\""),
        (vec!["[$ISK] #,##0"], "\"ISK \"#,##0"),
        // Others in the workbook leave out the cents, the change does not.
        (vec!["#,##0 \"€\""], "#,##0.00 \"€\""),
        // A rate is no amount, and a kilogram no currency.
        (vec!["0.00 \"€\"", "0.0000 \"$/€\""], "#,##0.00 \"€\""),
        (vec!["0 [$kg-407]"], "none that Heseb knows"),
        (vec!["0 \"€\";-0 \"$\""], "several: €, $"),
        (
            vec![
                "0 [$AED]", "0 [$AFN]", "0 [$ALL]", "0 [$AMD]", "0 [$ANG]", "0 [$AOA]",
            ],
            "several: AED, AFN, ALL, AMD, ANG and others",
        ),
    ] {
        let done = edited(&with_formats(&formats), change.clone());
        if done.currency.is_some() {
            assert!(done.warnings.is_empty(), "{:?}", told(&done.warnings));
            let got = code(&done.xlsx, "E1").replace("&quot;", "\"");
            assert_eq!(got, want, "{formats:?}");
        } else {
            let said = &done.warnings[0].message;
            assert!(said.contains(want), "{formats:?}: {said}");
        }
    }
}

#[test]
fn sheets_that_go_have_no_say_in_the_currency() {
    let sheet = |name: &str, format: &str| json!({ "name": name, "rows": [[{ "value": 1, "format": format }]] });
    let old =
        book(json!({ "heseb": 1, "sheets": [sheet("A", "0.00 \"€\""), sheet("B", "\"£\"0.00")] }));
    let done = edited(
        &old.xlsx,
        json!({ "heseb": 1, "sheets": [{ "remove": "B" }],
            "cells": { "A": { "D1": { "value": 1, "format": "currency" } } } }),
    );
    assert_eq!(done.currency.as_deref(), Some("€"));
    assert!(done.warnings.is_empty(), "{:?}", told(&done.warnings));
}

#[test]
fn a_currency_is_spoken_of_only_where_one_is_written() {
    for old in [
        with_formats(&["0.00"]),
        with_formats(&["0.00 \"€\""]),
        with_formats(&["0.00 \"€\"", "$0.00"]),
    ] {
        for change in [
            json!({ "styles": { "m": { "format": "currency" } }, "cells": { "A": { "E2": 3 } } }),
            json!({ "styles": { "m": { "format": "currency" } },
                "cells": { "A": { "E2": { "value": 1, "style": "m", "format": "0.00" } } } }),
            json!({ "styles": { "default": { "format": "currency" } },
                "add": { "A": { "charts": [{ "type": "column", "data": "A1:B2", "at": "K9" }] } } }),
            json!({ "add": { "A": { "charts": [{ "type": "pie", "data": "A1:B2", "at": "K9",
                "y_axis": { "format": "currency" } }] } } }),
            json!({ "add": { "A": { "charts": [{ "type": "column", "data": "A1:B2", "at": "K9",
                "y2_axis": { "format": "currency" } }] } } }),
            json!({ "styles": { "m": { "format": "currency" } },
                "add": { "A": { "charts": [{ "type": "column", "data": "A1:B2", "at": "K9" }] } } }),
        ] {
            let mut change = change;
            change["heseb"] = json!(1);
            let done = edited(&old, change.clone());
            assert_eq!(done.currency, None, "{change}");
            let said = told(&done.warnings).join("\n");
            assert!(!said.contains("which currency"), "{change}: {said}");
        }
    }
    // Rows of a table hold content, whatever its columns are called.
    let old = book(
        json!({ "heseb": 1, "sheets": [{ "name": "A", "tables": [{ "name": "T",
        "at": "A1", "columns": ["format", "P"], "rows": [["x", 1]] }] }] }),
    );
    let done = edited(
        &old.xlsx,
        json!({ "heseb": 1, "tables": { "T": { "add": [{ "format": "currency", "P": 1 }] } } }),
    );
    assert_eq!(done.rows_added, 1);
    assert!(!told(&done.warnings).join("\n").contains("which currency"));
    // Where only a chart or a rule asks for it, it counts.
    for add in [
        json!({ "charts": [{ "type": "column", "data": "A1:B2", "at": "K9",
            "y_axis": { "format": "currency" } }] }),
        json!({ "conditional": [{ "range": "B2:B3", "when": ">", "value": 1,
            "format": "currency" }] }),
    ] {
        let done = edited(
            &with_formats(&["0.00"]),
            json!({ "heseb": 1, "add": { "A": add } }),
        );
        assert!(told(&done.warnings).join("\n").contains("which currency"));
    }
}
