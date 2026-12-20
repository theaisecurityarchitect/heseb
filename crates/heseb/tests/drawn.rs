//! What charts, shapes and pivot tables keep of the cells. What is expected
//! here is what Excel wrote for the same cells.

use std::collections::BTreeMap;
use std::io::Read;

use heseb::Limits;
use heseb::edit::{Edited, edit};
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

fn again(all: &BTreeMap<String, String>) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, text) in all {
        let o = zip::write::SimpleFileOptions::default();
        zip.start_file(name.as_str(), o).expect("a part");
        std::io::Write::write_all(&mut zip, text.as_bytes()).expect("content");
    }
    zip.finish().expect("a file").into_inner()
}

/// The points of the copy of a range in a chart: its kind, how many there
/// are, and those that say something.
fn copy(xlsx: &[u8], chart: usize, range: &str) -> String {
    let xml = &parts(xlsx)[&format!("xl/charts/chart{chart}.xml")];
    let at = xml
        .find(&format!("<c:f>{range}</c:f>"))
        .unwrap_or_else(|| panic!("{range} in {xml}"));
    let kind = &xml[xml[..at].rfind('<').expect("a tag") + 3..at - 1];
    let rest = &xml[at..];
    let rest = &rest[..rest.find(&format!("</c:{kind}>")).expect("an end")];
    let count = rest.split("ptCount val=\"").nth(1).expect("a count");
    let mut out = format!("{kind} {}", &count[..count.find('"').expect("a quote")]);
    for level in rest.split("<c:lvl>") {
        for p in level.split("<c:pt idx=\"").skip(1) {
            let v = p.split("<c:v>").nth(1).expect("a value");
            let own = p[..p.find('>').expect("a tag")]
                .split("formatCode=\"")
                .nth(1);
            let own = own.map_or_else(String::new, |o| format!("[{}]", o.trim_end_matches('"')));
            let v = &v[..v.find('<').expect("an end")];
            out.push_str(&format!(
                " {}{own}={v}",
                &p[..p.find('"').expect("a quote")]
            ));
        }
        out.push_str(" |");
    }
    out.trim_end_matches(" |").to_owned()
}

fn odd() -> Value {
    json!({ "heseb": 1, "sheets": [{ "name": "S",
        "row_heights": { "9": 0 }, "columns": { "I": { "hidden": true } },
        "cells": {
            "A2": "a", "A3": 7, "A5": true, "A6": { "date": "2026-01-31" }, "A7": { "error": "#N/A" },
            "A8": "", "A9": "hidden", "A10": "z",
            "B2": 1, "B3": "text", "B5": true, "B6": { "value": 2.5, "format": "0.00" },
            "B7": { "error": "#N/A" }, "B8": { "formula": "=\"\"" }, "B9": 99, "B10": 0.1,
            "C2": { "date": "2026-01-01" }, "C3": { "date": "2026-02-01" }, "C4": 5,
            "D2": "x", "D3": "y", "H2": 1, "I2": 2, "J2": 4 },
        "charts": [
            { "type": "column", "at": "L2", "series": [{ "values": "B2:B10", "categories": "A2:A10" }] },
            { "type": "line", "at": "L20", "series": [
                { "values": "B2:B4", "categories": "C2:C4" }, { "values": "H2:J2", "categories": "D2:D4" }] }] }] })
}

#[test]
fn a_new_chart_keeps_what_excel_keeps() {
    let x = render(&odd());
    assert_eq!(
        copy(&x, 1, "S!$A$2:$A$10"),
        "strRef 8 0=a 1=7 3=TRUE 4=2026-01-31 5=#N/A 7=z"
    );
    assert_eq!(
        copy(&x, 1, "S!$B$2:$B$10"),
        "numRef 8 0=1 1=0 3=1 4[0.00]=2.5 5=#N/A 6=0 7=0.1"
    );
    assert_eq!(
        copy(&x, 2, "S!$C$2:$C$4"),
        "numRef 3 0=46023 1=46054 2[General]=5"
    );
    assert_eq!(copy(&x, 2, "S!$H$2:$J$2"), "numRef 2 0=1 1=4");
    assert_eq!(copy(&x, 2, "S!$D$2:$D$4"), "strRef 2 0=x 1=y");
}

#[test]
fn charts_follow_changed_cells() {
    let x = render(&odd());
    let d = done(
        &x,
        &json!({ "heseb": 1,
        "cells": { "S": { "A2": "first", "B3": 12.5, "B2": { "formula": "=H2*3" }, "C2:C4": { "format": "d.m.yy" } } },
        "row_heights": { "S": { "9": 15, "10": 0 } } }),
    );
    assert_eq!(
        copy(&d.xlsx, 1, "S!$A$2:$A$10"),
        "strRef 8 0=first 1=7 3=TRUE 4=2026-01-31 5=#N/A 7=hidden"
    );
    assert_eq!(
        copy(&d.xlsx, 1, "S!$B$2:$B$10"),
        "numRef 8 0=3 1=12.5 3=1 4[0.00]=2.5 5=#N/A 6=0 7=99"
    );
    assert_eq!(
        copy(&d.xlsx, 2, "S!$C$2:$C$4"),
        "numRef 3 0=46023 1=46054 2=5"
    );
    // Rows in between belong to the chart as well.
    let d = done(
        &x,
        &json!({ "heseb": 1, "rows": { "S": [{ "insert": [["new", 8]], "before": 3 }, { "remove": "5:7" }] } }),
    );
    assert_eq!(
        copy(&d.xlsx, 1, "S!$A$2:$A$8"),
        "strRef 6 0=a 1=new 2=7 5=z"
    );
}

#[test]
fn charts_nothing_is_said_about_stay() {
    let mut all = parts(&render(&odd()));
    // As an Excel in another language writes it.
    let chart = all.get_mut("xl/charts/chart1.xml").expect("a chart");
    *chart = chart
        .replace(">TRUE<", ">WAHR<")
        .replace("2026-01-31", "31.01.2026");
    let chart = chart.clone();
    let file = again(&all);
    let d = done(
        &file,
        &json!({ "heseb": 1, "cells": { "S": { "Z99": 1, "A20": "x" } } }),
    );
    assert_eq!(parts(&d.xlsx)["xl/charts/chart1.xml"], chart);
}

#[test]
fn a_result_nobody_knows_is_left_out() {
    let d = done(
        &render(&odd()),
        &json!({ "heseb": 1, "cells": { "S": {
        "B2": { "formula": "=RAND()" } } } }),
    );
    let has = copy(&d.xlsx, 1, "S!$B$2:$B$10");
    assert!(has.starts_with("numRef 8 1=0 3=1"), "{has}");
}

#[test]
fn levels_names_and_lists_of_ranges() {
    let doc = json!({ "heseb": 1, "names": { "Vals": "=S!$C$2:$C$4" }, "sheets": [{ "name": "S",
        "rows": [["", "", ""], ["G1", "p", 1], ["G1", "q", 2], ["G2", "r", 3]],
        "charts": [{ "type": "column", "at": "F2", "series": [{ "values": "C2:C4", "categories": "B2:B4" }] }] }] });
    let mut all = parts(&render(&doc));
    let chart = all.get_mut("xl/charts/chart1.xml").expect("a chart");
    let a = chart.find("<c:strRef><c:f>S!$B").expect("labels");
    let b = a + chart[a..].find("</c:strRef>").expect("an end") + "</c:strRef>".len();
    chart.replace_range(
        a..b,
        "<c:multiLvlStrRef><c:f>S!$A$2:$B$4</c:f></c:multiLvlStrRef>",
    );
    *chart = chart.replace("<c:f>S!$C$2:$C$4</c:f>", "<c:f>[0]!Vals</c:f>");
    let file = again(&all);
    let d = done(
        &file,
        &json!({ "heseb": 1, "cells": { "S": { "B3": "new", "C4": 30 } } }),
    );
    assert_eq!(
        copy(&d.xlsx, 1, "S!$A$2:$B$4"),
        "multiLvlStrRef 3 | 0=p 1=new 2=r | 0=G1 1=G1 2=G2"
    );
    assert_eq!(copy(&d.xlsx, 1, "[0]!Vals"), "numRef 3 0=1 1=2 2=30");
    let chart = all.get_mut("xl/charts/chart1.xml").expect("a chart");
    *chart = chart.replace("<c:f>[0]!Vals</c:f>", "<c:f>(S!$C$2,S!$C$4)</c:f>");
    let d = done(
        &again(&all),
        &json!({ "heseb": 1, "cells": { "S": { "C4": 30 } } }),
    );
    assert_eq!(copy(&d.xlsx, 1, "(S!$C$2,S!$C$4)"), "numRef 2 0=1 1=30");
}

#[test]
fn shapes_that_show_a_cell_follow_it() {
    let doc = json!({ "heseb": 1, "sheets": [{ "name": "S", "cells": { "A1": { "value": 5, "format": "0.00" } },
        "text_boxes": [{ "at": "C2", "text": "5.00" }] }] });
    let mut all = parts(&render(&doc));
    let part = all.get_mut("xl/drawings/drawing1.xml").expect("a drawing");
    assert!(part.contains("textlink=\"\""), "{part}");
    *part = part.replace("textlink=\"\"", "textlink=\"S!$A$1\"");
    let a = part.find("<a:r>").expect("a piece");
    let b = part.find("</a:r>").expect("its end") + 6;
    part.replace_range(
        a..b,
        "<a:fld id=\"{1}\" type=\"TxLink\"><a:rPr lang=\"en-US\"/><a:t>5.00</a:t></a:fld>",
    );
    let d = done(
        &again(&all),
        &json!({ "heseb": 1, "cells": { "S": { "A1": 7.25 } } }),
    );
    let xml = &parts(&d.xlsx)["xl/drawings/drawing1.xml"];
    assert!(xml.contains("<a:t>7.25</a:t>"), "{xml}");
}

#[test]
fn pivot_tables_over_changed_cells_are_filled_anew() {
    let doc = json!({ "heseb": 1, "sheets": [
        { "name": "Data", "tables": [{ "at": "A1", "name": "Sales", "columns": ["Region", "Amount"],
                                       "rows": [["North", 5], ["South", 7]] }] },
        { "name": "Sum", "pivots": [{ "at": "A3", "source": "Sales", "rows": ["Region"], "values": ["Amount"] }] }] });
    let mut all = parts(&render(&doc));
    let part = "xl/pivotCache/pivotCacheDefinition1.xml";
    let cache = all.get_mut(part).expect("a source");
    *cache = cache.replace(" refreshOnLoad=\"1\"", "");
    let file = again(&all);
    let asked = |x: &[u8]| parts(x)[part].contains("refreshOnLoad=\"1\"");
    let d = done(
        &file,
        &json!({ "heseb": 1, "cells": { "Data": { "B2": 50 } } }),
    );
    assert!(asked(&d.xlsx));
    assert!(
        d.warnings.iter().any(|w| w.message.contains("Sum!A3")),
        "{:?}",
        d.warnings
    );
    let d = done(
        &file,
        &json!({ "heseb": 1, "tables": { "Sales": { "remove": [1] } } }),
    );
    assert!(asked(&d.xlsx));
    let d = done(
        &file,
        &json!({ "heseb": 1, "cells": { "Data": { "F2": 50 } } }),
    );
    assert!(!asked(&d.xlsx));
}

#[test]
fn charts_whose_cells_a_name_works_out() {
    for calculates in [true, false] {
        let more = match calculates {
            true => json!({ "formula": "=SUM(B2:B9)" }),
            false => json!(0),
        };
        let doc = json!({ "heseb": 1,
            "names": { "Vals": "=OFFSET(S!$B$1,1,0,COUNTA(S!$A:$A)-1,1)" },
            "sheets": [{ "name": "S", "rows": [["k", "v"], ["a", 1], ["b", 2]], "cells": { "H1": more },
            "charts": [{ "type": "column", "at": "F2", "series": [{ "values": "B2:B3", "categories": "A2:A3" }] }] }] });
        let mut all = parts(&render(&doc));
        let chart = all.get_mut("xl/charts/chart1.xml").expect("a chart");
        *chart = chart.replace("<c:f>S!$B$2:$B$3</c:f>", "<c:f>[0]!Vals</c:f>");
        let change = json!({ "heseb": 1, "cells": { "S": { "A4": "c", "B4": 5 } } });
        let d = done(&again(&all), &change);
        assert_eq!(copy(&d.xlsx, 1, "[0]!Vals"), "numRef 3 0=1 1=2 2=5");
    }
}
