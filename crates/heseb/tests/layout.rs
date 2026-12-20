//! How sheets of existing workbooks are laid out.

use std::collections::BTreeMap;
use std::io::{Read, Write};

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

fn host() -> Vec<u8> {
    let book = json!({ "heseb": 1, "sheets": [
        { "name": "S, it's", "rows": [["Title"], [], ["Region", "Sum"], ["East", 1], ["West", 2]],
          "merge": ["D1:E1", "D3:E4"], "freeze": "A4", "tab_color": "#ff0000", "protect": true,
          "print": { "margins": { "left": 2 }, "paper": "a5", "scale": 80, "repeat_rows": "3:3",
                     "area": "A1:B5", "header": { "left": "old" } } },
        { "name": "T", "rows": [["a", "b"], [1, 2], [3, 4]], "filter": "A1:B3" }
    ] });
    heseb::render(&book.to_string(), &Limits::default())
        .unwrap_or_else(|e| panic!("{e}"))
        .xlsx
}

fn try_layout(xlsx: &[u8], sheet: &str, layout: Value) -> Result<Vec<u8>, Error> {
    let change = json!({ "heseb": 1, "layout": { sheet: layout } });
    heseb::edit::edit(xlsx, &change.to_string(), &Limits::default()).map(|e| e.xlsx)
}

fn laid_out(sheet: &str, layout: Value) -> BTreeMap<String, String> {
    parts(&try_layout(&host(), sheet, layout).unwrap_or_else(|e| panic!("{e}")))
}

fn refused(sheet: &str, layout: Value) -> Vec<Problem> {
    match try_layout(&host(), sheet, layout).expect_err("a problem") {
        Error::Invalid(p) => p,
        e => panic!("{e}"),
    }
}

const ONE: &str = "xl/worksheets/sheet1.xml";
const TWO: &str = "xl/worksheets/sheet2.xml";
const S: &str = "S, it's";

/// The start tag of an element, without declarations.
fn tag(xml: &str, name: &str) -> String {
    let at = xml
        .find(&format!("<{name}"))
        .unwrap_or_else(|| panic!("{name} in {xml}"));
    let end = at + xml[at..].find('>').expect("an end");
    let said = xml[at..end].split(' ').filter(|w| !w.starts_with("xmlns"));
    said.collect::<Vec<_>>().join(" ")
}

#[test]
fn what_is_not_named_stays() {
    let old = parts(&host());
    let all = laid_out(
        S,
        json!({ "print": { "margins": { "top": 1 }, "orientation": "landscape" } }),
    );
    let xml = &all[ONE];
    let margins = tag(xml, "pageMargins");
    assert!(margins.contains("left=\"0.7874\"") && margins.contains("top=\"0.3937\""));
    let page = tag(xml, "pageSetup");
    assert!(
        page.contains("paperSize=\"11\"") && page.contains("scale=\"80\""),
        "{page}"
    );
    assert!(page.contains("landscape"));
    assert!(
        xml.contains("&amp;Lold") && xml.contains("<sheetProtection") && xml.contains("frozen")
    );
    assert_eq!(
        all["xl/workbook.xml"].contains("$A$1:$B$5"),
        old["xl/workbook.xml"].contains("$A$1:$B$5")
    );
    assert_eq!(all[TWO], old[TWO]);
}

#[test]
fn print_is_set_and_taken_away() {
    let all = laid_out(
        S,
        json!({ "print": { "fit": { "width": 2 }, "repeat_columns": "A:A", "area": "A1:B4",
        "header": false, "footer": { "right": "{page}" }, "gridlines": true, "breaks_after_rows": [2] } }),
    );
    let xml = &all[ONE];
    let page = tag(xml, "pageSetup");
    assert!(
        page.contains("fitToWidth=\"2\"") && !page.contains("scale"),
        "{page}"
    );
    assert!(tag(xml, "pageSetUpPr").contains("fitToPage=\"1\""));
    assert!(!xml.contains("oddHeader") && xml.contains("&amp;R&amp;P"));
    assert!(tag(xml, "printOptions").contains("gridLines=\"1\""));
    assert!(xml.contains("<brk id=\"2\""));
    let names = &all["xl/workbook.xml"];
    assert!(
        names.contains("'S, it''s'!$A:$A,'S, it''s'!$3:$3<"),
        "{names}"
    );
    assert!(names.contains("'S, it''s'!$A$1:$B$4<") && !names.contains("$B$5"));
    let all = laid_out(
        S,
        json!({ "print": { "area": false, "repeat_rows": false, "scale": false } }),
    );
    assert!(!all["xl/workbook.xml"].contains("Print_"));
    assert!(!tag(&all[ONE], "pageSetup").contains("scale"));
}

#[test]
fn the_view_is_set() {
    let xml = laid_out(
        S,
        json!({ "freeze": "C2", "zoom": 70, "gridlines": false, "right_to_left": true,
        "tab_color": "accent1", "protect": false }),
    )[ONE]
        .clone();
    let view = tag(&xml, "sheetView ");
    assert!(
        view.contains("showGridLines=\"0\"") && view.contains("zoomScale=\"70\""),
        "{view}"
    );
    assert_eq!(xml.matches("<pane").count(), 1);
    assert!(tag(&xml, "pane").contains("xSplit=\"2\" ySplit=\"1\" topLeftCell=\"C2\""));
    assert!(tag(&xml, "tabColor").contains("theme=\"4\"") && !xml.contains("FF0000"));
    assert!(!xml.contains("sheetProtection"));
    let xml = laid_out(S, json!({ "freeze": false, "tab_color": false }))[ONE].clone();
    assert!(!xml.contains("<pane") && !xml.contains("tabColor"));
}

#[test]
fn cells_are_merged_and_taken_apart() {
    let xml = laid_out(
        S,
        json!({ "merge": ["A1:B1", "A7:B7"], "unmerge": "E2:E3" }),
    )[ONE]
        .clone();
    assert!(xml.contains("\"D1:E1\"") && !xml.contains("\"D3:E4\""));
    assert!(
        xml.contains("\"A1:B1\"") && xml.contains("<mergeCells count=\"3\""),
        "{xml}"
    );
    let xml = laid_out(S, json!({ "unmerge": true }))[ONE].clone();
    assert!(!xml.contains("mergeCell"));
    for (cells, says) in [
        ("A3:B3", "has content"),
        ("E1:F1", "merged already"),
        ("A1", "two cells"),
    ] {
        let p = refused(S, json!({ "merge": [cells] }));
        assert!(p[0].message.contains(says), "{}", p[0].message);
        assert_eq!(p[0].path, "/layout/S, it's/merge/0");
    }
    assert!(!refused(S, json!({ "merge": ["G1:H1", "H1:I1"] })).is_empty());
}

#[test]
fn tables_are_laid_over_cells() {
    let made = try_layout(
        &host(),
        S,
        json!({ "tables": [{ "range": "A3:B5", "name": "Sums", "style": "dark2" }] }),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let all = parts(&made);
    let table = &all["xl/tables/table1.xml"];
    assert!(
        table.contains("name=\"Region\"")
            && table.contains("ref=\"A3:B5\"")
            && table.contains("TableStyleDark2")
    );
    assert!(all["[Content_Types].xml"].contains("/xl/tables/table1.xml"));
    assert!(all["xl/worksheets/_rels/sheet1.xml.rels"].contains("xl/tables/table1.xml"));
    // The next change can use it.
    let next = json!({ "heseb": 1, "cells": { "T": { "D1": { "formula": "=SUM(Sums[Sum])" } } },
        "tables": { "Sums": { "add": [["North", 4]] } } });
    let next = heseb::edit::edit(&made, &next.to_string(), &Limits::default()).expect("changed");
    assert!(parts(&next.xlsx)[TWO].contains("<v>7</v>"));
    // The filter of the sheet goes first.
    let p = refused("T", json!({ "tables": [{ "range": "A1:B3" }] }));
    assert!(p[0].message.contains("filter buttons"), "{}", p[0].message);
    let all = laid_out(
        "T",
        json!({ "filter": false, "tables": [{ "range": "A1:B3" }] }),
    );
    assert!(
        !all[TWO].contains("<autoFilter") && !all["xl/workbook.xml"].contains("_FilterDatabase")
    );
    assert!(all["xl/tables/table1.xml"].contains("displayName=\"Table1\""));
    for (table, says) in [
        (json!({ "range": "A1:B5" }), "is empty"),
        (json!({ "range": "A4:B5" }), "is not a text"),
        (json!({ "range": "D3:E5" }), "merged"),
        (json!({ "range": "A3:B3" }), "a row of data"),
        (
            json!({ "range": "A3:B5", "name": "A1" }),
            "cannot be the name",
        ),
        (json!({ "range": "A3:B5", "style": "loud" }), "not a look"),
    ] {
        let p = refused(S, json!({ "tables": [table] }));
        assert!(p[0].message.contains(says), "{says}: {}", p[0].message);
    }
    let two = json!([{ "range": "A3:B5", "name": "X" }, { "range": "B3:B5", "name": "Y" }]);
    assert!(
        refused(S, json!({ "tables": two }))[0]
            .message
            .contains("belong to the table")
    );
}

#[test]
fn filters_come_and_go() {
    let all = laid_out(S, json!({ "filter": "A3:B5" }));
    assert!(tag(&all[ONE], "autoFilter").contains("ref=\"A3:B5\""));
    let names = &all["xl/workbook.xml"];
    assert!(names.contains("localSheetId=\"0\" hidden=\"1\">'S, it''s'!$A$3:$B$5<"));
    // That of the other sheet stays.
    assert_eq!(names.matches("_FilterDatabase").count(), 2);
}

#[test]
fn inspect_tells_the_layout() {
    let said = heseb::edit::inspect(&host(), &Limits::default()).expect("a workbook");
    let sheet = &said["sheets"][0];
    assert_eq!(sheet["merged"], json!(["D1:E1", "D3:E4"]));
    assert_eq!(sheet["freeze"], "A4");
    assert_eq!(sheet["protected"], true);
}

#[test]
fn layout_is_bounded() {
    let many: Vec<String> = (1..=50_001).map(|r| format!("A{r}:B{r}")).collect();
    let told = refused("T", json!({ "merge": many }));
    assert!(told[0].message.contains("up to 50000 merged ranges"));
    let tables: Vec<Value> = (0..1_001)
        .map(|i| json!({ "range": format!("A{}:A{}", i * 3 + 1, i * 3 + 2), "name": format!("Tab_{i}") }))
        .collect();
    let told = refused("T", json!({ "tables": tables }));
    assert!(told[0].message.contains("up to 1000 tables"));
}

#[test]
fn damaged_hosts_never_crash() {
    let host = host();
    let all = parts(&host);
    let names = [ONE, TWO, "xl/workbook.xml"];
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let mut random = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n.max(1) as u64) as usize
    };
    let change = json!({ "heseb": 1, "layout": {
        S: { "merge": ["A1:B1"], "unmerge": "D3", "tables": [{ "range": "A3:B5" }], "split": "B2", "zoom": 50,
             "tab_color": false, "protect": true, "print": { "area": "A1:B2", "header": { "left": "x" }, "fit": {} } },
        "T": { "filter": "A1:B3", "freeze": false, "unmerge": true } } });
    let rounds = std::env::var("ROUNDS").ok().and_then(|r| r.parse().ok());
    let mut done = 0;
    for _ in 0..rounds.unwrap_or(300) {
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
        let made = heseb::edit::edit(&bad, &change.to_string(), &Limits::default());
        done += usize::from(made.is_ok());
    }
    assert!(done > 20, "only {done} were changed");
}
