//! Pivot tables that put values together: dates by month or year, numbers
//! by steps. The labels and numbers are those Excel shows once it has filled
//! the tables again.

use std::collections::BTreeMap;

use heseb::{Error, Limits};
use serde_json::{Value, json};

mod fixture;

/// Dates, ages and amounts.
fn data() -> Value {
    json!({ "name": "Data", "cells": { "A2:A20": { "format": "dd.mm.yyyy" } }, "rows": [
        ["Date", "Age", "Amount"],
        [{ "date": "2025-11-03" }, 3, 10],
        [{ "date": "2025-12-31" }, 17, 20],
        [{ "date": "2026-02-01" }, 25, 40],
        [{ "date": "2026-12-31" }, 31, 80],
        [{ "date": "2026-06-06" }, 12, 160]
    ] })
}

fn book(pivots: Value) -> Value {
    json!({ "heseb": 1, "lang": "de", "sheets": [data(), { "name": "P", "pivots": pivots }] })
}

fn made(book: &Value) -> BTreeMap<String, Vec<u8>> {
    let done =
        heseb::render(&book.to_string(), &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    fixture::unzip(&done.xlsx)
}

/// What the cells of a sheet show, by their places.
fn shown(parts: &BTreeMap<String, Vec<u8>>, sheet: usize) -> BTreeMap<String, String> {
    let strings: Vec<String> = match parts.get("xl/sharedStrings.xml") {
        None => Vec::new(),
        Some(_) => fixture::text(parts, "xl/sharedStrings.xml")
            .split("<si>")
            .skip(1)
            .map(|si| {
                let t = si.split_once("<t").map_or("", |t| t.1);
                let t = t.split_once('>').map_or("", |t| t.1);
                let t = t.split("</t>").next().unwrap_or_default();
                t.replace("&lt;", "<")
                    .replace("&gt;", ">")
                    .replace("&amp;", "&")
            })
            .collect(),
    };
    let xml = fixture::text(parts, &format!("xl/worksheets/sheet{sheet}.xml"));
    let mut out = BTreeMap::new();
    for c in xml.split("<c r=\"").skip(1) {
        let (at, rest) = c.split_once('"').unwrap();
        let head = rest.split('>').next().unwrap_or_default();
        let rest = rest.split("</c>").next().unwrap_or_default();
        if head.contains("inlineStr") {
            let t = rest
                .split_once("<t")
                .and_then(|t| t.1.split_once('>'))
                .map_or("", |t| t.1);
            out.insert(
                at.to_owned(),
                t.split("</t>").next().unwrap_or_default().to_owned(),
            );
            continue;
        }
        let Some((_, v)) = rest.split_once("<v>") else {
            continue;
        };
        let v = v.split("</v>").next().unwrap_or_default();
        let v = match head.contains("t=\"s\"") {
            true => strings[v.parse::<usize>().unwrap()].clone(),
            false => v.to_owned(),
        };
        out.insert(at.to_owned(), v);
    }
    out
}

/// The labels in one column and the numbers in the next, line by line.
fn lines(parts: &BTreeMap<String, Vec<u8>>, col: char, from: u32) -> Vec<String> {
    let cells = shown(parts, 2);
    let next = char::from(col as u8 + 1);
    (from..)
        .map_while(|r| {
            let label = cells.get(&format!("{col}{r}"))?;
            let n = cells
                .get(&format!("{next}{r}"))
                .cloned()
                .unwrap_or_default();
            Some(format!("{label} {n}"))
        })
        .collect()
}

fn refused(pivots: Value) -> String {
    match heseb::render(&book(pivots).to_string(), &Limits::default()) {
        Err(Error::Invalid(p)) => p
            .iter()
            .map(|p| format!("{}: {}", p.path, p.message))
            .collect(),
        Err(e) => panic!("{e}"),
        Ok(_) => panic!("it was done"),
    }
}

#[test]
fn dates_by_years_and_months() {
    let parts = made(&book(json!([{ "source": "Data!A1:C6", "at": "A3",
        "rows": [{ "field": "Date", "by": "years" }, { "field": "Date", "by": "months" }],
        "values": ["Amount"] }])));
    assert_eq!(
        lines(&parts, 'A', 4),
        [
            "2025 30",
            "Nov 10",
            "Dez 20",
            "2026 280",
            "Feb 40",
            "Jun 160",
            "Dez 80",
            "Gesamtergebnis 310"
        ]
    );
    let cache = fixture::text(&parts, "xl/pivotCache/pivotCacheDefinition1.xml");
    // The source keeps its own cells, and the parts of a date are fields of
    // their own, from the finest on.
    assert!(
        cache.contains("<worksheetSource sheet=\"Data\" ref=\"A1:C6\"/>"),
        "{cache}"
    );
    assert!(cache.contains("<cacheFields count=\"5\">"), "{cache}");
    assert!(cache.contains("<fieldGroup par=\"4\"/>"), "{cache}");
    assert!(cache.contains("<cacheField name=\"Monate (Date)\" numFmtId=\"0\" databaseField=\"0\"><fieldGroup base=\"0\"><rangePr groupBy=\"months\" startDate=\"2025-11-03T00:00:00\" endDate=\"2027-01-01T00:00:00\"/><groupItems count=\"14\"><s v=\"&lt;03.11.25\"/><s v=\"Jan\"/>"), "{cache}");
    let table = fixture::text(&parts, "xl/pivotTables/pivotTable1.xml");
    assert!(table.contains("<pivotFields count=\"5\">"), "{table}");
    assert!(
        table.contains("<rowFields count=\"2\"><field x=\"4\"/><field x=\"3\"/></rowFields>"),
        "{table}"
    );
}

#[test]
fn numbers_by_steps() {
    let parts = made(&book(json!([
        { "source": "Data!A1:C6", "at": "A3", "rows": [{ "field": "Age", "by": 10 }],
          "values": ["Amount"] },
        { "source": "Data!A1:C6", "at": "D3",
          "rows": [{ "field": "Age", "by": 10, "from": 0, "to": 30 }], "values": ["Amount"] }
    ])));
    // Without bounds of their own the groups begin at the lowest value.
    assert_eq!(
        lines(&parts, 'A', 4),
        ["3-12 170", "13-22 20", "23-32 120", "Gesamtergebnis 310"]
    );
    // Where the last step ends at the end, it takes the end in.
    assert_eq!(
        lines(&parts, 'D', 4),
        [
            "0-9 10",
            "10-19 180",
            "20-30 40",
            ">30 80",
            "Gesamtergebnis 310"
        ]
    );
    let cache = fixture::text(&parts, "xl/pivotCache/pivotCacheDefinition2.xml");
    assert!(cache.contains("<fieldGroup base=\"1\"><rangePr autoStart=\"0\" autoEnd=\"0\" startNum=\"0\" endNum=\"30\" groupInterval=\"10\"/><groupItems count=\"5\"><s v=\"&lt;0\"/><s v=\"0-9\"/><s v=\"10-19\"/><s v=\"20-30\"/><s v=\"&gt;30\"/></groupItems></fieldGroup>"), "{cache}");
}

#[test]
fn groups_are_filtered_compared_and_sliced() {
    let parts = made(
        &json!({ "heseb": 1, "lang": "de", "sheets": [data(), { "name": "P",
        "pivots": [
            { "name": "T", "source": "Data!A1:C6", "at": "A3",
              "rows": [{ "field": "Date", "by": "quarters" }], "values": ["Amount"],
              "filter": { "Quarters (Date)": { "only": ["Q1", "Qrtl4"] } } },
            { "source": "Data!A1:C6", "at": "D3", "rows": [{ "field": "Date", "by": "years" }],
              "values": [{ "field": "Amount", "show_as": "difference", "from": 2025 }] }
        ],
        "slicers": [{ "pivot": "T", "column": "Quarters (Date)", "at": "H3" }] }] }),
    );
    assert_eq!(
        lines(&parts, 'A', 4),
        ["Qrtl1 40", "Qrtl4 110", "Gesamtergebnis 150"]
    );
    assert_eq!(
        lines(&parts, 'D', 4),
        ["2025 ", "2026 250", "Gesamtergebnis "]
    );
    let slicer = fixture::text(&parts, "xl/slicerCaches/slicerCache1.xml");
    assert!(
        slicer.contains("sourceName=\"Quartale (Date)\""),
        "{slicer}"
    );
    // Each pivot table with other groups has a source of its own.
    assert!(parts.contains_key("xl/pivotCache/pivotCacheDefinition2.xml"));
}

#[test]
fn what_cannot_be_grouped_is_told() {
    let one = |row: Value| json!([{ "source": "Data!A1:C6", "at": "A3", "rows": [row], "values": ["Amount"] }]);
    for (row, want) in [
        (
            json!({ "field": "Age", "by": "months" }),
            "holds numbers, which are grouped by steps",
        ),
        (
            json!({ "field": "Age", "by": 0 }),
            "the steps of groups are above 0",
        ),
        (
            json!({ "field": "Age", "by": 0.0001 }),
            "more than 10000 groups",
        ),
        (
            json!({ "field": "Age", "by": 5, "from": 40, "to": 10 }),
            "would end at 10 before they begin at 40",
        ),
        (
            json!({ "field": "Age", "from": 4 }),
            "\"from\" and \"to\" belong to \"by\"",
        ),
        (
            json!({ "field": "Date", "by": 1.5 }),
            "dates are grouped by 1 to 32767 whole days",
        ),
        (
            json!({ "field": "Date", "by": "weeks" }),
            "is not a known value here",
        ),
    ] {
        let told = refused(one(row.clone()));
        assert!(told.contains(want), "{row}: {told}");
    }
    let told = refused(json!([{ "source": "Data!A1:C6", "at": "A3",
        "rows": [{ "field": "Date", "by": 7 }, { "field": "Date", "by": "months" }], "values": ["Amount"] }]));
    assert!(told.contains("go with no other groups"), "{told}");
    let told = refused(json!([{ "source": "Data!A1:C6", "at": "A3",
        "rows": [{ "field": "Date", "by": "years" }], "values": ["Years (Date)"] }]));
    assert!(told.contains("has no column \"Years (Date)\""), "{told}");
    let told = refused(json!([{ "source": "Data!A1:C6", "at": "A3",
        "rows": [{ "field": "Date", "by": "years" }], "values": ["Amount"],
        "filter": { "Years (Date)": { "when": ">", "value": 2025 } } }]));
    assert!(told.contains("groups are filtered by \"only\""), "{told}");
    let text = json!({ "heseb": 1, "sheets": [
        { "name": "D", "rows": [["Name", "V"], ["a", 1], [2, 3]] },
        { "name": "P", "pivots": [{ "source": "D!A1:B3", "rows": [{ "field": "Name", "by": 5 }], "values": ["V"] }] }
    ] });
    let Err(Error::Invalid(p)) = heseb::render(&text.to_string(), &Limits::default()) else {
        panic!("a column of texts was grouped");
    };
    assert!(
        p[0].message
            .contains("A2 holds something else than a number or a date"),
        "{p:?}"
    );
}

#[test]
fn groups_join_an_existing_workbook() {
    let host = heseb::render(
        &json!({ "heseb": 1, "sheets": [data(), { "name": "Empty", "rows": [["x"]] }] })
            .to_string(),
        &Limits::default(),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let change = json!({ "heseb": 1, "add": { "Empty": {
        "pivots": [{ "name": "G", "source": "Data!A1:C6", "at": "A3",
            "rows": [{ "field": "Date", "by": "quarters" }], "values": ["Amount"] }],
        "slicers": [{ "pivot": "G", "column": "Quarters (Date)", "at": "E3" }] } } });
    let done = heseb::edit::edit(&host.xlsx, &change.to_string(), &Limits::default())
        .unwrap_or_else(|e| panic!("{e}"));
    let parts = fixture::unzip(&done.xlsx);
    assert_eq!(
        lines(&parts, 'A', 4),
        ["Qtr1 40", "Qtr2 160", "Qtr4 110", "Grand Total 310"]
    );
    let cache = fixture::text(&parts, "xl/pivotCache/pivotCacheDefinition1.xml");
    assert!(cache.contains("name=\"Quarters (Date)\""), "{cache}");
}
