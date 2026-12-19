//! `GETPIVOTDATA` on the pivot tables Heseb fills.

use heseb::Limits;

mod fixture;

/// The value or the warning of a formula beside a pivot table.
fn ask(pivot: &str, formula: &str) -> String {
    let json = serde_json::json!({ "heseb": 1, "sheets": [
        { "name": "Data", "tables": [{ "name": "Sales", "at": "A1",
            "columns": [{ "name": "Region" }, { "name": "Item" }, { "name": "Year" }, { "name": "Amount" }],
            "rows": [["North", "Pen", 2024, 5], ["North", "Ink", 2024, 7], ["South", "Pen", 2025, 11],
                     ["North", "Pen", 2025, 13], ["South", "Pen", 2024, { "formula": "=10+7" }]] }] },
        { "name": "Sum", "pivots": [serde_json::from_str::<serde_json::Value>(pivot).unwrap()] },
        { "name": "Ask", "cells": { "A1": { "formula": formula }, "A2": { "formula": "=A1*2" } } }
    ] });
    let done =
        heseb::render(&json.to_string(), &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    let sheet = fixture::text(&fixture::unzip(&done.xlsx), "xl/worksheets/sheet3.xml");
    let cell = sheet.split_once("r=\"A1\"").unwrap().1;
    let cell = cell.split_once("</c>").unwrap().0;
    match cell.split_once("<v>") {
        Some((_, v)) => v.split_once("</v>").unwrap().0.to_owned(),
        None => "left to Excel".into(),
    }
}

const FULL: &str = r#"{ "source": "Sales", "at": "A3", "rows": ["Region", "Item"],
    "columns": ["Year"], "values": [{ "field": "Amount", "name": "All of it" }] }"#;

#[test]
fn shown_numbers_are_given() {
    for (f, want) in [
        (r#"=GETPIVOTDATA("Amount",Sum!$A$3)"#, "53"),
        (r#"=GETPIVOTDATA("all of it",Sum!A3)"#, "53"),
        (r#"=GETPIVOTDATA("Amount",Sum!A3,"Region","north")"#, "25"),
        (r#"=GETPIVOTDATA("Amount",Sum!A3,"Year",2024)"#, "29"),
        (
            r#"=GETPIVOTDATA("Amount",Sum!A3,"Item","Pen","Region","South","Year",2024)"#,
            "17",
        ),
        // Not shown: no such label, the inner field alone, no such field.
        (r#"=GETPIVOTDATA("Amount",Sum!A3,"Region","West")"#, "#REF!"),
        (r#"=GETPIVOTDATA("Amount",Sum!A3,"Item","Pen")"#, "#REF!"),
        (r#"=GETPIVOTDATA("Amount",Sum!A3,"Colour","red")"#, "#REF!"),
        (r#"=GETPIVOTDATA("Price",Sum!A3)"#, "#REF!"),
        (r#"=GETPIVOTDATA("Amount",Data!A1)"#, "#REF!"),
        // Not certain: an empty place, a number asked for as a text, a cell
        // within the table.
        (
            r#"=GETPIVOTDATA("Amount",Sum!A3,"Region","South","Item","Ink")"#,
            "#REF!",
        ),
        (
            r#"=GETPIVOTDATA("Amount",Sum!A3,"Region","North","Item","Ink","Year",2025)"#,
            "left to Excel",
        ),
        (
            r#"=GETPIVOTDATA("Amount",Sum!A3,"Year","2024")"#,
            "left to Excel",
        ),
        (r#"=GETPIVOTDATA("Amount",Sum!A4)"#, "left to Excel"),
    ] {
        assert_eq!(ask(FULL, f), want, "{f}");
    }
}

#[test]
fn totals_are_given_only_where_they_are_shown() {
    let plain = r#"{ "source": "Sales", "at": "A1", "rows": ["Region"], "filters": ["Item"],
        "values": [{ "field": "Amount", "function": "average" }, { "field": "Amount", "function": "count" }],
        "column_totals": false }"#;
    for (f, want) in [
        (r#"=GETPIVOTDATA("Average of Amount",Sum!A3)"#, "#REF!"),
        (
            r#"=GETPIVOTDATA("Average of Amount",Sum!A3,"Region","South")"#,
            "14",
        ),
        (
            r#"=GETPIVOTDATA("Count of Amount",Sum!A3,"Region","North")"#,
            "3",
        ),
        (
            r#"=GETPIVOTDATA("Amount",Sum!A3,"Region","North")"#,
            "left to Excel",
        ),
        (
            r#"=GETPIVOTDATA("Count of Amount",Sum!A3,"Item","Pen")"#,
            "#REF!",
        ),
        (
            r#"=GETPIVOTDATA("Count of Amount",Sum!A1,"Region","North")"#,
            "left to Excel",
        ),
    ] {
        assert_eq!(ask(plain, f), want, "{f}");
    }
}

/// The values of a sheet by cell; empty where none is stored.
fn values(xlsx: &[u8], sheet: &str) -> std::collections::BTreeMap<String, String> {
    let text = fixture::text(&fixture::unzip(xlsx), sheet);
    text.split("<c r=\"")
        .skip(1)
        .map(|c| {
            let cell = c.split_once("</c>").map_or(c, |x| x.0);
            let value = cell.split_once("<v>").and_then(|v| v.1.split_once("</v>"));
            let name = c.split_once('"').unwrap().0.to_owned();
            (name, value.map_or(String::new(), |v| v.0.to_owned()))
        })
        .collect()
}

#[test]
fn what_reads_a_pivot_table_follows_its_source() {
    let json = serde_json::json!({ "heseb": 1, "sheets": [
        { "name": "Ask", "cells": {
            "A1": { "formula": "=GETPIVOTDATA(\"Amount\",Sum!A3,\"Region\",\"x\")" },
            "A2": { "formula": "=A1*2" },
            "A3": { "formula": "=SUM(Data!B2:B3)" },
            "A4": { "formula": "=Data!D1+1" } } },
        { "name": "Data", "rows": [["Region", "Amount", null, 1], ["x", 1], ["y", 2]] },
        { "name": "Sum", "pivots": [{ "source": "Data!A1:B3", "at": "A3", "rows": ["Region"],
            "values": [{ "field": "Amount" }] }] }
    ] });
    let limits = Limits::default();
    let file = heseb::render(&json.to_string(), &limits).unwrap_or_else(|e| panic!("{e}"));
    let after = |cell: &str| {
        let change = format!(r#"{{ "heseb": 1, "cells": {{ "Data": {{ "{cell}": 100 }} }} }}"#);
        let done =
            heseb::edit::edit(&file.xlsx, &change, &limits).unwrap_or_else(|e| panic!("{e}"));
        let v = values(&done.xlsx, "xl/worksheets/sheet1.xml");
        ["A1", "A2", "A3", "A4"].map(|c| v[c].clone())
    };
    assert_eq!(after("B2"), ["", "", "102", "2"]);
    assert_eq!(after("D1"), ["1", "2", "3", "101"]);
}

#[test]
fn a_source_cannot_ask_its_own_pivot_table() {
    let json = serde_json::json!({ "heseb": 1, "sheets": [
        { "name": "Data", "rows": [["Region", "Amount"], ["x", 1],
            ["y", { "formula": "=GETPIVOTDATA(\"Amount\",Sum!A3,\"Region\",\"x\")" }]] },
        { "name": "Sum", "pivots": [{ "source": "Data!A1:B3", "at": "A3", "rows": ["Region"],
            "values": [{ "field": "Amount" }] }] }
    ] });
    let said = heseb::render(&json.to_string(), &Limits::default()).expect_err("a circle");
    assert!(said.to_string().contains("in a circle"), "{said}");
}
