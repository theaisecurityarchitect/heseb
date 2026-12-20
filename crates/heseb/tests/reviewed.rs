//! What an independent review found: each case once, so that it stays mended.

use std::io::{Read, Write};
use std::time::Instant;

use heseb::{Limits, Rendered};
use serde_json::{Value, json};

mod fixture;

fn book(sheets: Value) -> Rendered {
    let all = json!({ "heseb": 1, "sheets": sheets });
    heseb::render(&all.to_string(), &Limits::default()).unwrap_or_else(|e| panic!("{e}"))
}

fn edited(xlsx: &[u8], change: Value) -> heseb::edit::Edited {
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

/// A workbook with some parts changed or added.
fn altered(xlsx: &[u8], change: impl Fn(&str, &str) -> String, more: &[(&str, &str)]) -> Vec<u8> {
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let mut put = |name: &str, text: &str| {
        out.start_file(name, zip::write::SimpleFileOptions::default())
            .expect("an entry");
        out.write_all(text.as_bytes()).expect("content");
    };
    for name in names(xlsx) {
        put(&name, &change(&name, &part(xlsx, &name)));
    }
    for (name, text) in more {
        put(name, text);
    }
    out.finish().expect("an archive").into_inner()
}

/// The stored value of a cell.
fn value(xlsx: &[u8], sheet: usize, cell: &str) -> Option<String> {
    let xml = part(xlsx, &format!("xl/worksheets/sheet{sheet}.xml"));
    let (_, c) = xml.split_once(&format!("r=\"{cell}\""))?;
    let c = c.split("</c>").next()?;
    Some(c.split_once("<v>")?.1.split("</v>").next()?.to_owned())
}

/// Formulas of sorted rows follow them, whatever alphabet their sheet's name
/// is written in.
#[test]
fn sorted_rows_on_sheets_with_umlauts() {
    for (sheet, said) in [("Data", "data"), ("Übersicht", "übersicht")] {
        let row =
            |k: i32, v: i32, r: i32| json!([k, v, { "formula": format!("='{said}'!B{r}+1") }]);
        let done = book(
            json!([{ "name": sheet, "tables": [{ "name": "T", "at": "A1",
            "columns": ["K", "V", "C"], "sort": ["K"],
            "rows": [row(3, 30, 2), row(1, 10, 3), row(2, 20, 4)] }] }]),
        );
        let got: Vec<_> = ["C2", "C3", "C4"].map(|c| value(&done.xlsx, 1, c)).into();
        assert_eq!(
            got,
            ["11", "21", "31"].map(|v| Some(v.to_owned())),
            "{sheet}"
        );
    }
}

#[test]
fn names_in_other_alphabets_are_found_in_any_case() {
    let done = book(json!([{ "name": "S", "cells": {
        "A1": { "formula": "=LET(Größe,2,GRÖßE+1)" },
        "A2": { "formula": "=LAMBDA(Ä,ä*2)(4)" }
    } }]));
    assert_eq!(value(&done.xlsx, 1, "A1").as_deref(), Some("3"));
    assert_eq!(value(&done.xlsx, 1, "A2").as_deref(), Some("8"));
}

/// Excel takes "²" for "2" in a pattern too, so it is left to it.
#[test]
fn patterns_with_signs_excel_takes_for_others() {
    let nbsp = "a\u{a0}b*";
    let done = book(json!([{ "name": "S", "cells": {
        "A1": "x25",
        "B1": { "formula": "=SEARCH(\"²?\",A1)" },
        "B2": { "formula": "=ISNUMBER(SEARCH(\"²*\",A1))" },
        "B3": { "formula": format!("=SEARCH(\"{nbsp}\",\"xa b\")") },
        "B4": { "formula": "=TEXTBEFORE(\"aςb\",\"Σ\",1,1)" },
        "C1": { "formula": "=SEARCH(\"2?\",A1)" },
        "C2": { "formula": "=TEXTBEFORE(\"a²b\",\"2\",1,1)" }
    } }]));
    for cell in ["B1", "B2", "B3", "B4"] {
        assert_eq!(value(&done.xlsx, 1, cell), None, "{cell}");
    }
    assert_eq!(value(&done.xlsx, 1, "C1").as_deref(), Some("2"));
    assert_eq!(value(&done.xlsx, 1, "C2").as_deref(), Some("#N/A"));
}

/// Pivot tables that read each other are worked out in rounds, and tables
/// sorted by what is calculated in passes. All of them share one budget.
#[test]
fn rounds_and_passes_share_the_budget() {
    let heavy = "=SUMPRODUCT((ROW($A$1:$A$2000)>ROW(A1))*1)";
    let mut sheets = vec![
        json!({ "name": "W", "cells": { "A1:A50": { "formula": heavy } } }),
        json!({ "name": "D0", "cells": { "A1": "K", "B1": "V", "A2": "a", "B2": 1 } }),
    ];
    let alone = json!({ "heseb": 1, "sheets": sheets }).to_string();
    for i in 0..12 {
        sheets.push(
            json!({ "name": format!("P{i}"), "pivots": [{ "source": format!("D{i}!A1:B2"),
            "at": "A1", "rows": ["K"], "values": [{ "field": "V", "function": "sum" }] }] }),
        );
        let asks = format!("=GETPIVOTDATA(\"V\",P{i}!A1)+0*SUM(W!A1:A50)");
        sheets.push(json!({ "name": format!("D{}", i + 1),
            "cells": { "A1": "K", "B1": "V", "A2": "a", "B2": { "formula": asks } } }));
    }
    sheets.push(json!({ "name": "S", "tables": [{ "name": "S", "at": "A1",
        "columns": ["A", { "name": "B", "formula": "=MOD([@A],3)" }],
        "rows": [[1], [2], [3], [5]], "sort": ["B"] }] }));
    let all = json!({ "heseb": 1, "sheets": sheets }).to_string();
    // Enough for the formulas once, but not for the second pass.
    let mut steps = 1_000;
    let stopped = |text: &str, steps: u64| {
        let limits = Limits {
            calc_steps: steps,
            ..Limits::default()
        };
        match heseb::render(text, &limits) {
            Ok(done) => done.warnings.iter().any(|w| w.message.contains("limit")),
            Err(_) => true,
        }
    };
    while stopped(&alone, steps) {
        steps += steps / 4;
    }
    assert!(stopped(&all, steps + steps / 4));
    assert!(!stopped(&all, steps * 20));
}

/// A chain of names that each read the one before, of which the first is
/// lost with its sheet.
#[test]
fn chains_of_names_that_go_with_a_sheet() {
    let mut all = serde_json::Map::new();
    all.insert("aaa0x".into(), json!("=Old!$A$1"));
    for i in 1..4000 {
        all.insert(format!("aaa{i}x"), json!(format!("=aaa{}x+1", i - 1)));
    }
    all.insert("kept".into(), json!("=S!$A$1"));
    let host = json!({ "heseb": 1, "names": all, "sheets": [
        { "name": "Old", "cells": { "A1": 1 } }, { "name": "S", "cells": { "A1": 1 } }] });
    let host =
        heseb::render(&host.to_string(), &Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    let start = Instant::now();
    let done = edited(
        &host.xlsx,
        json!({ "heseb": 1, "sheets": [{ "remove": "Old" }] }),
    );
    assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
    let text = part(&done.xlsx, "xl/workbook.xml");
    assert_eq!(text.matches("<definedName ").count(), 1, "only one is left");
    assert!(text.contains("name=\"kept\""));
}

/// The numbers of things in a workbook may be as high as they get.
#[test]
fn numbers_at_their_end() {
    let host = book(json!([
        { "name": "Data", "tables": [{ "name": "T", "at": "A1", "columns": ["A", "B"],
            "rows": [[1, 2], [3, 4]] }],
          "conditional": [{ "range": "B2:B3", "when": ">", "value": 2, "bold": true }],
          "rows": [], "cells": { "F1": "H", "F2": 1 },
          "shapes": [{ "at": "J2", "shape": "ellipse" }] },
        { "name": "Other", "cells": { "A1": 1 } }
    ]));
    let host = altered(
        &host.xlsx,
        |name, text| match name {
            "xl/tables/table1.xml" => text.replacen("id=\"1\"", "id=\"4294967295\"", 1),
            "xl/workbook.xml" => text.replace("sheetId=\"2\"", "sheetId=\"4294967295\""),
            "xl/drawings/drawing1.xml" => {
                text.replacen("<xdr:cNvPr id=\"2\"", "<xdr:cNvPr id=\"4294967295\"", 1)
            }
            "xl/worksheets/sheet1.xml" => {
                text.replace("priority=\"1\"", "priority=\"9223372036854775807\"")
            }
            _ => text.to_owned(),
        },
        &[],
    );
    let done = edited(
        &host,
        json!({ "heseb": 1,
        "sheets": [{ "copy": "Data", "as": "Again" }, { "add": "One" }, { "add": "Two" }],
        "add": { "Data": {
            "conditional": [{ "range": "A2:A3", "when": ">", "value": 2, "bold": true }],
            "shapes": [{ "at": "J9", "shape": "ellipse" }, { "at": "J14", "shape": "ellipse" }] } },
        "layout": { "Data": { "tables": [{ "name": "Laid", "range": "F1:F2" }] } } }),
    );
    let all = |start: &str, open: &str| {
        let mut out = Vec::new();
        for name in names(&done.xlsx).iter().filter(|n| n.starts_with(start)) {
            let text = part(&done.xlsx, name);
            for piece in text.split(open).skip(1) {
                out.push(piece.split('"').next().unwrap().to_owned());
            }
        }
        out
    };
    for (found, least) in [
        (all("xl/workbook.xml", "sheetId=\""), 5),
        (all("xl/drawings/drawing1.xml", "<xdr:cNvPr id=\""), 3),
    ] {
        let mut once = found.clone();
        once.sort();
        once.dedup();
        assert!(
            found.len() >= least && once.len() == found.len(),
            "{found:?}"
        );
    }
    let mut tables: Vec<String> = (names(&done.xlsx).iter())
        .filter(|n| n.starts_with("xl/tables/table"))
        .map(|n| {
            let text = part(&done.xlsx, n);
            text.split(" id=\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap()
                .to_owned()
        })
        .collect();
    let count = tables.len();
    tables.sort();
    tables.dedup();
    assert!(count >= 3 && tables.len() == count, "{tables:?}");
}

/// A timeline goes with the only pivot table it filters.
#[test]
fn timelines_go_with_their_pivot_table() {
    const X15: &str =
        "xmlns:x15=\"http://schemas.microsoft.com/office/spreadsheetml/2010/11/main\"";
    const KIND: &str = "http://schemas.microsoft.com/office/2011/relationships";
    let host = book(json!([
        { "name": "Data", "tables": [{ "name": "T", "at": "A1",
            "columns": [{ "name": "Day", "format": "date" }, "B"],
            "rows": [[{ "date": "2026-01-02" }, 2]] }] },
        { "name": "Sum", "pivots": [{ "name": "P1", "source": "T", "at": "A3", "rows": ["Day"],
            "values": [{ "field": "B", "function": "sum" }] }] }
    ]));
    let link = |id: &str, kind: &str, to: &str| {
        format!(
            "<Relationship Id=\"{id}\" Type=\"{KIND}/{kind}\" Target=\"{to}\"/></Relationships>"
        )
    };
    let cache = "<timelineCacheDefinition xmlns=\"http://schemas.microsoft.com/office/spreadsheetml/2010/11/main\" name=\"NativeTimeline_Day\" sourceName=\"Day\"><pivotTables><pivotTable tabId=\"2\" name=\"P1\"/></pivotTables><state minimalRefreshVersion=\"6\" lastRefreshVersion=\"6\" pivotCacheId=\"1\" filterType=\"unknown\"/></timelineCacheDefinition>";
    let shown = "<timelines xmlns=\"http://schemas.microsoft.com/office/spreadsheetml/2010/11/main\"><timeline name=\"Day\" cache=\"NativeTimeline_Day\" caption=\"Day\" level=\"2\" selectionLevel=\"2\"/></timelines>";
    let host = altered(
        &host.xlsx,
        |name, text| {
            match name {
            "xl/workbook.xml" => text.replace("</workbook>", &format!("<extLst><ext uri=\"{{D0CA8CA8-9F24-4464-BF8E-62219DCF47F9}}\" {X15}><x15:timelineCacheRefs><x15:timelineCacheRef r:id=\"rIdT\"/></x15:timelineCacheRefs></ext></extLst></workbook>")),
            "xl/worksheets/sheet2.xml" => text.replace("</worksheet>", &format!("<extLst><ext uri=\"{{7E03D99C-DC04-49d9-9315-930204A7B6E9}}\" {X15}><x15:timelineRefs><x15:timelineRef r:id=\"rIdT\"/></x15:timelineRefs></ext></extLst></worksheet>")),
            "xl/_rels/workbook.xml.rels" => text.replace("</Relationships>", &link("rIdT", "timelineCache", "timelineCaches/timelineCache1.xml")),
            "xl/worksheets/_rels/sheet2.xml.rels" => text.replace("</Relationships>", &link("rIdT", "timeline", "../timelines/timeline1.xml")),
            _ => text.to_owned(),
        }
        },
        &[
            ("xl/timelineCaches/timelineCache1.xml", cache),
            ("xl/timelines/timeline1.xml", shown),
        ],
    );
    let done = edited(
        &host,
        json!({ "heseb": 1, "remove": { "Sum": { "pivots": true } } }),
    );
    assert!(
        done.warnings
            .iter()
            .any(|w| w.message.contains("timeline \"Day\"")),
        "{:?}",
        done.warnings
    );
    for name in names(&done.xlsx) {
        assert!(!name.contains("timeline"), "{name}");
        assert!(!part(&done.xlsx, &name).contains("imeline"), "{name}");
    }
}

/// Thousands of shades of the colours of the theme.
#[test]
fn many_shades() {
    let run = |i: i32| {
        let share = f64::from(i / 6) / 5000.0 + 0.0001;
        json!({ "text": "a", "color": { "base": format!("accent{}", i % 6 + 1), "lighter": share } })
    };
    let runs: Vec<Value> = (0..24_000).map(run).collect();
    let mut cells = serde_json::Map::new();
    for (i, some) in runs.chunks(100).enumerate() {
        cells.insert(format!("A{}", i + 1), json!({ "rich": some }));
    }
    let start = Instant::now();
    let _ = book(json!([{ "name": "S", "cells": cells }]));
    assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
}

/// An empty list of formats takes the new ones; it does not stand twice.
#[test]
fn an_empty_list_of_formats_is_filled() {
    let host = book(json!([{ "name": "S", "cells": { "A1": 5 } }]));
    let host = altered(
        &host.xlsx,
        |name, text| match name {
            "xl/styles.xml" => {
                let text = text.replace("<numFmts", "<x").replace("</numFmts>", "</x>");
                let at = text.find("<fonts").expect("fonts");
                format!("{}<numFmts count=\"0\"/>{}", &text[..at], &text[at..])
            }
            _ => text.to_owned(),
        },
        &[],
    );
    let host = altered(
        &host,
        |name, text| match name {
            // The list of formats Heseb wrote is taken out again.
            "xl/styles.xml" => {
                let (a, rest) = text.split_once("<x").map_or((text, ""), |x| x);
                match rest.split_once("</x>") {
                    Some((_, b)) => format!("{a}{b}"),
                    None => text.to_owned(),
                }
            }
            _ => text.to_owned(),
        },
        &[],
    );
    let done = edited(
        &host,
        json!({ "heseb": 1, "cells": { "S": { "A1": { "value": 5, "format": "0.000%" } } } }),
    );
    let styles = part(&done.xlsx, "xl/styles.xml");
    assert_eq!(styles.matches("<numFmts").count(), 1, "{styles}");
    assert!(styles.contains("formatCode=\"0.000%\""), "{styles}");
}

/// A table has its own filter buttons; none of the sheet lie over it.
#[test]
fn no_filter_of_the_sheet_over_a_table() {
    let host = book(
        json!([{ "name": "S", "tables": [{ "name": "Tab", "at": "A1",
        "columns": ["A", "B"], "rows": [[1, 2], [3, 4]] }] }]),
    );
    let told = heseb::edit::edit(
        &host.xlsx,
        &json!({ "heseb": 1, "layout": { "S": { "filter": { "range": "A1:B3" } } } }).to_string(),
        &Limits::default(),
    );
    let Err(heseb::Error::Invalid(p)) = told else {
        panic!("{told:?}")
    };
    assert!(
        p.iter()
            .any(|p| p.message.contains("lies over the table \"Tab\"")),
        "{p:?}"
    );
}

/// Two keys for the same sheet would have one of them lost.
#[test]
fn a_sheet_is_named_once() {
    let host = book(json!([{ "name": "S", "cells": { "A1": 1 } }]));
    for change in [
        json!({ "heseb": 1, "layout": { "S": { "freeze": "B3" }, "s": { "tab_color": "#FF0000" } } }),
        json!({ "heseb": 1, "remove": { "S": { "validations": true }, "s": { "links": true } } }),
    ] {
        let told = heseb::edit::edit(&host.xlsx, &change.to_string(), &Limits::default());
        let Err(heseb::Error::Invalid(p)) = told else {
            panic!("{told:?}")
        };
        assert!(
            p.iter().any(|p| p.message.contains("name the same sheet")),
            "{p:?}"
        );
    }
}

/// Waterfalls have as many totals as points at most, and finding them is
/// quick.
#[test]
fn totals_of_waterfalls_are_bounded() {
    let many: Vec<String> = (0..100_001).map(|i| format!("B{}", i % 9 + 2)).collect();
    let all = json!({ "heseb": 1, "sheets": [{ "name": "S",
        "rows": [["a", 1], ["b", 2], ["c", 3]],
        "charts": [{ "type": "waterfall", "at": "D2", "series": [{ "values": "B1:B3" }], "totals": many }] }] });
    let start = Instant::now();
    let told = heseb::render(&all.to_string(), &Limits::default());
    assert!(start.elapsed().as_secs() < 20);
    let Err(heseb::Error::Invalid(p)) = told else {
        panic!("it was made")
    };
    assert!(
        p.iter().any(|p| p.message.contains("up to 100000 totals")),
        "{p:?}"
    );
}

/// What a rule that loses its first cell moves is its own formula only, not
/// the dates of small charts after it.
#[test]
fn small_charts_keep_their_dates_when_a_rule_shrinks() {
    let host = book(
        json!([{ "name": "S", "rows": [[1, 2, 3], [2, 3, 4], [3, 4, 5]],
        "validations": [{ "range": "A1:A3", "allow": "custom", "formula": "=A1>0" }],
        "sparklines": [{ "at": "E1", "data": "A1:C1" }] }]),
    );
    let host = altered(
        &host.xlsx,
        |name, text| match name {
            "xl/worksheets/sheet1.xml" => {
                text.replace("<x14:sparklines>", "<xm:f>S!C1:C3</xm:f><x14:sparklines>")
            }
            _ => text.to_owned(),
        },
        &[],
    );
    let done = edited(
        &host,
        json!({ "heseb": 1, "remove": { "S": { "validations": ["A1"] } } }),
    );
    let sheet = part(&done.xlsx, "xl/worksheets/sheet1.xml");
    assert!(
        sheet.contains("<xm:f>S!C1:C3</xm:f><x14:sparklines>"),
        "{sheet}"
    );
    assert!(sheet.contains("sqref=\"A2:A3\""), "{sheet}");
    assert!(
        sheet.contains("A2&gt;0") || sheet.contains("A2>0"),
        "{sheet}"
    );
}

/// Headers for the first page are those of the others, word for word.
#[test]
fn headers_of_the_first_page_keep_their_words() {
    let host = book(json!([{ "name": "S", "cells": { "A1": 1 },
        "print": { "header": { "center": "x" } } }]));
    let host = altered(
        &host.xlsx,
        |name, text| match name {
            "xl/worksheets/sheet1.xml" => {
                text.replace("<headerFooter", "<headerFooter differentFirst=\"1\"")
            }
            _ => text.to_owned(),
        },
        &[],
    );
    let done = edited(
        &host,
        json!({ "heseb": 1, "layout": { "S": { "print": { "header": { "center": "see oddHeader" } } } } }),
    );
    let sheet = part(&done.xlsx, "xl/worksheets/sheet1.xml");
    assert!(
        sheet.contains(">&amp;Csee oddHeader</firstHeader>"),
        "{sheet}"
    );
}
