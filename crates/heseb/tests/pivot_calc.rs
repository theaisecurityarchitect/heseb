//! Calculated fields of pivot tables: a formula over other fields, which
//! Excel works out from the sums of those fields. The numbers are those
//! Excel shows once it has filled the tables again.

use std::collections::BTreeMap;

use heseb::{Error, Limits};
use serde_json::{Value, json};

mod fixture;

/// Amounts and prices; North sold nothing.
fn data() -> Value {
    json!({ "name": "Data", "rows": [
        ["Region", "Qty", "Price", "Cost", "My Col"],
        ["East", 2, 10, 5, 1],
        ["West", 3, 20, 30, 2],
        ["East", 5, 4, 1, 3],
        ["North", 0, 7, 0, 4],
        ["South", 4, 2.5, 1.5, 0]
    ] })
}

fn calculated() -> Value {
    json!({
        "Revenue": "=Qty*Price",
        "Margin": "=(Qty*Price-Cost)/Qty",
        "Big": "=IF(Qty>2,Price,0)+Cost*2",
        "Bool": "=Qty>2",
        "Sp": "='My Col'*2+Qty",
        "Per": "=IFERROR(Revenue/Qty,0)"
    })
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

fn refused(pivot: Value) -> String {
    match heseb::render(&book(json!([pivot])).to_string(), &Limits::default()) {
        Err(Error::Invalid(p)) => p
            .iter()
            .map(|p| format!("{}: {}", p.path, p.message))
            .collect(),
        Err(e) => panic!("{e}"),
        Ok(_) => panic!("it was done"),
    }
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
fn sums_first_then_the_formula() {
    let parts = made(&book(json!([
        { "source": "Data!A1:E6", "at": "A3", "rows": ["Region"],
          "values": ["Revenue", "Margin", "Big", "Bool", "Sp"], "calculated": calculated() }
    ])));
    let cells = shown(&parts, 2);
    // East: 7 times 14 is 98, not 2*10 + 5*4. North sold nothing and
    // divides by 0.
    assert_eq!(
        lines(&cells, "ABCDEF", 5),
        [
            "East 98 13.142857142857142 26 1 15",
            "North 0 #DIV/0! 0 0 8",
            "South 10 2.125 5.5 1 4",
            "West 60 10 80 1 7",
            "Gesamtergebnis 609 40.82142857142857 118.5 1 34"
        ]
    );
    let cache = fixture::text(&parts, "xl/pivotCache/pivotCacheDefinition1.xml");
    assert!(cache.contains("<cacheFields count=\"11\">"), "{cache}");
    // In the order of the names, after the columns.
    assert!(
        cache.contains("<cacheField name=\"Big\" numFmtId=\"0\" formula=\"IF(Qty&gt;2,Price,0)+Cost*2\" databaseField=\"0\"/><cacheField name=\"Bool\""),
        "{cache}"
    );
    assert!(cache.contains("formula=\"'My Col'*2+Qty\""), "{cache}");
    let table = fixture::text(&parts, "xl/pivotTables/pivotTable1.xml");
    assert!(table.contains("<pivotField dataField=\"1\" dragToRow=\"0\" dragToCol=\"0\" dragToPage=\"0\" showAll=\"0\" defaultSubtotal=\"0\"/>"), "{table}");
    assert!(
        table.contains("<dataField name=\"Summe von Revenue\" fld=\"9\""),
        "{table}"
    );
    assert!(
        table.contains("<dataField name=\"Summe von Big\" fld=\"5\""),
        "{table}"
    );
}

#[test]
fn one_reads_another_and_formulas_ask_for_them() {
    let mut b = book(json!([
        { "source": "Data!A1:E6", "at": "A3", "rows": ["Region"],
          "values": ["Per", { "field": "Revenue", "show_as": "percent-of-total", "name": "Part" }],
          "calculated": calculated(), "layout": "tabular" }
    ]));
    b["sheets"][1]["cells"] = json!({
        "H1": { "formula": "=GETPIVOTDATA(\"Summe von Per\",A3,\"Region\",\"West\")" },
        "H2": { "formula": "=GETPIVOTDATA(\"Summe von Per\",A3)" },
        "H3": { "formula": "=GETPIVOTDATA(\"Per\",A3,\"Region\",\"East\")" }
    });
    let cells = shown(&made(&b), 2);
    assert_eq!(
        lines(&cells, "ABC", 5),
        [
            "East 14 0.16091954022988506",
            "North 0 0",
            "South 2.5 0.016420361247947456",
            "West 20 0.09852216748768473",
            "Gesamtergebnis 43.5 1"
        ]
    );
    assert_eq!(cells["A4"], "Region");
    assert_eq!(cells["H1"], "20");
    assert_eq!(cells["H2"], "43.5");
    assert_eq!(cells["H3"], "14");
}

#[test]
fn filters_and_slicers_go_by_them() {
    let mut b = book(json!([
        { "name": "T", "source": "Data!A1:E6", "at": "A3", "rows": ["Region"], "values": ["Revenue"],
          "calculated": calculated(),
          "filter": { "Region": { "when": "top", "value": 2, "by": "Summe von Revenue" } } }
    ]));
    b["sheets"][1]["slicers"] = json!([{ "pivot": "T", "column": "Region", "at": "H3" }]);
    let cells = shown(&made(&b), 2);
    assert_eq!(
        lines(&cells, "AB", 4),
        ["East 98", "West 60", "Gesamtergebnis 340"]
    );
}

#[test]
fn what_cannot_be_calculated_is_told() {
    let one = |values: Value, calculated: Value| {
        refused(
            json!({ "source": "Data!A1:E6", "at": "A3", "rows": ["Region"],
            "values": values, "calculated": calculated }),
        )
    };
    let p = one(json!(["A"]), json!({ "A": "=Qty*Amount" }));
    assert!(p.contains("the source has no column \"Amount\""), "{p}");
    let p = one(json!(["A"]), json!({ "A": "=B+1", "B": "=A*2" }));
    assert!(p.contains("reads itself through"), "{p}");
    let p = one(json!(["A"]), json!({ "A": "=Qty*B2" }));
    assert!(p.contains("reads fields, not cells"), "{p}");
    let p = one(json!(["A"]), json!({ "Qty": "=Price*2" }));
    assert!(p.contains("already the name of a field"), "{p}");
    let p = one(
        json!([{ "field": "A", "function": "average" }]),
        json!({ "A": "=Qty" }),
    );
    assert!(p.contains("/values/0"), "{p}");
    let p = refused(json!({ "source": "Data!A1:E6", "at": "A3", "rows": ["A"],
        "values": ["Qty"], "calculated": { "A": "=Qty" } }));
    assert!(p.contains("only summed up"), "{p}");
    let p = one(json!(["A"]), json!({ "A": "=NOSUCH(Qty)" }));
    assert!(p.contains("/calculated/A"), "{p}");
    // What reads the pivot table, cells or ranges only.
    for f in [
        "=Qty*GETPIVOTDATA(\"A\",INDIRECT(\"P!A3\"))",
        "=SUMIF(Qty,\">1\")",
        "=ROW()",
        "=RAND()*Qty",
    ] {
        let p = one(json!(["A"]), json!({ "A": f }));
        assert!(p.contains("and a calculated field has neither"), "{f}: {p}");
    }
    let p = one(json!(["A"]), json!({ "A": "={1,2}*Qty" }));
    assert!(p.contains("holds no list"), "{p}");
    // A group is no column of the source.
    let p = refused(json!({ "source": "Data!A1:E6", "at": "A3",
        "rows": [{ "field": "Qty", "by": 2 }], "values": ["A"],
        "calculated": { "A": "='Qty (Qty)'*2+Price" } }));
    assert!(p.contains("no column"), "{p}");
}

#[test]
fn names_that_look_like_others_are_read_right() {
    // A column named like the stand-in for names in quotes, and a list of
    // one value.
    let b = json!({ "heseb": 1, "lang": "de", "sheets": [
        { "name": "Data", "rows": [["R", "_hf0", "Unit cost"], ["a", 2, 3], ["a", 5, 1], ["b", 1, 1]] },
        { "name": "P", "pivots": [{ "source": "Data!A1:C4", "at": "A3", "rows": ["R"],
            "values": ["X", "Y"],
            "calculated": { "X": "='Unit cost'*_hf0", "Y": "=SEQUENCE(1)*_hf0" } }] }
    ] });
    let cells = shown(&made(&b), 2);
    assert_eq!(
        lines(&cells, "ABC", 5),
        ["a 28 7", "b 1 1", "Gesamtergebnis 40 8"]
    );
}

#[test]
fn they_join_an_existing_workbook() {
    let host = heseb::render(
        &json!({ "heseb": 1, "sheets": [data(), { "name": "Empty", "rows": [["x"]] }] })
            .to_string(),
        &Limits::default(),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let change = json!({ "heseb": 1, "add": { "Empty": {
        "pivots": [{ "name": "C", "source": "Data!A1:E6", "at": "A3",
            "rows": ["Region"], "values": ["Revenue"], "calculated": { "Revenue": "=Qty*Price" } }] } } });
    let done = heseb::edit::edit(&host.xlsx, &change.to_string(), &Limits::default())
        .unwrap_or_else(|e| panic!("{e}"));
    let parts = fixture::unzip(&done.xlsx);
    let cells = shown(&parts, 2);
    assert_eq!(
        lines(&cells, "AB", 4),
        [
            "East 98",
            "North 0",
            "South 10",
            "West 60",
            "Grand Total 609"
        ]
    );
    let cache = fixture::text(&parts, "xl/pivotCache/pivotCacheDefinition1.xml");
    assert!(cache.contains("formula=\"Qty*Price\""), "{cache}");
}
