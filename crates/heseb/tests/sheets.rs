//! Sheets of an existing workbook that are added, copied, renamed, moved
//! and taken out. Files made this way were opened in Excel, with
//! `tools/excel/open.py`.

use std::collections::BTreeMap;
use std::io::Read;

use heseb::book::{Book, ReadLimits};
use heseb::edit::{Edited, edit};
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

fn render(doc: &Value) -> Vec<u8> {
    heseb::render(&doc.to_string(), &Limits::default())
        .unwrap_or_else(|e| panic!("{e}"))
        .xlsx
}

fn done(file: &[u8], change: &Value) -> Edited {
    edit(file, &change.to_string(), &Limits::default()).unwrap_or_else(|e| panic!("{e}"))
}

fn refused(file: &[u8], change: &Value) -> Vec<Problem> {
    match edit(file, &change.to_string(), &Limits::default()) {
        Err(Error::Invalid(p)) => p,
        Err(e) => panic!("{e}"),
        Ok(_) => panic!("{change} was done"),
    }
}

/// The names of the sheets and the formulas and values in their cells.
fn read(xlsx: &[u8]) -> Vec<(String, BTreeMap<String, String>)> {
    let mut book = Book::open(xlsx, &ReadLimits::default()).expect("a workbook");
    (0..book.sheets.len())
        .map(|i| {
            let sheet = book.sheet(i).expect("a sheet");
            let cells = sheet.cells.iter().map(|c| {
                let v = c.value.map_or("", |v| sheet.slice(v));
                let f = c.formula.as_ref().map(|f| format!("={} -> ", f.text));
                (
                    heseb::addr::CellRef::new(c.row, c.col).to_string(),
                    format!("{}{v}", f.unwrap_or_default()),
                )
            });
            (book.sheets[i].name.clone(), cells.collect())
        })
        .collect()
}

fn names(xlsx: &[u8]) -> Vec<String> {
    read(xlsx).into_iter().map(|s| s.0).collect()
}

fn book() -> Vec<u8> {
    render(&json!({ "heseb": 1,
        "names": { "Rate": 0.19, "Total": "=May!$B$6", "First": "=May!$B$2" },
        "sheets": [
            { "name": "May",
              "tables": [{ "at": "A1", "name": "Sales",
                "columns": ["Item", { "name": "Amount" }, { "name": "Gross", "formula": "=[@Amount]*(1+Rate)" }],
                "rows": [["Desk", 320], ["Chair", 140], ["Lamp", 60], ["Desk", 80]] }],
              "cells": {
                "B6": { "formula": "=SUM(Sales[Amount])" }, "C6": { "formula": "=May!B6*2" },
                "D1": { "value": "x", "note": "A note" },
                "D2": { "value": "y", "comment": { "comment": "Why?", "author": "Ann", "replies": [{ "comment": "So.", "author": "Bob" }] } },
                "D3": { "value": "go", "link": "#May!A1" } },
              "charts": [{ "type": "column", "at": "F2", "series": [{ "values": "Sales[Amount]", "categories": "Sales[Item]" }] }],
              "validations": [{ "range": "A2:A5", "allow": "list", "source": "Lists!A1:A3" }],
              "conditional": [{ "range": "B2:B5", "formula": "=B2>May!$B$6/4", "bold": true }],
              "print": { "area": "A1:D6" } },
            { "name": "Lists", "rows": [["Desk"], ["Chair"], ["Lamp"]] },
            { "name": "It's all", "rows": [
                ["Sum", { "formula": "=May!B6+Total" }], ["Count", { "formula": "=SHEETS()" }],
                ["Max", { "formula": "=MAX(May:Lists!B2)" }], ["Text", { "formula": "=\"May!B6\"" }]] },
            { "name": "Pivot", "pivots": [{ "at": "A3", "source": "Sales", "rows": ["Item"], "values": ["Amount"] }] }
        ] }))
}

#[test]
fn sheets_get_new_names_and_places() {
    let file = book();
    let out = done(
        &file,
        &json!({ "heseb": 1, "sheets": [
            { "rename": "May", "as": "May '26" }, { "rename": "it's ALL", "as": "All" },
            { "move": "Pivot", "before": "Lists" }, { "hide": "Lists" }, { "add": "New", "after": "May '26" }
        ], "cells": { "New": { "A1": { "formula": "='May ''26'!B2" } } } }),
    );
    let s = read(&out.xlsx);
    assert_eq!(
        names(&out.xlsx),
        ["May '26", "New", "Pivot", "Lists", "All"]
    );
    assert_eq!(s[0].1["C6"], "='May ''26'!B6*2 -> 1200");
    assert_eq!(s[1].1["A1"], "='May ''26'!B2 -> 320");
    assert_eq!(s[4].1["B1"], "='May ''26'!B6+Total -> 1200");
    assert_eq!(s[4].1["B2"], "=_xlfn.SHEETS() -> 5");
    assert_eq!(s[4].1["B3"], "=MAX('May ''26:Lists'!B2) -> 320");
    let p = parts(&out.xlsx);
    let wb = &p["xl/workbook.xml"];
    assert!(wb.contains(">'May ''26'!$B$6</definedName>"), "{wb}");
    assert!(wb.contains("name=\"Lists\" state=\"hidden\""), "{wb}");
    assert!(p["xl/charts/chart1.xml"].contains("<c:f>'May ''26'!$B$2:$B$5</c:f>"));
    assert!(p["xl/pivotCache/pivotCacheDefinition1.xml"].contains("sheet=\"May '26\""));
    let sheet = &p["xl/worksheets/sheet1.xml"];
    assert!(sheet.contains("B2&gt;'May ''26'!$B$6/4"), "{sheet}");
    assert!(sheet.contains("location=\"'May ''26'!A1\""), "{sheet}");
    assert!(
        out.warnings.iter().any(|w| w.message.contains("in a text")),
        "{:?}",
        out.warnings
    );
}

#[test]
fn a_copy_is_a_sheet_of_its_own() {
    let file = book();
    let out = done(
        &file,
        &json!({ "heseb": 1, "sheets": [
            { "copy": "May", "as": "June" }, { "copy": "June", "as": "July", "after": "Pivot" }, { "copy": "Pivot", "as": "P2" }
        ], "cells": { "June": { "B2": 500 } }, "tables": { "Sales3": { "add": [["Sofa", 1000]] } } }),
    );
    let s = read(&out.xlsx);
    assert_eq!(
        names(&out.xlsx),
        ["May", "June", "Lists", "It's all", "Pivot", "P2", "July"]
    );
    assert_eq!(s[0].1["B6"], "=SUM(Sales[Amount]) -> 600");
    assert_eq!(s[1].1["B6"], "=SUM(Sales2[Amount]) -> 780");
    assert_eq!(s[1].1["C6"], "=June!B6*2 -> 1560");
    assert!(s[1].1["C2"].starts_with("=Sales2[[#This Row],[Amount]]*(1+Rate) -> 595"));
    // A copy of a copy: a row was added to its table, and what stands below
    // moved down.
    assert_eq!(s[6].1["C7"], "=July!B7*2 -> 3200");
    let p = parts(&out.xlsx);
    let wb = &p["xl/workbook.xml"];
    for want in [
        "name=\"Total\" localSheetId=\"1\">June!$B$6<",
        "name=\"_xlnm.Print_Area\" localSheetId=\"1\">June!$A$1:$D$6<",
        ">May!$B$6<",
    ] {
        assert!(wb.contains(want), "{want}: {wb}");
    }
    let charts: Vec<&String> = p
        .iter()
        .filter(|(n, _)| n.starts_with("xl/charts/chart"))
        .map(|(_, t)| t)
        .collect();
    assert_eq!(charts.len(), 3);
    assert!(charts.iter().any(|c| c.contains("June!$B$2:$B$5")));
    // Each comment has a mark of its own, and the people are the same.
    let marks = |t: &str, key: &str| -> Vec<String> {
        t.split(key)
            .skip(1)
            .map(|r| r.split('"').next().unwrap_or_default().to_owned())
            .collect()
    };
    let (a, b) = (
        &p["xl/threadedComments/threadedComment1.xml"],
        &p["xl/threadedComments/threadedComment2.xml"],
    );
    assert_eq!(marks(a, "personId=\""), marks(b, "personId=\""));
    let (ia, ib) = (marks(a, " id=\""), marks(b, " id=\""));
    assert!(
        ia.len() == 2 && ia.iter().all(|m| !ib.contains(m)),
        "{ia:?} {ib:?}"
    );
    assert!(p["xl/comments2.xml"].contains(&ib[0]), "{ib:?}");
    for (n, t) in &p {
        if n.starts_with("xl/worksheets/sheet") {
            assert!(t.matches("tabSelected").count() == usize::from(n.ends_with("sheet1.xml")));
        }
    }
    heseb::edit::inspect(&out.xlsx, &Limits::default()).expect("a sound file");
    // The same changes give the same bytes.
    let change = json!({ "heseb": 1, "sheets": [{ "copy": "May", "as": "June" }] });
    assert!(done(&file, &change).xlsx == done(&file, &change).xlsx);
}

#[test]
fn a_sheet_goes_with_all_it_has() {
    let file = book();
    // What the pivot table and the formulas read cannot go.
    let p = refused(
        &file,
        &json!({ "heseb": 1, "sheets": [{ "remove": "May" }] }),
    );
    assert!(p[0].message.contains("a pivot table"), "{p:?}");
    let p = refused(
        &file,
        &json!({ "heseb": 1, "sheets": [{ "remove": "Pivot" }, { "remove": "May" }] }),
    );
    assert!(p[0].message.contains("'It''s all'!B1"), "{p:?}");
    let p = refused(
        &file,
        &json!({ "heseb": 1, "sheets": [{ "remove": "Lists" }] }),
    );
    assert!(
        p[0].message.contains("a rule of the sheet \"May\""),
        "{p:?}"
    );
    let out = done(
        &file,
        &json!({ "heseb": 1, "sheets": [{ "copy": "May", "as": "June" }, { "remove": "May" }, { "remove": "Pivot" }],
            "cells": { "It's all": { "B1": { "formula": "=June!B6" } } } }),
    );
    let s = read(&out.xlsx);
    assert_eq!(names(&out.xlsx), ["June", "Lists", "It's all"]);
    assert_eq!(s[2].1["B1"], "=June!B6 -> 600");
    assert_eq!(s[2].1["B2"], "=_xlfn.SHEETS() -> 3");
    // Of several sheets those that are left are read.
    assert_eq!(s[2].1["B3"], "=MAX(Lists!B2) -> 0");
    let p = parts(&out.xlsx);
    let left: Vec<&String> = p
        .keys()
        .filter(|n| n.contains("ivot") || n.ends_with("sheet1.xml") || n.ends_with("table1.xml"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
    let types = &p["[Content_Types].xml"];
    assert!(
        !types.contains("ivot") && !types.contains("/sheet1.xml"),
        "{types}"
    );
    let wb = &p["xl/workbook.xml"];
    assert!(!wb.contains("pivotCache") && !wb.contains("May!"), "{wb}");
    assert!(wb.contains("name=\"Rate\""), "{wb}");
}

#[test]
fn slicers_stay_with_their_sheet() {
    let file = render(&json!({ "heseb": 1, "sheets": [
        { "name": "Data", "tables": [{ "at": "A1", "name": "Orders", "columns": ["Item", "Amount"], "rows": [["Desk", 1], ["Chair", 2]] }],
          "slicers": [{ "table": "Orders", "column": "Item", "at": "E2" }] },
        { "name": "P", "pivots": [{ "at": "A3", "name": "Piv", "source": "Orders", "rows": ["Item"], "values": ["Amount"] }],
          "slicers": [{ "pivot": "Piv", "column": "Item", "at": "E2" }] },
        { "name": "Other", "rows": [[1]] }
    ] }));
    let count = |x: &[u8], what: &str| parts(x).keys().filter(|n| n.contains(what)).count();
    assert_eq!(count(&file, "slicerCaches/"), 2);
    let out = done(&file, &json!({ "heseb": 1, "sheets": [{ "remove": "P" }] }));
    assert_eq!(count(&out.xlsx, "slicerCaches/"), 1);
    let out = done(
        &file,
        &json!({ "heseb": 1, "sheets": [{ "remove": "P" }, { "remove": "Data" }] }),
    );
    let p = parts(&out.xlsx);
    assert!(
        !p["xl/workbook.xml"].contains("licer"),
        "{}",
        p["xl/workbook.xml"]
    );
    assert_eq!(count(&out.xlsx, "licer"), 0);
    let out = done(
        &file,
        &json!({ "heseb": 1, "sheets": [{ "copy": "Data", "as": "D2" }] }),
    );
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    assert_eq!(count(&out.xlsx, "slicerCaches/"), 3);
    let p = parts(&out.xlsx);
    let caches: String = (p.iter().filter(|(n, _)| n.contains("slicerCaches/")))
        .map(|(_, t)| t.as_str())
        .collect();
    // Each filters the table of its sheet.
    for id in 1..=2 {
        let says = format!("tableId=\"{id}\" column=\"1\"");
        assert_eq!(caches.matches(&says).count(), 1, "{caches}");
    }
    // The one of a pivot table on the copied sheet, and on another.
    let out = done(
        &file,
        &json!({ "heseb": 1, "sheets": [{ "copy": "P", "as": "It's" }] }),
    );
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    assert_eq!(count(&out.xlsx, "slicerCaches/"), 3);
    let more = json!({ "heseb": 1, "add": { "Other": { "slicers": [{ "pivot": "'It''s'!Piv", "column": "Amount", "at": "B2" }] } } });
    let again = done(&out.xlsx, &more);
    assert_eq!(count(&again.xlsx, "slicerCaches/"), 4);
    // None is wanted on the copy.
    let out = done(
        &file,
        &json!({ "heseb": 1, "sheets": [{ "copy": "P", "as": "P2" }], "remove": { "P2": { "slicers": true } } }),
    );
    assert_eq!(count(&out.xlsx, "slicerCaches/"), 2);
}

#[test]
fn steps_that_cannot_be_done_are_named() {
    let file = book();
    for (steps, want) in [
        (json!([{ "remove": "Mai" }]), "there is no sheet \"Mai\""),
        (json!([{ "rename": "May", "as": "lists" }]), "already"),
        (
            json!([{ "rename": "May" }]),
            "the new name of the sheet is missing",
        ),
        (json!([{ "rename": "May", "as": "a/b" }]), "cannot hold"),
        (
            json!([{ "copy": "May", "rename": "May", "as": "x" }]),
            "says one thing",
        ),
        (json!([{ "move": "May" }]), "the new place"),
        (json!([{ "hide": "May", "before": "Lists" }]), "belongs to"),
        (
            json!([{ "add": "A" }, { "copy": "A", "as": "B" }]),
            "new itself",
        ),
        (
            json!([{ "hide": "May" }, { "hide": "Lists" }, { "hide": "It's all" }, { "hide": "Pivot" }]),
            "can be seen",
        ),
        (json!([{ "ad": "x" }]), "unknown property"),
    ] {
        let p = refused(&file, &json!({ "heseb": 1, "sheets": steps }));
        assert!(p.iter().any(|p| p.message.contains(want)), "{want}: {p:?}");
    }
    let many: Vec<Value> = (0..1001)
        .map(|i| json!({ "copy": "Lists", "as": format!("L{i}") }))
        .collect();
    let start = std::time::Instant::now();
    let p = refused(&file, &json!({ "heseb": 1, "sheets": many }));
    assert!(p[0].message.contains("more than"), "{p:?}");
    let many: Vec<Value> = (0..5000).map(|_| json!({ "hide": "Lists" })).collect();
    done(&file, &json!({ "heseb": 1, "sheets": many }));
    assert!(start.elapsed().as_secs() < 30);
}

#[test]
fn the_names_of_sheets_are_filled() {
    let file = render(&json!({ "heseb": 1, "sheets": [
        { "name": "{{month}}", "rows": [[1, { "formula": "='{{month}}'!A1+1" }]] }, { "name": "B", "rows": [[{ "formula": "='{{month}}'!A1" }]] }
    ] }));
    let fill = |m: &str| json!({ "heseb": 1, "fill": true, "data": { "month": m }, "cells": { m: { "A1": 5 } } });
    let out = done(&file, &fill("May 26"));
    let s = read(&out.xlsx);
    assert_eq!(s[0].0, "May 26");
    assert_eq!(s[0].1["B1"], "='May 26'!A1+1 -> 6");
    assert_eq!(s[1].1["A1"], "='May 26'!A1 -> 5");
    for bad in ["b", "a/b", ""] {
        let p = refused(&file, &fill(bad));
        assert_eq!(p[0].path, "/fill/sheets", "{p:?}");
    }
}

#[test]
fn a_copy_asks_outside_once_more() {
    let file = render(&json!({ "heseb": 1, "sheets": [
        { "name": "A", "rows": [[{ "formula": "=WEBSERVICE(\"https://example.org\")" }]] }, { "name": "B", "rows": [[1]] }] }));
    let change = json!({ "heseb": 1, "sheets": [{ "copy": "A", "as": "C" }] }).to_string();
    let closed = Limits {
        closed: true,
        ..Limits::default()
    };
    match edit(&file, &change, &closed) {
        Err(Error::Invalid(p)) => assert!(p[0].message.contains("copied sheet"), "{p:?}"),
        other => panic!("{other:?}"),
    }
    // What was there already is refused too, unless the change takes it out.
    let change = json!({ "heseb": 1, "sheets": [{ "copy": "B", "as": "C" }] });
    match edit(&file, &change.to_string(), &closed) {
        Err(Error::Invalid(p)) => assert!(
            p[0].message.contains("WEBSERVICE in 'A'!A1")
                || p[0].message.contains("WEBSERVICE in A!A1"),
            "{p:?}"
        ),
        other => panic!("{other:?}"),
    }
    let mut change = change;
    change["cells"] = json!({ "A": { "A1": null } });
    edit(&file, &change.to_string(), &closed).expect("nothing asks outside");
}
