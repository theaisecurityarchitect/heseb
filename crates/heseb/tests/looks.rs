//! Looks of cells, columns and rows of an existing workbook. A file changed
//! this way was opened in Excel, with `tools/excel/open.py`.

use std::collections::BTreeMap;
use std::io::Read;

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

/// The inside of the look of a cell: the attributes of its `xf`, its font,
/// its fill, its border and its number format, as the file writes them.
fn look(xlsx: &[u8], sheet: usize, at: &str) -> Option<String> {
    let parts = parts(xlsx);
    let sheet = &parts[&format!("xl/worksheets/sheet{sheet}.xml")];
    let cell = sheet
        .split("<c ")
        .find(|c| c.starts_with(&format!("r=\"{at}\"")))?;
    let tag = &cell[..cell.find('>')?];
    let index = |text: &str, name: &str| -> usize {
        let from = text.split(&format!("{name}=\"")).nth(1).unwrap_or("0\"");
        from[..from.find('"').expect("a quote")]
            .parse()
            .expect("a number")
    };
    let styles = &parts["xl/styles.xml"];
    let list = |name: &str, item: &str| -> Vec<String> {
        let all = styles.split(&format!("<{name} ")).nth(1).expect("a list");
        let all = &all[..all.find(&format!("</{name}>")).expect("an end")];
        let one = |x: &str| format!("<{item}{x}");
        all.split(&format!("<{item}")).skip(1).map(one).collect()
    };
    let xf = list("cellXfs", "xf")[index(tag, " s")].clone();
    let font = list("fonts", "font>").remove(index(&xf, "fontId"));
    let fill = list("fills", "fill>").remove(index(&xf, "fillId"));
    let border = list("borders", "border").remove(index(&xf, "borderId"));
    let id = index(&xf, "numFmtId");
    let code = styles
        .split(&format!("numFmtId=\"{id}\" formatCode=\""))
        .nth(1);
    let code = code.map_or_else(
        || id.to_string(),
        |c| c[..c.find('"').expect("a quote")].to_owned(),
    );
    let sits = xf.split_once('>').map_or("", |x| x.1);
    Some(format!("{font}{fill}{border}{sits}[{code}]"))
}

fn book() -> Vec<u8> {
    render(&json!({
        "heseb": 1,
        "names": { "Head": "=One!$A$1:$B$1", "Sum": "=One!$B$4" },
        "sheets": [
            { "name": "One",
              "columns": { "B": { "width": 12, "italic": true } },
              "merge": ["D1:E2"],
              "cells": { "A1": { "value": "Item", "size": 14 }, "B1": "Price",
                         "A2": "Desk", "B2": { "value": 320, "border": "thin", "format": "#,##0.00" },
                         "A3": "Lamp", "B3": 79, "B4": { "formula": "=SUM(B2:B3)" }, "D1": "Both" } },
            { "name": "Two", "tables": [{ "at": "A1", "name": "Sales", "columns": ["Item", "Price"],
                                          "rows": [["Desk", 320], ["Lamp", 79]] }] },
            { "name": "Bare" }
        ]
    }))
}

#[test]
fn a_look_alone_keeps_the_content() {
    let d = done(
        &book(),
        &json!({ "heseb": 1, "cells": { "One": {
        "B2": { "bold": true, "color": "#C00000" },
        "B4": { "fill": "#FFEE00", "format": "0.0" },
        "A2": { "value": "Chair", "italic": true }
    } } }),
    );
    assert_eq!((d.changed, d.restyled), (1, 3));
    let sheet = &parts(&d.xlsx)["xl/worksheets/sheet1.xml"];
    assert!(sheet.contains("<v>320</v>"), "{sheet}");
    assert!(sheet.contains("<f>SUM(B2:B3)</f><v>399</v>"), "{sheet}");
    // What was not named stays: the border, the format and the italics.
    let b2 = look(&d.xlsx, 1, "B2").expect("a look");
    for part in [
        "<b/>",
        "<i/>",
        "rgb=\"FFC00000\"",
        "<left style=\"thin\"",
        "[#,##0.00]",
    ] {
        assert!(b2.contains(part), "{part} in {b2}");
    }
    let b4 = look(&d.xlsx, 1, "B4").expect("a look");
    assert!(b4.contains("FFFFEE00") && b4.contains("[0.0]"), "{b4}");
    assert!(look(&d.xlsx, 1, "A2").expect("a look").contains("<i/>"));
}

#[test]
fn small_ranges_are_laid_over_large_ones() {
    let d = done(
        &book(),
        &json!({ "heseb": 1,
            "styles": { "strong": { "bold": true }, "head": { "extends": "strong", "align": "center" } },
            "cells": { "One": { "A2": { "bold": false }, "A1:C9": { "style": "strong" }, "C7": { "underline": true } } },
            "names": { "Head": { "style": "head", "color": "accent1" } }
        }),
    );
    assert_eq!(d.restyled, 27);
    let bold = |at: &str| look(&d.xlsx, 1, at).expect("a look").contains("<b/>");
    assert!(bold("A3") && bold("C9") && bold("C7") && !bold("A2"));
    let a1 = look(&d.xlsx, 1, "A1").expect("a look");
    for part in [
        "<b/>",
        "<sz val=\"14\"/>",
        "theme=\"4\"",
        "horizontal=\"center\"",
    ] {
        assert!(a1.contains(part), "{part} in {a1}");
    }
    // A new cell takes the look of its column first.
    let b9 = look(&d.xlsx, 1, "B9").expect("a look");
    assert!(b9.contains("<b/><i/>"), "{b9}");
}

#[test]
fn the_first_of_merged_cells_speaks_for_all() {
    let change = json!({ "heseb": 1, "cells": { "One": { "D1": { "border": "thick" } } } });
    let d = done(&book(), &change);
    for at in ["D1", "E1", "D2", "E2"] {
        let l = look(&d.xlsx, 1, at).expect("a look");
        assert!(l.contains("<bottom style=\"thick\""), "{at}: {l}");
    }
}

#[test]
fn columns_and_rows() {
    let d = done(
        &book(),
        &json!({ "heseb": 1,
            "columns": { "One": { "A:B": { "bold": true }, "C": 20, "D:E": { "hidden": true } },
                         "Two": { "A:B": "auto" }, "Bare": { "B": { "width": 3 } } },
            "row_heights": { "One": { "2:3": 30, "7": 12.5, "9": 0 }, "Bare": { "4": 50 } }
        }),
    );
    let all = parts(&d.xlsx);
    let one = &all["xl/worksheets/sheet1.xml"];
    for part in [
        "<col min=\"3\" max=\"3\" width=\"20.7109375\" customWidth=\"1\"/>",
        "<col min=\"4\" max=\"5\" width=\"9.140625\" hidden=\"1\"/>",
        "<row r=\"2\" ht=\"30\" customHeight=\"1\">",
        "<row r=\"7\" ht=\"12.5\" customHeight=\"1\"/>",
        "<row r=\"9\" ht=\"0\" customHeight=\"1\" hidden=\"1\"/>",
    ] {
        assert!(one.contains(part), "{part} in {one}");
    }
    // The column is bold, its cells are, and so is one that comes later.
    let b2 = look(&d.xlsx, 1, "B2").expect("a look");
    assert!(b2.contains("<b/><i/>") && b2.contains("[#,##0.00]"), "{b2}");
    let later = json!({ "heseb": 1, "cells": { "One": { "A8": "new" } } });
    let d2 = done(&d.xlsx, &later);
    assert!(look(&d2.xlsx, 1, "A8").expect("a look").contains("<b/>"));
    let two = &all["xl/worksheets/sheet2.xml"];
    assert!(
        two.contains("<cols><col min=\"1\" max=\"1\" width=\""),
        "{two}"
    );
    assert!(two.find("<cols>") < two.find("<sheetData>"));
    let bare = &all["xl/worksheets/sheet3.xml"];
    assert!(
        bare.contains("<sheetData><row r=\"4\" ht=\"50\" customHeight=\"1\"/></sheetData>"),
        "{bare}"
    );
    // Shown again, and as high as was said.
    let back = done(
        &d.xlsx,
        &json!({ "heseb": 1,
        "columns": { "One": { "D:E": { "hidden": false } } }, "row_heights": { "One": { "9": 20 } } }),
    );
    let one = &parts(&back.xlsx)["xl/worksheets/sheet1.xml"];
    assert!(!one.contains("hidden"), "{one}");
}

#[test]
fn the_look_of_a_row_crosses_that_of_a_column() {
    let mut all = parts(&book());
    let sheet = all.get_mut("xl/worksheets/sheet1.xml").expect("a sheet");
    *sheet = sheet.replacen("<row r=\"3\"", "<row r=\"3\" s=\"1\" customFormat=\"1\"", 1);
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, text) in &all {
        let o = zip::write::SimpleFileOptions::default();
        zip.start_file(name.as_str(), o).expect("a part");
        std::io::Write::write_all(&mut zip, text.as_bytes()).expect("content");
    }
    let file = zip.finish().expect("a file").into_inner();
    let change = json!({ "heseb": 1, "columns": { "One": { "H": { "bold": true } } } });
    let d = done(&file, &change);
    assert!(look(&d.xlsx, 1, "H3").expect("a cell").contains("<b/>"));
    assert_eq!(look(&d.xlsx, 1, "H2"), None);
}

#[test]
fn new_rows_take_the_look_over() {
    let d = done(
        &book(),
        &json!({ "heseb": 1,
            "cells": { "Two": { "A3:B3": { "bold": true } }, "One": { "A2": { "fill": "red" } } },
            "tables": { "Sales": { "add": [["Chair", { "value": 140, "italic": true }], [{ "underline": true }, 5]] } },
            "rows": { "One": [{ "insert": [["new", { "value": 1, "strike": true }, { "fill": "blue" }]], "before": 3 }] }
        }),
    );
    let has = |sheet: usize, at: &str, part: &str| {
        let l = look(&d.xlsx, sheet, at).unwrap_or_default();
        assert!(l.contains(part), "{at}: {part} in {l}");
    };
    has(2, "A4", "<b/>");
    has(2, "B4", "<b/><i/>");
    has(2, "A5", "<b/><u/>");
    has(1, "A3", "FFFF0000");
    has(1, "B3", "<strike/>");
    has(1, "B3", "<i/>");
    has(1, "C3", "FF0000FF");
}

#[test]
fn dates_take_a_format_of_their_own() {
    let d = done(
        &book(),
        &json!({ "heseb": 1, "cells": { "One": {
        "C5": { "date": "2026-12-20", "bold": true },
        "C6": { "date": "2026-12-20", "format": "yyyy" } } } }),
    );
    assert!(look(&d.xlsx, 1, "C5").expect("a look").ends_with("[14]"));
    assert!(look(&d.xlsx, 1, "C6").expect("a look").ends_with("[yyyy]"));
}

#[test]
fn the_same_look_is_written_once() {
    let change = json!({ "heseb": 1, "cells": { "One": { "A1:C9": { "bold": true, "border": "thin", "fill": "red" } } } });
    let once = done(&book(), &change);
    let twice = done(&once.xlsx, &change);
    let of = |x: &[u8]| parts(x)["xl/styles.xml"].clone();
    assert_eq!(of(&once.xlsx), of(&twice.xlsx));
}

#[test]
fn sums_of_what_is_seen_follow_hidden_rows() {
    let file = render(&json!({ "heseb": 1, "sheets": [{ "name": "S", "cells": {
        "A1": 1, "A2": 2, "A3": 4, "A4": { "formula": "=SUBTOTAL(109,A1:A3)" } } }] }));
    let hide = json!({ "heseb": 1, "row_heights": { "S": { "2": 0 } } });
    let d = done(&file, &hide);
    assert_eq!(
        (d.recalculated, d.left_to_excel),
        (1, 0),
        "{:?}",
        d.warnings
    );
    assert!(parts(&d.xlsx)["xl/worksheets/sheet1.xml"].contains("<v>5</v>"));
    let show = json!({ "heseb": 1, "row_heights": { "S": { "1:3": 20 } } });
    let d = done(&d.xlsx, &show);
    assert!(parts(&d.xlsx)["xl/worksheets/sheet1.xml"].contains("<v>7</v>"));
}

#[test]
fn mistakes_are_told() {
    let wrong = |change: Value, path: &str, says: &str| {
        let p = refused(&book(), &change);
        assert!(
            p.iter().any(|p| p.path == path && p.message.contains(says)),
            "{path}: {says} in {p:?}"
        );
        assert_eq!(p.len(), 1, "{p:?}");
    };
    wrong(
        json!({ "heseb": 1, "cells": { "One": { "A1": { "style": "hed" } } }, "styles": { "head": { "bold": true } } }),
        "/cells/One/A1/style",
        "no style named",
    );
    wrong(
        json!({ "heseb": 1, "cells": { "One": { "A1": { "format": "\"open" } } } }),
        "/cells/One/A1/format",
        "not a number format",
    );
    wrong(
        json!({ "heseb": 1, "columns": { "One": { "7": 3 } } }),
        "/columns/One/7",
        "not a column",
    );
    wrong(
        json!({ "heseb": 1, "columns": { "One": { "A:C": 3, "B": 4 } } }),
        "/columns/One/B",
        "named twice",
    );
    wrong(
        json!({ "heseb": 1, "columns": { "Onne": { "A": 3 } } }),
        "/columns/Onne",
        "no sheet",
    );
    wrong(
        json!({ "heseb": 1, "row_heights": { "One": { "3": 900 } } }),
        "/row_heights/One/3",
        "409",
    );
    wrong(
        json!({ "heseb": 1, "cells": { "One": { "A1:Z9999": { "bold": true } } } }),
        "/cells/One/A1:Z9999",
        "up to 100000",
    );
    wrong(
        json!({ "heseb": 1, "cells": { "One": { "A1": {} } } }),
        "/cells/One/A1",
        "exactly one",
    );
}
