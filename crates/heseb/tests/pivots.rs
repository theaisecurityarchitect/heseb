//! Pivot tables and slicers that existing workbooks get and lose.

use std::collections::BTreeMap;
use std::io::{Read, Write};

use heseb::edit::Edited;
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

/// A table, an empty sheet, and a sheet with a pivot table and its slicer.
fn host(date1904: bool) -> Vec<u8> {
    let book = json!({ "heseb": 1, "sheets": [
        { "name": "Data", "tables": [{ "name": "Sales", "at": "A1",
            "columns": ["Region", "Item", { "name": "Day", "format": "date" }, "Amount",
                { "name": "Twice", "formula": "=[@Amount]*2", "total": "sum" }],
            "rows": [
                ["North", "Desk", { "date": "2026-01-05" }, 10],
                ["South", "Chair", { "date": "2026-01-06" }, 20],
                ["North", "Chair", { "date": "2026-01-05" }, 30]
            ] }] },
        { "name": "Empty", "rows": [["x"]] },
        { "name": "Old",
          "pivots": [{ "name": "First", "source": "Sales", "at": "A3", "rows": ["Region"],
                       "values": [{ "field": "Amount", "function": "sum" }] }],
          "slicers": [{ "pivot": "First", "column": "Region", "at": "F3" }] }
    ] });
    let made =
        heseb::render(&book.to_string(), &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    if !date1904 {
        return made.xlsx;
    }
    altered(&made.xlsx, |name, text| match name {
        "xl/workbook.xml" if text.contains("<workbookPr ") => {
            text.replacen("<workbookPr ", "<workbookPr date1904=\"1\" ", 1)
        }
        _ => text,
    })
}

fn tried(xlsx: &[u8], change: &Value) -> Result<Edited, Error> {
    heseb::edit::edit(xlsx, &change.to_string(), &Limits::default())
}

fn changed(xlsx: &[u8], change: Value) -> Edited {
    tried(xlsx, &change).unwrap_or_else(|e| panic!("{e}"))
}

fn refused(change: Value) -> Vec<Problem> {
    match tried(&host(false), &change) {
        Err(Error::Invalid(p)) => p,
        Err(e) => panic!("{e}"),
        Ok(_) => panic!("{change} was done"),
    }
}

/// What the sheets hold, as `inspect` tells it.
fn seen(xlsx: &[u8], sheet: &str) -> Value {
    let all = heseb::edit::inspect(xlsx, &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    let all = serde_json::to_value(all).expect("JSON");
    let mut sheets = all["sheets"].as_array().expect("sheets").iter();
    sheets
        .find(|s| s["name"] == sheet)
        .expect("the sheet")
        .clone()
}

/// The number a cell holds.
fn number(xlsx: &[u8], sheet: usize, cell: &str) -> f64 {
    let all = parts(xlsx);
    let xml = &all[&format!("xl/worksheets/sheet{sheet}.xml")];
    let from = xml
        .find(&format!("r=\"{cell}\""))
        .unwrap_or_else(|| panic!("no {cell}"));
    let c = &xml[from..];
    let c = &c[c.find("<v>").expect("a value") + 3..];
    c[..c.find('<').expect("an end")].parse().expect("a number")
}

#[test]
fn pivots_sum_up_the_finished_workbook() {
    let change = json!({ "heseb": 1,
        "tables": { "Sales": { "add": [["East", "Desk", { "date": "2026-02-01" }, 5]] } },
        "add": { "Empty": {
            "pivots": [{ "name": "New", "source": "Sales", "at": "C3", "rows": ["Region"],
                         "values": [{ "field": "Twice", "function": "sum" }] }],
            "slicers": [{ "pivot": "New", "column": "Item", "at": "H3" }] },
          "Data": { "slicers": [{ "table": "Sales", "column": "Region", "at": "H2" }] } } });
    let done = changed(&host(false), change);
    // East, North, South and all of them, with the row that came in.
    for (cell, n) in [("D4", 10.0), ("D5", 80.0), ("D6", 40.0), ("D7", 130.0)] {
        assert_eq!(number(&done.xlsx, 2, cell), n, "{cell}");
    }
    let empty = seen(&done.xlsx, "Empty");
    assert_eq!(empty["pivots"][0]["name"], "New");
    assert_eq!(empty["pivots"][0]["at"], "C3:D7");
    assert_eq!(empty["slicers"][0]["name"], "Item");
    assert_eq!(seen(&done.xlsx, "Data")["slicers"][0]["name"], "Region 1");
    // Every part is named once, and every relation leads to one.
    let all = parts(&done.xlsx);
    let types = &all["[Content_Types].xml"];
    for name in all
        .keys()
        .filter(|n| n.contains("pivotTable") || n.contains("slicer"))
    {
        if name.ends_with(".xml") {
            assert_eq!(types.matches(&format!("\"/{name}\"")).count(), 1, "{name}");
        }
    }
    assert_eq!(all["xl/workbook.xml"].matches("<pivotCache ").count(), 2);
}

#[test]
fn pivots_that_are_there_get_slicers() {
    let host = host(false);
    let change = json!({ "heseb": 1, "cells": { "Data": { "B2": "Lamp" } },
        "add": { "Empty": { "slicers": [{ "pivot": "First", "column": "Item", "at": "C3" }] } } });
    let done = changed(&host, change);
    assert_eq!(seen(&done.xlsx, "Empty")["slicers"][0]["name"], "Item");
    let all = parts(&done.xlsx);
    let cache = all
        .iter()
        .find(|(n, _)| n.contains("pivotCacheDefinition1.xml"));
    let cache = cache.expect("the cache").1;
    assert!(cache.contains("Lamp"), "{cache}");
    let table = &all["xl/pivotTables/pivotTable1.xml"];
    assert!(table.contains("t=\"default\""), "{table}");

    // A second slicer for the same column filters together with the first.
    let change = json!({ "heseb": 1, "add": { "Empty": {
        "slicers": [{ "pivot": "First", "column": "Region", "at": "C3" }] } } });
    let done = changed(&host, change);
    let caches = parts(&done.xlsx);
    let caches = caches
        .keys()
        .filter(|n| n.starts_with("xl/slicerCaches/slicerCache"));
    assert_eq!(caches.count(), 1);
}

/// The pivot table with its days put into years, as Excel stores that.
fn grouped(more: impl Fn(&str, String) -> String) -> Vec<u8> {
    altered(&host(false), |name, text| {
        let text = match name {
            "xl/pivotCache/pivotCacheDefinition1.xml" => {
                let field = "<cacheField name=\"Years (Day)\" numFmtId=\"0\" databaseField=\"0\">\
                    <fieldGroup base=\"2\"><rangePr groupBy=\"years\" startDate=\"2025-01-05T00:00:00\" \
                    endDate=\"2026-01-07T00:00:00\"/><groupItems count=\"4\"><s v=\"&lt;05.01.25\"/>\
                    <s v=\"2025\"/><s v=\"2026\"/><s v=\">07.01.26\"/></groupItems></fieldGroup></cacheField>\
                    <cacheField name=\"Worked\" numFmtId=\"0\" formula=\"Amount*3\" databaseField=\"0\"/>";
                text.replace("</cacheFields>", &format!("{field}</cacheFields>"))
            }
            "xl/pivotTables/pivotTable1.xml" => text.replace(
                "</pivotFields>",
                "<pivotField showAll=\"0\"/><pivotField showAll=\"0\"/></pivotFields>",
            ),
            _ => text,
        };
        more(name, text)
    })
}

/// A slicer for a column of the pivot table that is there.
fn slicer(column: &str) -> Value {
    json!({ "heseb": 1, "add": { "Empty": {
        "slicers": [{ "pivot": "First", "column": column, "at": "C3" }] } } })
}

#[test]
fn slicers_for_groups_and_for_data_from_outside() {
    let done = changed(&grouped(|_, t| t), slicer("Years (Day)"));
    let all = parts(&done.xlsx);
    let made = all
        .values()
        .find(|t| t.contains("sourceName=\"Years (Day)\""));
    let made = made.expect("the slicer");
    let order: Vec<usize> = (0..4)
        .map(|x| made.find(&format!("<i x=\"{x}\"")).expect("a button"))
        .collect();
    assert!(order.is_sorted(), "{made}");
    // It stands nowhere in the pivot table, which now lists its groups.
    let table = &all["xl/pivotTables/pivotTable1.xml"];
    let at = table.find("x=\"3\"/>").expect("the last group");
    assert!(table[at..].contains("t=\"default\""), "{table}");

    // Excel has none for what a pivot table calculates.
    match tried(&grouped(|_, t| t), &slicer("Worked")) {
        Err(Error::Invalid(p)) => assert!(p[0].message.contains("calculated"), "{p:?}"),
        _ => panic!("it was done"),
    }

    // A source in another file, whose sheet is called as one here: the
    // labels are those the file lists, not those of the cells here.
    let outside = |name: &str, text: String| {
        if name != "xl/pivotCache/pivotCacheDefinition1.xml" {
            return text;
        }
        let at = text.find("<worksheetSource").expect("a source");
        let end = at + text[at..].find('>').expect("an end") + 1;
        let new = "<worksheetSource ref=\"A1:E4\" sheet=\"Data\" r:id=\"rId9\" \
            xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"/>";
        format!("{}{new}{}", &text[..at], &text[end..])
            .replace("<s v=\"North\"/>", "<s v=\"Far\" u=\"1\"/>")
    };
    let done = changed(&grouped(outside), slicer("Region"));
    let all = parts(&done.xlsx);
    let cache = &all["xl/pivotCache/pivotCacheDefinition1.xml"];
    assert!(cache.contains("Far") && !cache.contains("North"), "{cache}");
    changed(&grouped(outside), slicer("Years (Day)"));
}

#[test]
fn sources_with_an_empty_place_for_their_number() {
    // Excel writes it into every workbook it saves, and repairs one that has
    // it twice.
    let host = altered(&host(false), |name, text| {
        if name != "xl/pivotCache/pivotCacheDefinition1.xml" {
            return text;
        }
        let at = text.find(" pivotCacheId=\"").expect("a number");
        let end = at + 15 + text[at + 15..].find('"').expect("an end") + 1;
        format!("{}{}", &text[..at], &text[end..])
    });
    let done = changed(&host, slicer("Item"));
    let all = parts(&done.xlsx);
    let cache = &all["xl/pivotCache/pivotCacheDefinition1.xml"];
    assert_eq!(cache.matches("725AE2AE").count(), 1, "{cache}");
    assert_eq!(cache.matches("pivotCacheId=").count(), 1, "{cache}");
}

#[test]
fn pivots_and_slicers_go_without_a_trace() {
    let change = json!({ "heseb": 1, "remove": { "Old": { "pivots": true, "slicers": true } } });
    let done = changed(&host(false), change);
    let all = parts(&done.xlsx);
    for (name, text) in &all {
        assert!(
            !name.contains("pivot") && !name.contains("slicer"),
            "{name}"
        );
        if name != "xl/sharedStrings.xml" && name != "xl/styles.xml" {
            assert!(
                !text.contains("pivot") && !text.contains("licer"),
                "{name}: {text}"
            );
        }
    }
    let old = seen(&done.xlsx, "Old");
    assert!(old["pivots"].as_array().is_none_or(Vec::is_empty));
    assert!(!all["xl/worksheets/sheet3.xml"].contains("<v>"));

    // The slicer of a pivot table goes along, with a warning; another may
    // take the place in the same change.
    let change = json!({ "heseb": 1, "remove": { "Old": { "pivots": ["first"] } },
        "add": { "Old": { "pivots": [{ "name": "First", "source": "Sales", "at": "A3",
            "rows": ["Item"], "values": [{ "field": "Amount", "function": "sum" }] }] } } });
    let done = changed(&host(false), change);
    assert!(
        done.warnings.iter().any(|w| w.message.contains("slicer")),
        "{:?}",
        done.warnings
    );
    assert_eq!(number(&done.xlsx, 3, "B4"), 50.0);
    let old = seen(&done.xlsx, "Old");
    assert_eq!(old["pivots"].as_array().map(Vec::len), Some(1));
    assert!(old["slicers"].as_array().is_none_or(Vec::is_empty));
}

#[test]
fn what_cannot_be_is_said() {
    let sums = json!([{ "field": "Amount", "function": "sum" }]);
    let pivot = |name: &str, source: &str, at: &str| json!({ "pivots": [{ "name": name, "source": source, "at": at, "rows": ["Region"], "values": sums }] });
    let cases = [
        (
            json!({ "add": { "Empty": pivot("N", "Sale", "C3") } }),
            "Sale",
        ),
        (
            json!({ "add": { "Empty": pivot("N", "Sales", "A1") } }),
            "would run into the cell A1",
        ),
        (
            json!({ "add": { "Old": pivot("N", "Sales", "A4") } }),
            "the pivot table \"First\"",
        ),
        (
            json!({ "add": { "Data": pivot("N", "Sales", "B2") } }),
            "its own source",
        ),
        (
            json!({ "add": { "Nowhere": pivot("N", "Sales", "B2") } }),
            "Nowhere",
        ),
        (
            json!({ "add": { "Empty": { "slicers": [{ "pivot": "Firs", "column": "Item", "at": "C3" }] } } }),
            "Firs",
        ),
        (
            json!({ "add": { "Empty": { "slicers": [{ "pivot": "First", "column": "Itm", "at": "C3" }] } } }),
            "no column \"Itm\"",
        ),
        (
            json!({ "add": { "Empty": { "slicers": [{ "table": "Sales", "column": "Item", "at": "C3" }] } } }),
            "Sales",
        ),
        (
            json!({ "remove": { "Old": { "pivots": ["Frst"] } } }),
            "\"Frst\"",
        ),
        (
            json!({ "remove": { "Old": { "slicers": ["Item"] } } }),
            "\"Item\"",
        ),
    ];
    for (mut change, words) in cases {
        change["heseb"] = 1.into();
        let told = refused(change.clone());
        assert!(
            told.iter().any(|p| p.message.contains(words)),
            "{change}: {told:?}"
        );
        assert!(
            told.iter().all(|p| !p.path.starts_with("/sheets")),
            "{told:?}"
        );
    }
}

#[test]
fn days_from_1904_stay_days() {
    let change = json!({ "heseb": 1, "add": { "Empty": { "pivots": [{ "name": "Days", "source": "Sales",
        "at": "C3", "rows": ["Day"], "values": [{ "field": "Amount", "function": "sum" }] }] } } });
    let plain = changed(&host(false), change.clone());
    let early = changed(&host(true), change);
    // The same numbers are in the cells: they are counted from another day.
    assert_eq!(number(&plain.xlsx, 2, "C4"), number(&early.xlsx, 2, "C4"));
    let cache = |x: &[u8]| {
        let all = parts(x);
        let mut caches = all
            .iter()
            .filter(|(n, _)| n.contains("pivotCacheDefinition") && n.ends_with(".xml"));
        caches.next_back().expect("a cache").1.clone()
    };
    assert!(cache(&plain.xlsx).contains("2026-01-05"));
    assert!(cache(&early.xlsx).contains("2030-01-06"));
}

#[test]
fn timelines_count_days_from_1904_too() {
    // A new pivot table without a filter of its days, and one there is.
    let change = json!({ "heseb": 1, "add": {
        "Empty": { "pivots": [{ "name": "Days", "source": "Sales", "at": "C3", "rows": ["Item"],
            "values": ["Amount"] }],
            "timelines": [{ "pivot": "Days", "column": "Day", "at": "H3" }] },
        "Old": { "timelines": [{ "pivot": "First", "column": "Day", "at": "F20" }] } } });
    let early = changed(&host(true), change);
    let all = parts(&early.xlsx);
    let caches: Vec<&String> = (all.iter())
        .filter(|(n, _)| n.starts_with("xl/timelineCaches/"))
        .map(|(_, t)| t)
        .collect();
    assert_eq!(caches.len(), 2);
    for c in caches {
        assert!(
            c.contains(
                "<bounds startDate=\"2030-01-01T00:00:00\" endDate=\"2031-01-01T00:00:00\"/>"
            ),
            "{c}"
        );
    }
}

#[test]
fn how_many_are_added_is_bounded() {
    let one = json!({ "source": "Sales", "at": "C3", "rows": ["Region"], "values": ["Amount"] });
    let many = vec![one; Limits::default().pivots + 1];
    let told = refused(json!({ "heseb": 1, "add": { "Empty": { "pivots": many } } }));
    assert!(told.iter().any(|p| p.message.contains("200")), "{told:?}");
}

#[test]
fn damaged_pivots_never_crash() {
    let host = host(false);
    let all = parts(&host);
    let names: Vec<&String> = all
        .keys()
        .filter(|n| {
            n.contains("ivot")
                || n.contains("licer")
                || n.contains("sheet3")
                || *n == "xl/workbook.xml"
        })
        .collect();
    assert!(names.len() > 6, "{names:?}");
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let mut random = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n.max(1) as u64) as usize
    };
    let changes = [
        json!({ "heseb": 1, "add": { "Empty": { "slicers": [
            { "pivot": "First", "column": "Item", "at": "C3" }, { "pivot": "First", "column": "Region", "at": "G3" }] },
            "Old": { "pivots": [{ "source": "Sales", "at": "K3", "rows": ["Day"], "values": ["Amount"] }] } } }),
        json!({ "heseb": 1, "remove": { "Old": { "pivots": true } } }),
        json!({ "heseb": 1, "remove": { "Old": { "slicers": true } },
            "add": { "Old": { "slicers": [{ "pivot": "First", "column": "Region", "at": "C9" }] } } }),
    ];
    let rounds = std::env::var("ROUNDS").ok().and_then(|r| r.parse().ok());
    let mut done = 0;
    for i in 0..rounds.unwrap_or(300) {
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
            _ => text[at] = ['<', '>', '"', '/', '9', '&', '\'', 'é'][random(8)],
        }
        let text: String = text.into_iter().collect();
        let bad = altered(&host, |n, t| if n == name { text.clone() } else { t });
        done += usize::from(tried(&bad, &changes[i % changes.len()]).is_ok());
    }
    assert!(done > 20, "only {done} were changed");
}
