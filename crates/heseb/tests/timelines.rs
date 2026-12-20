//! Timelines: bars of dates that filter pivot tables from one day to
//! another. The numbers are those Excel shows once it has filled the tables
//! again, and Excel keeps each timeline joined to its pivot tables.

use std::collections::BTreeMap;

use heseb::{Error, Limits};
use serde_json::{Value, json};

mod fixture;

/// Days with and without times, and an empty cell.
fn data() -> Value {
    json!({ "name": "Data", "cells": { "C2:C9": { "format": "dd.mm.yyyy hh:mm" } }, "rows": [
        ["Region", "Kind", "Day", "Qty"],
        ["East", "A", { "date": "2025-12-31" }, 1],
        ["East", "B", { "datetime": "2026-01-01T00:00" }, 2],
        ["West", "A", { "datetime": "2026-02-14T12:30" }, 4],
        ["West", "B", { "datetime": "2026-03-31T23:59" }, 8],
        ["North", "A", { "date": "2026-04-01" }, 16],
        ["North", "B", null, 32],
        ["East", "A", { "date": "2026-07-09" }, 64]
    ] })
}

fn book(sheet: Value) -> Value {
    json!({ "heseb": 1, "lang": "de", "sheets": [data(), sheet] })
}

/// The first quarter of 2026.
fn first_quarter() -> Value {
    json!({ "Day": { "when": "between", "min": { "date": "2026-01-01" }, "max": { "date": "2026-03-31" } } })
}

fn made(book: &Value) -> BTreeMap<String, Vec<u8>> {
    let done =
        heseb::render(&book.to_string(), &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    fixture::unzip(&done.xlsx)
}

fn refused(book: &Value) -> String {
    match heseb::render(&book.to_string(), &Limits::default()) {
        Err(Error::Invalid(p)) => p
            .iter()
            .map(|p| format!("{}: {}", p.path, p.message))
            .collect(),
        Err(e) => panic!("{e}"),
        Ok(_) => panic!("it was done"),
    }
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

/// The labels in one column and the numbers in the next few, line by line.
fn lines(cells: &BTreeMap<String, String>, cols: &str, from: u32) -> Vec<String> {
    (from..)
        .map_while(|r| {
            let mut line = Vec::new();
            for (i, c) in cols.chars().enumerate() {
                match cells.get(&format!("{c}{r}")) {
                    Some(v) => line.push(v.clone()),
                    None if i == 0 => return None,
                    None => line.push(String::new()),
                }
            }
            Some(line.join(" "))
        })
        .collect()
}

#[test]
fn a_timeline_chooses_whole_days() {
    let parts = made(&book(json!({ "name": "S",
        "pivots": [{ "name": "P", "source": "Data!A1:D8", "at": "A3", "rows": ["Region"],
            "values": ["Qty"], "filter": first_quarter() }],
        "timelines": [{ "pivot": "P", "column": "Day", "at": "E3", "level": "quarters" }],
        "cells": { "E1": { "formula": "=GETPIVOTDATA(\"Qty\",A3)" } } })));
    let cells = shown(&parts, 2);
    // The last day counts with its evening; the empty cell and the days
    // around do not.
    assert_eq!(
        lines(&cells, "AB", 4),
        ["East 2", "West 12", "Gesamtergebnis 14"]
    );
    assert_eq!(cells["E1"], "14");
    let cache = fixture::text(&parts, "xl/timelineCaches/timelineCache1.xml");
    assert!(cache.contains("name=\"NativeTimeline_Day\" sourceName=\"Day\"><pivotTables><pivotTable tabId=\"2\" name=\"P\"/></pivotTables><state minimalRefreshVersion=\"6\" lastRefreshVersion=\"6\" pivotCacheId=\"1\" filterType=\"dateBetween\"><selection startDate=\"2026-01-01T00:00:00\" endDate=\"2026-03-31T00:00:00\"/><bounds startDate=\"2025-01-01T00:00:00\" endDate=\"2027-01-01T00:00:00\"/></state>"), "{cache}");
    let shown = fixture::text(&parts, "xl/timelines/timeline1.xml");
    assert!(shown.contains("<timeline name=\"Day\" cache=\"NativeTimeline_Day\" caption=\"Day\" level=\"1\" selectionLevel=\"1\" scrollPosition=\"2026-01-01T00:00:00\" style=\"TimeSlicerStyleLight1\"/>"), "{shown}");
    let table = fixture::text(&parts, "xl/pivotTables/pivotTable1.xml");
    assert!(table.contains("createdVersion=\"6\""), "{table}");
    assert!(table.contains("<filter fld=\"2\" type=\"dateBetween\" evalOrder=\"-1\" id=\"1\" name=\"Day\"><autoFilter ref=\"A1\"><filterColumn colId=\"0\"><customFilters and=\"1\"><customFilter operator=\"greaterThanOrEqual\" val=\"46023\"/><customFilter operator=\"lessThanOrEqual\" val=\"46112\"/>"), "{table}");
    let book = fixture::text(&parts, "xl/workbook.xml");
    assert!(
        book.contains("<definedName name=\"NativeTimeline_Day\">#N/A</definedName>"),
        "{book}"
    );
    assert!(book.contains("<x15:timelineCacheRef r:id="), "{book}");
    let drawing = fixture::text(&parts, "xl/drawings/drawing1.xml");
    assert!(
        drawing.contains("<tsle:timeslicer name=\"Day\"/>"),
        "{drawing}"
    );
    let sheet = fixture::text(&parts, "xl/worksheets/sheet2.xml");
    assert!(sheet.contains("<x15:timelineRef "), "{sheet}");
}

#[test]
fn one_timeline_filters_several_and_others_count_after_it() {
    let b = json!({ "heseb": 1, "lang": "de", "sheets": [data(),
        { "name": "S", "pivots": [
            { "name": "P", "source": "Data!A1:D8", "at": "A3", "rows": ["Kind"], "values": ["Qty"],
              "filter": first_quarter() },
            { "name": "Q", "source": "Data!A1:D8", "at": "A12", "rows": ["Region"], "values": ["Qty"],
              "filter": { "Day": first_quarter()["Day"], "Region": { "when": "top", "value": 1, "by": "Summe von Qty" } } }],
          "timelines": [{ "pivot": ["P", "Q"], "column": "Day", "at": "E3", "title": false }] }] });
    let parts = made(&b);
    let cells = shown(&parts, 2);
    assert_eq!(lines(&cells, "AB", 4), ["A 4", "B 10", "Gesamtergebnis 14"]);
    // The highest within the days chosen.
    assert_eq!(lines(&cells, "AB", 13), ["West 12", "Gesamtergebnis 12"]);
    let shown = fixture::text(&parts, "xl/timelines/timeline1.xml");
    assert!(shown.contains("showHeader=\"0\""), "{shown}");
    let cache = fixture::text(&parts, "xl/timelineCaches/timelineCache1.xml");
    assert!(
        cache.contains("<pivotTable tabId=\"2\" name=\"P\"/><pivotTable tabId=\"2\" name=\"Q\"/>"),
        "{cache}"
    );
}

#[test]
fn what_a_timeline_cannot_do_is_told() {
    let sheet = |filter: Value, timelines: Value| {
        book(json!({ "name": "S",
            "pivots": [{ "name": "P", "source": "Data!A1:D8", "at": "A3", "rows": ["Region"],
                "values": ["Qty"], "filter": filter }],
            "timelines": timelines }))
    };
    let one = json!([{ "pivot": "P", "column": "Day", "at": "E3" }]);
    let p = refused(&sheet(
        json!({}),
        json!([{ "pivot": "P", "column": "Kind", "at": "E3" }]),
    ));
    assert!(p.contains("a timeline needs dates"), "{p}");
    let p = refused(&sheet(
        json!({ "Day": { "when": ">=", "value": { "date": "2026-01-01" } } }),
        one.clone(),
    ));
    assert!(p.contains("chooses the days between two dates"), "{p}");
    let p = refused(&sheet(
        json!({ "Day": { "when": "between", "min": { "date": "2026-03-01" }, "max": { "date": "2026-01-01" } } }),
        one.clone(),
    ));
    assert!(p.contains("the last day comes before the first"), "{p}");
    let two = json!([{ "pivot": "P", "column": "Day", "at": "E3" }, { "pivot": "P", "column": "Day", "at": "E13" }]);
    let p = refused(&sheet(json!({}), two));
    assert!(p.contains("another timeline for this column"), "{p}");
    let p = refused(&sheet(
        json!({}),
        json!([{ "pivot": "P", "column": "Day", "at": "E3", "style": "medium2" }]),
    ));
    assert!(p.contains("is not a look of timelines"), "{p}");
    // Without a filter it chooses all days.
    let parts = made(&sheet(json!({}), one));
    let cache = fixture::text(&parts, "xl/timelineCaches/timelineCache1.xml");
    assert!(cache.contains("filterType=\"unknown\"><bounds "), "{cache}");
}

#[test]
fn timelines_join_an_existing_workbook_and_leave_it() {
    let host = heseb::render(
        &json!({ "heseb": 1, "sheets": [data(), { "name": "Empty", "rows": [["x"]] }] })
            .to_string(),
        &Limits::default(),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let change = json!({ "heseb": 1, "add": { "Empty": {
        "pivots": [{ "name": "G", "source": "Data!A1:D8", "at": "A3", "rows": ["Region"],
            "values": ["Qty"], "filter": first_quarter() }],
        "timelines": [{ "pivot": "G", "column": "Day", "at": "E3" }] } } });
    let done = heseb::edit::edit(&host.xlsx, &change.to_string(), &Limits::default())
        .unwrap_or_else(|e| panic!("{e}"));
    let parts = fixture::unzip(&done.xlsx);
    assert_eq!(
        lines(&shown(&parts, 2), "AB", 4),
        ["East 2", "West 12", "Grand Total 14"]
    );
    let book = fixture::text(&parts, "xl/workbook.xml");
    assert!(book.contains("NativeTimeline_Day"), "{book}");
    assert!(
        parts.keys().any(|k| k.starts_with("xl/timelineCaches/")),
        "{:?}",
        parts.keys()
    );
    // Taken out again, it takes its days along.
    let gone = json!({ "heseb": 1, "remove": { "Empty": { "timelines": ["Day"] } } });
    let done = heseb::edit::edit(&done.xlsx, &gone.to_string(), &Limits::default())
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(
        done.warnings
            .iter()
            .any(|w| w.message.contains("loses the days its timeline chose")),
        "{:?}",
        done.warnings
    );
    let parts = fixture::unzip(&done.xlsx);
    assert!(
        !parts.keys().any(|k| k.contains("timeline")),
        "{:?}",
        parts.keys()
    );
    let table = parts
        .iter()
        .find(|(k, _)| k.starts_with("xl/pivotTables/pivotTable") && k.ends_with(".xml"))
        .map(|(_, v)| String::from_utf8_lossy(v).into_owned())
        .unwrap_or_default();
    assert!(!table.contains("<filters"), "{table}");
}

fn edited(xlsx: &[u8], change: &Value) -> heseb::edit::Edited {
    heseb::edit::edit(xlsx, &change.to_string(), &Limits::default())
        .unwrap_or_else(|e| panic!("{e}"))
}

fn edit_refused(xlsx: &[u8], change: &Value) -> String {
    match heseb::edit::edit(xlsx, &change.to_string(), &Limits::default()) {
        Err(Error::Invalid(p)) => p
            .iter()
            .map(|p| format!("{}: {}", p.path, p.message))
            .collect(),
        Err(e) => panic!("{e}"),
        Ok(_) => panic!("it was done"),
    }
}

/// The parts whose names begin so, as text.
fn all_of(parts: &BTreeMap<String, Vec<u8>>, start: &str) -> Vec<String> {
    (parts.iter())
        .filter(|(k, _)| k.starts_with(start) && k.ends_with(".xml"))
        .map(|(_, v)| String::from_utf8_lossy(v).into_owned())
        .collect()
}

#[test]
fn several_timelines_filter_one_pivot_table_and_agree() {
    let rows = json!([
        ["Region", "Day", "Sent", "Qty"],
        ["East", { "date": "2026-01-10" }, { "date": "2026-02-01" }, 1],
        ["West", { "date": "2026-02-10" }, { "date": "2026-05-01" }, 2],
        ["West", { "date": "2026-06-10" }, { "date": "2026-02-01" }, 4]
    ]);
    let filter = json!({
        "Day": { "when": "between", "min": { "date": "2026-01-01" }, "max": { "date": "2026-03-31" } },
        "Sent": { "when": "between", "min": { "date": "2026-01-01" }, "max": { "date": "2026-03-31" } } });
    let parts = made(&json!({ "heseb": 1, "lang": "de", "sheets": [
        { "name": "D", "cells": { "B2:C4": { "format": "date" } }, "rows": rows },
        { "name": "S", "pivots": [{ "name": "P", "source": "D!A1:D4", "at": "A3",
            "rows": ["Region"], "values": ["Qty"], "filter": filter }],
          "timelines": [{ "pivot": "P", "column": "Day", "at": "E3" },
                        { "pivot": "P", "column": "Sent", "at": "E12" }] }] }));
    assert_eq!(
        lines(&shown(&parts, 2), "AB", 4),
        ["East 1", "Gesamtergebnis 1"]
    );
    let table = fixture::text(&parts, "xl/pivotTables/pivotTable1.xml");
    assert_eq!(table.matches("<filters").count(), 1, "{table}");
    assert!(table.contains("<filters count=\"2\"><filter fld=\"1\" type=\"dateBetween\" evalOrder=\"-1\" id=\"1\" name=\"Day\">"), "{table}");
    assert!(
        table.contains(
            "<filter fld=\"2\" type=\"dateBetween\" evalOrder=\"-1\" id=\"2\" name=\"Sent\">"
        ),
        "{table}"
    );

    // Pivot tables of one timeline choose the same days; and the days
    // begin on 1 March 1900.
    let mut other = data();
    other["name"] = json!("Data");
    for (sheet, said) in [
        (
            json!({ "name": "S", "pivots": [
                { "name": "P", "source": "Data!A1:D8", "at": "A3", "rows": ["Region"], "values": ["Qty"],
                  "filter": { "Day": { "when": "between", "min": { "date": "2026-01-01" }, "max": { "date": "2026-02-14" } } } },
                // The same dates of the source, but other days.
                { "name": "Q", "source": "Data!A1:D8", "at": "D3", "rows": ["Kind"], "values": ["Qty"],
                  "filter": { "Day": { "when": "between", "min": { "date": "2026-01-01" }, "max": { "date": "2026-03-30" } } } }],
              "timelines": [{ "pivot": ["P", "Q"], "column": "Day" }] }),
            "choose other days for this column",
        ),
        (
            json!({ "name": "S", "pivots": [{ "name": "P", "source": "Data!A1:D8", "at": "A3",
                "rows": ["Region"], "values": ["Qty"],
                "filter": { "Day": { "when": "between", "min": 0, "max": 60 } } }],
              "timelines": [{ "pivot": "P", "column": "Day" }] }),
            "a timeline chooses days from 1 March 1900 on",
        ),
    ] {
        let problems = refused(&book(sheet));
        assert!(problems.contains(said), "{problems}");
    }
}

#[test]
fn timelines_join_pivot_tables_a_workbook_has() {
    let host = heseb::render(
        &json!({ "heseb": 1, "lang": "de", "sheets": [data(),
            { "name": "S", "pivots": [
                { "name": "P", "source": "Data!A1:D8", "at": "A3", "rows": ["Region"], "values": ["Qty"] },
                { "name": "Q", "source": "Data!A1:D8", "at": "D3", "rows": ["Kind"], "values": ["Qty"] }] }] })
        .to_string(),
        &Limits::default(),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let change = json!({ "heseb": 1, "add": { "S": { "timelines": [
        { "pivot": ["P", "Q"], "column": "Day", "at": "G3", "level": "quarters" }] } } });
    let done = edited(&host.xlsx, &change);
    let parts = fixture::unzip(&done.xlsx);
    // It shows what they count: all days. Their numbers stay.
    assert_eq!(
        lines(&shown(&parts, 2), "AB", 4),
        ["East 67", "North 48", "West 12", "Gesamtergebnis 127"]
    );
    let caches = all_of(&parts, "xl/timelineCaches/");
    assert_eq!(caches.len(), 1);
    assert!(caches[0].contains("<pivotTables><pivotTable tabId=\"2\" name=\"P\"/><pivotTable tabId=\"2\" name=\"Q\"/></pivotTables><state minimalRefreshVersion=\"6\" lastRefreshVersion=\"6\" pivotCacheId=\"2\" filterType=\"unknown\"><bounds startDate=\"2025-01-01T00:00:00\" endDate=\"2027-01-01T00:00:00\"/></state>"), "{}", caches[0]);
    for table in all_of(&parts, "xl/pivotTables/") {
        assert!(table.contains("updatedVersion=\"6\""), "{table}");
        assert!(!table.contains("<filters"), "{table}");
    }

    // One more for one of them, a slicer for the column, a column without
    // dates.
    for (asked, said) in [
        (
            json!({ "timelines": [{ "pivot": "P", "column": "Day" }] }),
            "the pivot table \"P\" has a timeline for this column already",
        ),
        (
            json!({ "timelines": [{ "pivot": ["P", "Q"], "column": "Region" }] }),
            "a timeline needs dates",
        ),
        (
            json!({ "timelines": [{ "pivot": "P", "column": "Nope" }] }),
            "has no column \"Nope\"",
        ),
    ] {
        let change = json!({ "heseb": 1, "add": { "S": asked } });
        let problems = edit_refused(&done.xlsx, &change);
        assert!(problems.contains(said), "{problems}");
    }
    let change = json!({ "heseb": 1, "add": { "S": {
        "timelines": [{ "pivot": "P", "column": "Day" }],
        "slicers": [{ "pivot": "P", "column": "Day" }] } } });
    let problems = edit_refused(&host.xlsx, &change);
    assert!(
        problems.contains("gets a slicer for this column"),
        "{problems}"
    );
}

#[test]
fn timelines_come_along_with_copied_sheets() {
    let host = heseb::render(
        &book(
            json!({ "name": "T", "pivots": [{ "name": "G", "source": "Data!A1:D8",
            "at": "A3", "rows": ["Region"], "values": ["Qty"], "filter": first_quarter() }],
            "timelines": [{ "pivot": "G", "column": "Day", "at": "E3", "level": "days" }] }),
        )
        .to_string(),
        &Limits::default(),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let mut sheets = book(Value::Null)["sheets"].clone();
    sheets[1] = json!({ "name": "H", "pivots": [{ "name": "H", "source": "Data!A1:D8",
        "at": "A3", "rows": ["Kind"], "values": ["Qty"], "filter": first_quarter() }] });
    sheets
        .as_array_mut()
        .unwrap()
        .push(json!({ "name": "B", "rows": [["here"]],
        "timelines": [{ "pivot": "H", "column": "Day", "at": "B3", "title": false }] }));
    let other = heseb::render(
        &json!({ "heseb": 1, "lang": "de", "sheets": sheets }).to_string(),
        &Limits::default(),
    )
    .unwrap_or_else(|e| panic!("{e}"));

    // The copy of the pivot table keeps its days, and a timeline of its own
    // shows them.
    let done = edited(
        &host.xlsx,
        &json!({ "heseb": 1, "sheets": [{ "copy": "T", "as": "T2" }] }),
    );
    assert!(done.warnings.is_empty(), "{:?}", done.warnings);
    let parts = fixture::unzip(&done.xlsx);
    assert_eq!(
        lines(&shown(&parts, 3), "AB", 4),
        ["East 2", "West 12", "Gesamtergebnis 14"]
    );
    let caches = all_of(&parts, "xl/timelineCaches/");
    assert_eq!(caches.len(), 2);
    let copy = caches.iter().find(|c| c.contains("tabId=\"3\"")).unwrap();
    assert!(copy.contains("filterType=\"dateBetween\"><selection startDate=\"2026-01-01T00:00:00\" endDate=\"2026-03-31T00:00:00\"/>"), "{copy}");
    let shown = all_of(&parts, "xl/timelines/").concat();
    assert!(shown.contains("level=\"3\""), "{shown}");

    // A timeline on another sheet than its pivot table is one more view of
    // the same.
    let done = edited(
        &other.xlsx,
        &json!({ "heseb": 1, "sheets": [{ "copy": "B", "as": "B2" }] }),
    );
    assert!(done.warnings.is_empty(), "{:?}", done.warnings);
    let parts = fixture::unzip(&done.xlsx);
    assert_eq!(all_of(&parts, "xl/timelineCaches/").len(), 1);
    let shown = all_of(&parts, "xl/timelines/");
    assert_eq!(shown.len(), 2);
    for one in shown {
        assert!(
            one.contains("cache=\"NativeTimeline_Day\" caption=\"Day\" showHeader=\"0\""),
            "{one}"
        );
    }
}

/// The workbook with some of its parts changed.
fn altered(xlsx: &[u8], change: impl Fn(&str, String) -> String) -> Vec<u8> {
    let parts: Vec<(String, Vec<u8>)> = fixture::unzip(xlsx)
        .into_iter()
        .map(|(name, bytes)| {
            let text = String::from_utf8_lossy(&bytes).into_owned();
            let new = change(&name, text);
            (name, new.into_bytes())
        })
        .collect();
    fixture::zip_of(&parts)
}

#[test]
fn timelines_of_a_workbook_are_respected() {
    let host = heseb::render(
        &json!({ "heseb": 1, "lang": "de", "sheets": [data(),
            { "name": "S", "pivots": [
                { "name": "P", "source": "Data!A1:D8", "at": "A3", "rows": ["Region"], "values": ["Qty"] },
                { "name": "Q", "source": "Data!A1:D8", "at": "D3", "rows": ["Kind"], "values": ["Qty"] }],
              "timelines": [{ "pivot": "P", "column": "Day", "at": "G3" }] }] })
        .to_string(),
        &Limits::default(),
    )
    .unwrap_or_else(|e| panic!("{e}"));

    // A slicer for the column of a timeline.
    let change =
        json!({ "heseb": 1, "add": { "S": { "slicers": [{ "pivot": "P", "column": "Day" }] } } });
    let problems = edit_refused(&host.xlsx, &change);
    assert!(
        problems.contains("has a timeline for this column"),
        "{problems}"
    );

    // What a timeline remembers keeps its name, also without a defined name
    // for it.
    let bare = altered(&host.xlsx, |name, text| match name {
        "xl/workbook.xml" => text.replace(
            "<definedName name=\"NativeTimeline_Day\">#N/A</definedName>",
            "",
        ),
        _ => text,
    });
    let change = json!({ "heseb": 1, "add": { "S": { "timelines": [{ "pivot": "Q", "column": "Day", "at": "G12" }] } } });
    let parts = fixture::unzip(&edited(&bare, &change).xlsx);
    let caches = all_of(&parts, "xl/timelineCaches/");
    assert_eq!(caches.len(), 2);
    assert!(
        caches.iter().any(|c| c.contains("name=\"Q\"")),
        "{caches:?}"
    );

    // Pivot tables of the same name on two sheets each get one.
    let copied = edited(
        &host.xlsx,
        &json!({ "heseb": 1, "sheets": [{ "copy": "S", "as": "S2" }] }),
    );
    let change = json!({ "heseb": 1, "add": {
        "S": { "timelines": [{ "pivot": "S!Q", "column": "Day", "at": "G20" }] },
        "S2": { "timelines": [{ "pivot": "S2!Q", "column": "Day", "at": "G20" }] } } });
    let parts = fixture::unzip(&edited(&copied.xlsx, &change).xlsx);
    assert_eq!(all_of(&parts, "xl/timelineCaches/").len(), 4);

    // A filter of days that are not whole, and one that is.
    let filtered = |whole: &str| {
        altered(&host.xlsx, |name, text| {
            match name {
            "xl/pivotTables/pivotTable2.xml" => text.replace(
                "<pivotTableStyleInfo",
                &format!("<filters count=\"1\"><filter fld=\"2\" type=\"dateBetween\" evalOrder=\"-1\" id=\"1\" name=\"Day\"><autoFilter ref=\"A1\"><filterColumn colId=\"0\"><customFilters and=\"1\"><customFilter operator=\"greaterThanOrEqual\" val=\"46023\"/><customFilter operator=\"lessThanOrEqual\" val=\"46112\"/></customFilters></filterColumn></autoFilter>{whole}</filter></filters><pivotTableStyleInfo"),
            ),
            _ => text,
        }
        })
    };
    let change = json!({ "heseb": 1, "add": { "S": { "timelines": [{ "pivot": "Q", "column": "Day", "at": "G12" }] } } });
    let problems = edit_refused(&filtered(""), &change);
    assert!(
        problems.contains("otherwise than by the days between two dates"),
        "{problems}"
    );
    let whole = "<extLst><ext uri=\"{0605FD5F-26C8-4aeb-8148-2DB25E43C511}\" xmlns:x15=\"http://schemas.microsoft.com/office/spreadsheetml/2010/11/main\"><x15:pivotFilter useWholeDay=\"1\"/></ext></extLst>";
    let parts = fixture::unzip(&edited(&filtered(whole), &change).xlsx);
    let caches = all_of(&parts, "xl/timelineCaches/").concat();
    assert!(
        caches.contains(
            "<selection startDate=\"2026-01-01T00:00:00\" endDate=\"2026-03-31T00:00:00\"/>"
        ),
        "{caches}"
    );

    // One that cannot be read.
    let broken = altered(&host.xlsx, |name, text| match name {
        "xl/timelineCaches/timelineCache1.xml" => "<timelineCacheDefinition name=\"a\"><x".into(),
        _ => text,
    });
    let change = json!({ "heseb": 1, "add": { "S": { "slicers": [{ "pivot": "Q", "column": "Kind", "at": "J3" }] } } });
    match heseb::edit::edit(&broken, &change.to_string(), &Limits::default()) {
        Err(e) => assert!(
            e.to_string().contains("timelineCache1.xml cannot be read"),
            "{e}"
        ),
        Ok(_) => panic!("a broken part was not noticed"),
    }
}
