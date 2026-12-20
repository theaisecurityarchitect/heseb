//! Columns of tables that get other names in existing workbooks.

use std::collections::BTreeMap;
use std::io::Read;

use heseb::edit::Edited;
use heseb::{Error, Limits};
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

fn host(more: &Value) -> Vec<u8> {
    let mut book = json!({ "heseb": 1,
        "names": { "AllSums": { "refers": "=SUM(Sales[Amount])" } },
        "sheets": [
            { "name": "Data",
              "tables": [{ "name": "Sales", "at": "A3",
                "columns": ["Region", "Item", "Amount",
                    { "name": "Twice", "formula": "=[@Amount]*2", "total": "sum" }, "Y1", "Y2"],
                "rows": [["North", "Desk", 10, null, 1, 2], ["South", "Chair", 20, null, 3, 4]] }],
              "slicers": [{ "table": "Sales", "column": "Region", "at": "J2" }],
              "cells": {
                "A1": { "formula": "=SUM(Sales[[Amount]:[Twice]])+AllSums" },
                "B1": { "formula": "=Sales[[#Headers],[Amount]]&\"!\"" } } },
            { "name": "P",
              "pivots": [{ "name": "First", "source": "Sales", "at": "A3", "rows": ["Region"],
                           "values": [{ "field": "Amount", "function": "sum" }] }],
              "slicers": [{ "pivot": "First", "column": "Region", "at": "H3" }] }
        ] });
    if let Some(cells) = more.as_object() {
        for (k, v) in cells {
            book["sheets"][0]["cells"][k] = v.clone();
        }
    }
    let made = heseb::render(&book.to_string(), &Limits::default());
    made.unwrap_or_else(|e| panic!("{e}")).xlsx
}

fn tried(xlsx: &[u8], change: &Value) -> Result<Edited, Error> {
    heseb::edit::edit(xlsx, &change.to_string(), &Limits::default())
}

fn changed(xlsx: &[u8], change: &Value) -> Edited {
    tried(xlsx, change).unwrap_or_else(|e| panic!("{e}"))
}

fn refused(xlsx: &[u8], change: &Value) -> String {
    match tried(xlsx, change) {
        Err(Error::Invalid(p)) => format!("{p:?}"),
        Err(e) => panic!("{e}"),
        Ok(_) => panic!("{change} was done"),
    }
}

#[test]
fn what_names_a_column_follows() {
    let change = json!({ "heseb": 1,
        "cells": { "Data": { "A3": "Area", "C3": "Net [€]", "E3": "Y2", "F3": "Y1" } },
        "tables": { "Sales": { "add": [{ "Region": "East", "Item": "Desk", "Amount": 5, "Y1": 7 }] } } });
    let done = changed(&host(&Value::Null), &change);
    let all = parts(&done.xlsx);
    let table = &all["xl/tables/table1.xml"];
    for name in ["Area", "Net [€]", "Y2", "Y1", "Twice"] {
        assert!(table.contains(&format!("name=\"{name}\"")), "{table}");
    }
    assert!(table.find("\"Y2\"") < table.find("\"Y1\""), "{table}");
    assert!(
        table.contains("Sales[[#This Row],[Net '[€']]]*2"),
        "{table}"
    );
    let sheet = &all["xl/worksheets/sheet1.xml"];
    assert!(sheet.contains("SUM(Sales[[Net '[€']]:[Twice]])"), "{sheet}");
    // 35 and twice that, and 35 again.
    assert!(sheet.contains("<v>140</v>"), "{sheet}");
    assert!(sheet.contains("<v>Net [€]!</v>"), "{sheet}");
    assert!(all["xl/workbook.xml"].contains("SUM(Sales[Net '[€']])"));
    let cache = &all["xl/pivotCache/pivotCacheDefinition1.xml"];
    assert!(cache.contains("name=\"Area\"") && cache.contains("name=\"Net [€]\""));
    for (name, text) in &all {
        if name.contains("slicerCaches/") {
            assert!(text.contains("sourceName=\"Area\""), "{text}");
        }
    }
    // And again, from what came out.
    let again = json!({ "heseb": 1, "cells": { "Data": { "A3": 2026 } } });
    let done = changed(&done.xlsx, &again);
    assert!(parts(&done.xlsx)["xl/tables/table1.xml"].contains("name=\"2026\""));
}

#[test]
fn placeholders_name_columns() {
    let book = json!({ "heseb": 1, "sheets": [{ "name": "Data",
        "tables": [{ "name": "T", "at": "A1", "columns": ["Item", "Costs {{y}}"],
                     "rows": [["Desk", 4], ["Lamp", 5]] }],
        "cells": { "D1": { "formula": "=SUM(T[Costs {{y}}])" } } }] });
    let made = heseb::render(&book.to_string(), &Limits::default());
    let made = made.unwrap_or_else(|e| panic!("{e}")).xlsx;
    let change = json!({ "heseb": 1, "fill": true, "data": { "y": 2026 },
        "sheets": [{ "copy": "Data", "as": "Again" }] });
    let all = parts(&changed(&made, &change).xlsx);
    for n in 1..=2 {
        assert!(all[&format!("xl/tables/table{n}.xml")].contains("\"Costs 2026\""));
        let sheet = &all[&format!("xl/worksheets/sheet{n}.xml")];
        assert!(sheet.contains("[Costs 2026])</f><v>9</v>"), "{sheet}");
    }
}

#[test]
fn names_a_column_cannot_have() {
    let file = host(&Value::Null);
    let cell = |v: Value| json!({ "heseb": 1, "cells": { "Data": { "C3": v } } });
    for (v, why) in [
        (json!("region"), "two columns"),
        (json!(" "), "empty"),
        (json!({ "formula": "=1" }), "formula"),
        (json!(true), "has to be a text"),
        (json!("x".repeat(256)), "255"),
    ] {
        let got = refused(&file, &cell(v));
        assert!(got.contains(why) && got.contains("/cells/Data/C3"), "{got}");
    }
}

#[test]
fn texts_that_name_a_column_are_told() {
    let file = host(&json!({
        "C1": { "formula": "=SUM(INDIRECT(\"Sales[Amount]\"))" },
        "D1": { "formula": "=GETPIVOTDATA(\"Amount\",P!A3,\"Region\",\"North\")" } }));
    let change = json!({ "heseb": 1, "cells": { "Data": { "C3": "Net" } } });
    let done = changed(&file, &change);
    let said = format!("{:?}", done.warnings);
    assert!(
        said.contains("INDIRECT(") && said.contains("GETPIVOTDATA"),
        "{said}"
    );
}
