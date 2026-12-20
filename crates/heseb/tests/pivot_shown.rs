//! Values of pivot tables that are shown as something else. The numbers are
//! those Excel shows.

use heseb::{Error, Limits};
use serde_json::{Value, json};

mod fixture;

fn book(value: Value) -> Value {
    json!({ "heseb": 1, "sheets": [
        { "name": "Data", "tables": [{ "name": "T", "at": "A1",
            "columns": ["Region", "Item", "Year", "Amount"],
            "rows": [["East", "Ink", 2024, 10], ["East", "Ink", 2025, 30], ["East", "Pen", 2024, 20],
                     ["West", "Ink", 2024, 15], ["West", "Pen", 2025, 25]] }] },
        { "name": "Sum", "pivots": [{ "source": "T", "at": "A3", "rows": ["Region", "Item"],
            "columns": ["Year"], "values": [value], "layout": "compact" }] }
    ] })
}

/// The numbers of the table, line by line: East, its Ink and Pen, West, its
/// Ink and Pen, and all; each 2024, 2025 and both.
fn shown(value: Value) -> Vec<String> {
    let done = heseb::render(&book(value).to_string(), &Limits::default())
        .unwrap_or_else(|e| panic!("{e}"));
    let sheet = fixture::text(&fixture::unzip(&done.xlsx), "xl/worksheets/sheet2.xml");
    let cell = |at: String| {
        let Some((_, c)) = sheet.split_once(&format!("r=\"{at}\"")) else {
            return "-".to_owned();
        };
        let c = c.split_once('>').map_or("", |c| c.1);
        let c = c.split("<c ").next().unwrap_or_default();
        match c.split_once("<v>") {
            Some((_, v)) => {
                let v = v.split_once("</v>").unwrap().0;
                v.parse().map_or(v.to_owned(), |n: f64| {
                    ((n * 1000.0).round() / 1000.0).to_string()
                })
            }
            None => "-".to_owned(),
        }
    };
    (5..=11)
        .map(|r| ["B", "C", "D"].map(|c| cell(format!("{c}{r}"))).join(" "))
        .collect()
}

fn check(value: Value, want: [&str; 7]) {
    assert_eq!(shown(value.clone()), want, "{value}");
}

#[test]
fn parts_of_a_whole() {
    let v = |kind: &str| json!({ "field": "Amount", "show_as": kind });
    check(
        v("percent-of-total"),
        [
            "0.3 0.3 0.6",
            "0.1 0.3 0.4",
            "0.2 0 0.2",
            "0.15 0.25 0.4",
            "0.15 0 0.15",
            "0 0.25 0.25",
            "0.45 0.55 1",
        ],
    );
    check(
        v("percent-of-row"),
        [
            "0.5 0.5 1",
            "0.25 0.75 1",
            "1 0 1",
            "0.375 0.625 1",
            "1 0 1",
            "0 1 1",
            "0.45 0.55 1",
        ],
    );
    check(
        v("percent-of-parent-row"),
        [
            "0.667 0.545 0.6",
            "0.333 1 0.667",
            "0.667 0 0.333",
            "0.333 0.455 0.4",
            "1 0 0.375",
            "0 1 0.625",
            "1 1 1",
        ],
    );
}

#[test]
fn along_a_field() {
    check(
        json!({ "field": "Amount", "show_as": "running-total", "along": "Year" }),
        [
            "30 60 -", "10 40 -", "20 20 -", "15 40 -", "15 15 -", "0 25 -", "45 100 -",
        ],
    );
    check(
        json!({ "field": "Amount", "show_as": "difference", "along": "Year" }),
        [
            "- 0 -", "- 20 -", "- -20 -", "- 10 -", "- -15 -", "- 25 -", "- 10 -",
        ],
    );
    check(
        json!({ "field": "Amount", "show_as": "rank-largest", "along": "Region" }),
        [
            "1 1 1", "2 1 1", "1 - 2", "2 2 2", "1 - 2", "- 1 1", "- - -",
        ],
    );
}

#[test]
fn excel_is_told() {
    let parts = |v: Value| {
        let done = heseb::render(&book(v).to_string(), &Limits::default()).unwrap();
        fixture::text(
            &fixture::unzip(&done.xlsx),
            "xl/pivotTables/pivotTable1.xml",
        )
        .to_owned()
    };
    let old =
        parts(json!({ "field": "Amount", "show_as": "percent-of", "along": "Year", "from": 2025 }));
    assert!(old.contains("showDataAs=\"percent\""), "{old}");
    assert!(old.contains("baseField=\"2\" baseItem=\"1\""), "{old}");
    let new = parts(json!({ "field": "Amount", "show_as": "rank-smallest", "along": "Region" }));
    assert!(new.contains("pivotShowAs=\"rankAscending\""), "{new}");
}

#[test]
fn what_cannot_be_is_said() {
    for (value, says) in [
        (
            json!({ "field": "Amount", "show_as": "running-total" }),
            "needs the field along which",
        ),
        (
            json!({ "field": "Amount", "show_as": "running-total", "along": "Amount" }),
            "is not in \"rows\" or \"columns\"",
        ),
        (
            json!({ "field": "Amount", "show_as": "index", "along": "Year" }),
            "takes no \"along\"",
        ),
        (
            json!({ "field": "Amount", "along": "Year" }),
            "belongs to \"show_as\"",
        ),
        (
            json!({ "field": "Amount", "show_as": "percent-of", "along": "Year", "from": 1999 }),
            "1999",
        ),
        (json!({ "field": "Amount", "show_as": "halves" }), "halves"),
    ] {
        match heseb::render(&book(value.clone()).to_string(), &Limits::default()) {
            Err(Error::Invalid(all)) => {
                assert!(
                    all.iter().any(|p| p.message.contains(says)),
                    "{value}: {all:?}"
                );
            }
            other => panic!("{value}: {:?}", other.map(|d| d.xlsx.len())),
        }
    }
}
