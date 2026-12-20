//! Charts, pictures, shapes, rules, notes and links that come to sheets of
//! existing workbooks, and go from them.

use std::collections::BTreeMap;
use std::io::{Read, Write};

use heseb::files::Files;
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

/// The same workbook with some of its parts written otherwise.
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

/// A PNG of one pixel.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

fn files() -> Files {
    let mut f = Files::new();
    assert!(f.insert("dot.png", heseb::files::base64(PNG).expect("base64")));
    f
}

fn try_edit(xlsx: &[u8], change: &Value) -> Result<Vec<u8>, Error> {
    let handed = heseb::Handed::default();
    heseb::edit::edit_with_files(
        xlsx,
        &change.to_string(),
        handed,
        &files(),
        &Limits::default(),
    )
    .map(|e| e.xlsx)
}

fn edit(xlsx: &[u8], change: &Value) -> Vec<u8> {
    try_edit(xlsx, change).unwrap_or_else(|e| panic!("{e}"))
}

fn refused(xlsx: &[u8], change: &Value) -> Vec<Problem> {
    match try_edit(xlsx, change).expect_err("a problem") {
        Error::Invalid(p) => p,
        e => panic!("{e}"),
    }
}

/// What `inspect` says of a sheet.
fn sheet(xlsx: &[u8], i: usize) -> Value {
    heseb::edit::inspect(xlsx, &Limits::default()).expect("a workbook")["sheets"][i].clone()
}

/// Every element is closed, no attribute is there twice, and every prefix is
/// declared.
fn well_formed(name: &str, text: &str) {
    let mut open: Vec<(&str, Vec<&str>)> = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        let end = at + rest[at..].find('>').expect("an end of a tag");
        let tag = &rest[at + 1..end];
        rest = &rest[end + 1..];
        if tag.starts_with(['?', '!']) {
            continue;
        }
        if let Some(closed) = tag.strip_prefix('/') {
            let (was, _) = open.pop().unwrap_or_else(|| panic!("{name}: {tag}"));
            assert_eq!(was, closed.trim_end(), "{name}");
            continue;
        }
        let alone = tag.ends_with('/');
        let tag = tag.trim_end_matches('/');
        let element = tag.split([' ', '\n', '\r', '\t']).next().expect("a name");
        let mut names = Vec::new();
        for (i, piece) in tag[element.len()..].split('"').enumerate() {
            if i % 2 == 0 && piece.contains('=') {
                let a = piece.trim().trim_end_matches('=').trim_end();
                assert!(!names.contains(&a), "{name}: {a} twice in {tag}");
                names.push(a);
            }
        }
        let declared: Vec<&str> = names
            .iter()
            .filter_map(|a| a.strip_prefix("xmlns:"))
            .collect();
        open.push((element, declared));
        for p in names
            .iter()
            .chain([&element])
            .filter_map(|n| n.split_once(':'))
        {
            assert!(
                ["xml", "xmlns"].contains(&p.0) || open.iter().any(|(_, d)| d.contains(&p.0)),
                "{name}: the prefix of {}:{} is not declared",
                p.0,
                p.1
            );
        }
        if alone {
            open.pop();
        }
    }
    assert!(open.is_empty(), "{name}: {open:?}");
}

/// The addresses of all parts lead to parts, all parts but a few are led to,
/// and all of them are XML.
fn whole(xlsx: &[u8]) -> BTreeMap<String, String> {
    let all = parts(xlsx);
    let mut reached = std::collections::BTreeSet::new();
    for (name, text) in &all {
        if name.ends_with(".xml") || name.ends_with(".rels") || name.ends_with(".vml") {
            well_formed(name, text);
        }
        let Some((dir, file)) = name.split_once("_rels/") else {
            continue;
        };
        let owner = format!("{dir}{}", file.trim_end_matches(".rels"));
        assert!(
            file == ".rels" || all.contains_key(&owner),
            "{name} of nothing"
        );
        for r in text.split("<Relationship ").skip(1) {
            let r = &r[..r.find('>').expect("an end")];
            if r.contains("TargetMode=\"External\"") {
                continue;
            }
            let target = r.split("Target=\"").nth(1).expect("a target");
            let target = &target[..target.find('"').expect("an end")];
            let mut at: Vec<&str> = if target.starts_with('/') {
                Vec::new()
            } else {
                dir.split('/').filter(|p| !p.is_empty()).collect()
            };
            for p in target.split('/').filter(|p| !p.is_empty()) {
                if p == ".." {
                    at.pop();
                } else {
                    at.push(p);
                }
            }
            let at = at.join("/");
            assert!(all.contains_key(&at), "{name} leads to {at}");
            reached.insert(at);
        }
    }
    for name in all.keys() {
        assert!(
            name.contains("_rels/") || name == "[Content_Types].xml" || reached.contains(name),
            "nothing leads to {name}"
        );
    }
    all
}

fn host() -> Vec<u8> {
    heseb::render(
        &json!({ "heseb": 1, "names": { "Vals": "=S!$B$2:$B$4" }, "sheets": [
            { "name": "S",
              "rows": [["Item", "Net"], ["a", 1.5], ["b", 2], ["c", 3]],
              "cells": { "E1": { "value": "n", "note": "old" }, "E2": { "value": "c", "comment": "Old talk" },
                         "E3": { "value": "l", "link": "https://example.org/old" }, "E5": "x" },
              "validations": [{ "range": "D1:D9", "allow": "custom", "formula": "=LEN(D1)=4" }],
              "conditional": [{ "range": "A1:A9", "formula": "=A1=$B$1", "color": "#9C0006" },
                              { "range": "B1:B9", "bar": "#638EC6" }],
              "sparklines": [{ "at": "F1", "data": "A2:B2" }],
              "charts": [{ "type": "column", "at": "H2", "data": "A1:B4", "title": "First" }] },
            { "name": "Empty T", "rows": [["x", 5], ["y", 6]] }
        ] })
        .to_string(),
        &Limits::default(),
    )
    .unwrap_or_else(|e| panic!("{e}"))
    .xlsx
}

fn much() -> Value {
    json!({ "heseb": 1,
        "cells": {
            "S": { "B4": 30, "E1": { "note": "new note" },
                   "E2": { "comment": { "author": "Ann", "comment": "New talk", "replies": [{ "author": "Bob", "comment": "Yes" }] } },
                   "E3": { "link": "https://example.org/new" },
                   "E6": { "link": { "to": "#'Empty T'!A1", "tip": "There" } },
                   "E7": { "value": "mail", "link": "mailto:a@example.org", "bold": true } },
            "Empty T": { "A1": { "note": "first" }, "B1": { "comment": "hello" }, "C1": { "link": "https://example.org/t" } }
        },
        "add": {
            "S": { "charts": [{ "type": "line", "data": "A1:B4", "at": "H20", "title": "Second" },
                              { "type": "pie", "at": "P2", "series": [{ "values": "Vals", "categories": "A2:A4" }] }],
                   "images": [{ "src": "dot.png", "at": "P20" }],
                   "text_boxes": [{ "at": "H38", "text": "Hallo" }], "shapes": [{ "shape": "star", "at": "L38" }],
                   "validations": [{ "range": "D1:D2", "allow": "list", "values": ["x", "y"] },
                                   { "range": "C1:C9", "allow": "whole", "min": 1, "max": 9 }],
                   "conditional": [{ "range": "B2:B4", "when": ">", "value": 2, "fill": "#FFC7CE", "bold": true },
                                   { "range": "A2:A4", "bar": "#00AA00" }],
                   "sparklines": [{ "at": "F2", "data": "A3:B3" }] },
            "Empty T": { "charts": [{ "type": "bar", "data": "S!A1:B4", "at": "D1" }],
                         "images": [{ "src": "dot.png", "at": "H20" }],
                         "conditional": [{ "range": "B1:B2", "when": ">", "value": 5, "color": "#00AA00" }],
                         "sparklines": [{ "at": "D1", "data": "A1:B1" }],
                         "validations": [{ "range": "A5", "allow": "list", "source": "S!A2:A4" }] }
        }
    })
}

#[test]
fn things_are_added_to_sheets_that_exist() {
    let out = edit(&host(), &much());
    if let Ok(to) = std::env::var("KEEP_ADDED") {
        std::fs::write(to, &out).expect("a file");
    }
    let all = whole(&out);
    let s = sheet(&out, 0);
    let titles: Vec<&str> = s["charts"]
        .as_array()
        .expect("charts")
        .iter()
        .filter_map(|c| c["title"].as_str())
        .collect();
    assert_eq!(titles, ["First", "Second"]);
    assert_eq!(s["charts"].as_array().expect("charts").len(), 3);
    assert_eq!(s["images"][0]["at"], "P20");
    assert_eq!(s["text_boxes"][0]["at"], "H38");
    assert_eq!(s["shapes"][0]["at"], "L38");
    assert_eq!(s["notes"], json!(["E1", "E2"]));
    assert_eq!(s["links"], json!(["E3", "E6", "E7"]));
    assert_eq!(s["sparklines"], json!(["F1", "F2"]));
    let t = sheet(&out, 1);
    assert_eq!(t["notes"], json!(["A1", "B1"]));
    assert_eq!(t["links"], json!(["C1"]));
    assert_eq!(t["validations"], json!(["A5"]));
    assert_eq!(t["charts"][0]["at"], "D1");

    // The rule that gave way no longer counts in D1:D2, and reads its own cells.
    let one = &all["xl/worksheets/sheet1.xml"];
    assert!(one.contains("<formula1>LEN(D3)=4</formula1>"), "{one}");
    assert!(one.contains("sqref=\"D3:D9\""), "{one}");
    // The new look comes first.
    let new = one.find("<formula>2</formula>").expect("the new rule");
    let rule = &one[one[..new].rfind("<cfRule").expect("a rule")..new];
    assert!(rule.contains("priority=\"1\""), "{rule}");
    // What an address was and is no longer is gone, and the new one is there.
    let rels = &all["xl/worksheets/_rels/sheet1.xml.rels"];
    assert!(!rels.contains("example.org/old"), "{rels}");
    assert!(rels.contains("https://example.org/new"), "{rels}");
    assert!(rels.contains("mailto:a@example.org"), "{rels}");
    // The copy in the new charts is what the cells are now.
    let second = all.values().find(|t| t.contains(">Second<")).expect("it");
    assert!(second.contains("<c:v>30</c:v>"), "{second}");
    let talk: String = all
        .iter()
        .filter(|(n, _)| n.contains("threadedComment"))
        .map(|(_, t)| t.as_str())
        .collect();
    assert!(talk.contains("New talk") && talk.contains("Yes") && talk.contains("hello"));
    assert!(!talk.contains("Old talk"), "{talk}");
}

#[test]
fn people_the_workbook_knows_are_named() {
    let book = json!({ "heseb": 1, "sheets": [{ "name": "S", "rows": [
        [{ "value": 1, "comment": { "comment": "Hi", "author": "Ann Lee" } }], [2]] }] });
    let host = heseb::render(&book.to_string(), &Limits::default())
        .expect("a workbook")
        .xlsx;
    // As Excel writes somebody with an account.
    let host = altered(&host, |name, text| match name {
        "xl/persons/person.xml" | "xl/threadedComments/threadedComment1.xml" => {
            let from = text
                .find("ersonId=\"")
                .map_or_else(|| text.find(" id=\"").map(|i| i + 5), |i| Some(i + 9));
            let from = from.expect("a person");
            text.replace(
                &text[from..from + 38],
                "{11111111-2222-4333-8444-555555555555}",
            )
        }
        _ => text,
    });
    let change = json!({ "heseb": 1, "cells": { "S": { "A2": { "comment": {
        "comment": "@ann lee and @Bob", "author": "Cleo", "mentions": ["ann lee", "Bob"] } } } } });
    let out = edit(&host, &change);
    if let Ok(to) = std::env::var("KEEP_NAMED") {
        std::fs::write(to, &out).expect("a file");
    }
    let all = whole(&out);
    let people = &all["xl/persons/person.xml"];
    assert_eq!(people.matches("<person ").count(), 3, "{people}");
    let talk = &all["xl/threadedComments/threadedComment1.xml"];
    assert!(
        talk.contains("mentionpersonId=\"{11111111-2222-4333-8444-555555555555}\""),
        "{talk}"
    );
    assert_eq!(talk.matches("<mention ").count(), 2, "{talk}");
}

#[test]
fn authors_of_comments_that_went_point_to_nothing() {
    // Excel refuses a workbook with the author "tc={id}" of a comment that is
    // not there.
    for change in [
        json!({ "heseb": 1, "cells": { "S": { "E2": { "note": "a note now" } } } }),
        json!({ "heseb": 1, "remove": { "S": { "notes": "E2" } } }),
        much(),
    ] {
        let all = whole(&edit(&host(), &change));
        let talk: String = all
            .iter()
            .filter(|(n, _)| n.contains("threadedComment"))
            .map(|(_, t)| t.as_str())
            .collect();
        for (_, t) in all.iter().filter(|(n, _)| n.starts_with("xl/comments")) {
            for a in t.split("<author>tc=").skip(1) {
                let id = &a[..a.find('<').expect("an end")];
                assert!(talk.contains(id), "{id} is in no comment");
            }
        }
    }
}

#[test]
fn things_are_taken_out_by_name_and_by_place() {
    let full = edit(&host(), &much());
    let out = edit(
        &full,
        &json!({ "heseb": 1, "remove": { "S": {
            "charts": ["Second"], "images": true, "shapes": true, "notes": "E2", "links": ["E3"],
            "validations": "C1:C4", "conditional": "A1:B2", "sparklines": "F1"
        } } }),
    );
    let all = whole(&out);
    let s = sheet(&out, 0);
    assert_eq!(s["charts"].as_array().expect("charts").len(), 2);
    assert!(all.values().all(|t| !t.contains(">Second<")));
    assert!(
        s.get("images").is_none() && s.get("shapes").is_none(),
        "{s}"
    );
    assert_eq!(s["text_boxes"].as_array().expect("boxes").len(), 1);
    assert_eq!(s["notes"], json!(["E1"]));
    assert_eq!(s["links"], json!(["E6", "E7"]));
    assert_eq!(s["sparklines"], json!(["F2"]));
    let one = &all["xl/worksheets/sheet1.xml"];
    assert!(one.contains("sqref=\"C5:C9\""), "{one}");
    // The rule of A1:A9 is that of A3:A9 now, and compares A3, not A1.
    assert!(one.contains("<formula>A3=$B$1</formula>"), "{one}");
    // The other sheet is as it was.
    assert_eq!(
        all["xl/worksheets/sheet2.xml"],
        parts(&full)["xl/worksheets/sheet2.xml"]
    );
}

#[test]
fn nothing_is_left_of_what_is_taken_out() {
    let everything = json!({ "charts": true, "images": true, "text_boxes": true, "shapes": true, "notes": true,
        "links": true, "validations": true, "conditional": true, "sparklines": true });
    let out = edit(
        &edit(&host(), &much()),
        &json!({ "heseb": 1, "remove": { "S": everything, "Empty T": everything } }),
    );
    let all = whole(&out);
    for name in all.keys() {
        for gone in ["chart", "drawing", "media", "omments"] {
            assert!(!name.contains(gone), "{name}");
        }
    }
    for i in 1..=2 {
        let s = &all[&format!("xl/worksheets/sheet{i}.xml")];
        for gone in [
            "<drawing",
            "<legacyDrawing",
            "<hyperlink",
            "<dataValidation",
            "<conditionalFormatting",
            "x14:sparkline",
            "x14:conditional",
        ] {
            assert!(!s.contains(gone), "{gone}: {s}");
        }
    }
    // The words of the links stay.
    assert!(all["xl/worksheets/sheet1.xml"].contains("mail"));
}

#[test]
fn workbooks_written_otherwise_get_them_too() {
    // As some programs write it: the elements of the cells have a prefix.
    const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    let other = altered(&host(), |name, text| {
        if !(name.starts_with("xl/worksheets/sheet")
            || name.starts_with("xl/comments")
            || ["xl/styles.xml", "xl/workbook.xml", "xl/sharedStrings.xml"].contains(&name))
        {
            return text;
        }
        let mut out = String::new();
        let mut rest = text.as_str();
        while let Some(at) = rest.find('<') {
            let (before, tag) = rest.split_at(at);
            out.push_str(before);
            let lead = if tag.starts_with("</") { 2 } else { 1 };
            let end = tag.find(['>', ' ', '/']).filter(|e| *e > 1).unwrap_or(1);
            let end = if lead == 2 {
                tag.find('>').expect("an end")
            } else {
                end
            };
            let own = !tag.starts_with("<?") && !tag[..end].contains(':');
            out.push_str(&tag[..lead]);
            if own {
                out.push_str("x:");
            }
            rest = &tag[lead..];
        }
        out.push_str(rest);
        out.replace(&format!("xmlns=\"{MAIN}\""), &format!("xmlns:x=\"{MAIN}\""))
    });
    assert!(parts(&other)["xl/worksheets/sheet1.xml"].contains("<x:sheetData"));
    let (plain, prefixed) = (edit(&host(), &much()), edit(&other, &much()));
    whole(&prefixed);
    assert_eq!(sheet(&plain, 0), sheet(&prefixed, 0));
    assert_eq!(sheet(&plain, 1), sheet(&prefixed, 1));
}

#[test]
fn days_in_rules_count_as_the_workbook_counts() {
    let from1904 = altered(&host(), |name, text| {
        if name == "xl/workbook.xml" {
            text.replacen("<workbookPr", "<workbookPr date1904=\"1\"", 1)
        } else {
            text
        }
    });
    let change = json!({ "heseb": 1, "add": { "S": {
        "conditional": [{ "range": "A2:A4", "when": ">", "value": "2024-01-31", "bold": true }],
        "validations": [{ "range": "C20", "allow": "date", "min": "2024-01-01", "max": "2024-12-31" }]
    } } });
    for (host, days) in [
        (host(), [45322, 45292, 45657]),
        (from1904, [43860, 43830, 44195]),
    ] {
        let one = parts(&edit(&host, &change))["xl/worksheets/sheet1.xml"].clone();
        for day in days {
            assert!(one.contains(&format!(">{day}<")), "{day}: {one}");
        }
    }
}

#[test]
fn places_are_those_of_the_finished_sheet() {
    // Two rows come in above; the note is given for a cell of the file, the
    // chart and the rule for places of what comes out.
    let out = edit(
        &host(),
        &json!({ "heseb": 1,
            "rows": { "S": [{ "insert": 2, "before": 2 }] },
            "cells": { "S": { "A3": { "note": "of b" } } },
            "add": { "S": { "charts": [{ "type": "column", "data": "A1:B6", "at": "H30", "title": "New" }],
                            "conditional": [{ "range": "B4:B6", "when": ">", "value": 2, "bold": true }] } } }),
    );
    let s = sheet(&out, 0);
    assert_eq!(s["notes"], json!(["E1", "E4", "A5"]));
    let all = whole(&out);
    let new = all.values().find(|t| t.contains(">New<")).expect("it");
    assert!(new.contains("$B$2:$B$6"), "{new}");
    assert!(all["xl/worksheets/sheet1.xml"].contains("sqref=\"B4:B6\""));
}

#[test]
fn what_is_wrong_is_said_where_it_is() {
    let says = |change: Value, path: &str, words: &str| {
        let p = refused(&host(), &change);
        assert!(
            p.iter()
                .any(|p| p.path == path && p.to_string().contains(words)),
            "{p:?}"
        );
    };
    says(
        json!({ "heseb": 1, "add": { "Nope": { "charts": [] } } }),
        "/add/Nope",
        "no sheet",
    );
    says(
        json!({ "heseb": 1, "add": { "S": { "images": [{ "src": "other.png" }] } } }),
        "/add/S/images/0/src",
        "other.png",
    );
    says(
        json!({ "heseb": 1, "add": { "S": { "charts": [{ "type": "line", "data": "Nope!A1:B2" }] } } }),
        "/add/S/charts/0/data",
        "Nope",
    );
    says(
        json!({ "heseb": 1, "remove": { "S": { "charts": "Third" } } }),
        "/remove/S/charts/0",
        "Third",
    );
    says(
        json!({ "heseb": 1, "remove": { "S": { "notes": "here" } } }),
        "/remove/S/notes/0",
        "not a cell",
    );
    says(
        json!({ "heseb": 1, "cells": { "S": { "A1": { "note": "a", "comment": "b" } } } }),
        "/cells/S/A1",
        "a note and a comment",
    );
}

#[test]
fn damaged_hosts_never_crash() {
    let full = edit(&host(), &much());
    let all = parts(&full);
    let all_gone = json!({ "charts": true, "images": true, "text_boxes": true, "shapes": true, "notes": "A1:E2",
        "links": "E1:E6", "validations": "C2:C4", "conditional": "A2:B3", "sparklines": true });
    let remove = json!({ "heseb": 1, "remove": { "S": all_gone, "Empty T": all_gone } });
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let mut random = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n.max(1) as u64) as usize
    };
    let names: Vec<&String> = all
        .keys()
        .filter(|n| !n.contains("theme") && !n.contains("docProps") && !n.contains("media"))
        .collect();
    let rounds = std::env::var("ROUNDS").ok().and_then(|r| r.parse().ok());
    let mut done = 0;
    for round in 0..rounds.unwrap_or(300) {
        let name = names[random(names.len())];
        let mut text: Vec<char> = all[name].chars().collect();
        for _ in 0..=random(3) {
            let at = random(text.len());
            let len = random(40).min(text.len() - at);
            match random(5) {
                0 => drop(text.drain(at..at + len)),
                1 => {
                    let piece: Vec<char> = text[at..at + len].to_vec();
                    let to = random(text.len());
                    text.splice(to..to, piece);
                }
                2 => text[at] = ['<', '>', '"', '/', '0', '9', 'é', ' '][random(8)],
                3 => {
                    // A whole element less, or twice.
                    if let Some(from) = text[..at].iter().rposition(|c| *c == '<') {
                        let end = text[at..].iter().position(|c| *c == '>');
                        let end = end.map_or(text.len(), |e| at + e + 1);
                        let tag = text[from..end].to_vec();
                        if random(2) == 0 {
                            text.drain(from..end);
                        } else {
                            text.splice(from..from, tag);
                        }
                    }
                }
                _ => {
                    for c in text.iter_mut().skip(at).take(len) {
                        if c.is_ascii_digit() {
                            *c = '9';
                        }
                    }
                }
            }
        }
        let text: String = text.into_iter().collect();
        let bad = altered(&full, |n, t| if n == name { text.clone() } else { t });
        let change = if round % 2 == 0 {
            much()
        } else {
            remove.clone()
        };
        if try_edit(&bad, &change).is_ok() {
            done += 1;
        }
        let _ = heseb::edit::inspect(&bad, &Limits::default());
    }
    assert!(done > 20, "only {done} were changed");
}

#[test]
fn work_on_many_rules_is_bounded() {
    // A sheet with very many rules, notes and links, all of which are cut.
    let mut rules = String::new();
    let mut looks = String::new();
    for i in 0..20_000 {
        let places: Vec<String> = (0..20)
            .map(|k| format!("A{}:C{}", i * 40 + k * 2 + 1, i * 40 + k * 2 + 1))
            .collect();
        let places = places.join(" ");
        rules.push_str(&format!("<dataValidation type=\"custom\" sqref=\"{places}\"><formula1>A{}&gt;1</formula1></dataValidation>", i * 40 + 1));
        looks.push_str(&format!("<conditionalFormatting sqref=\"{places}\"><cfRule type=\"expression\" priority=\"{}\"><formula>A{}&gt;1</formula></cfRule></conditionalFormatting>", i + 1, i * 40 + 1));
    }
    let plain = heseb::render(
        &json!({ "heseb": 1, "sheets": [{ "name": "S", "rows": [["a", 1]] }] }).to_string(),
        &Limits::default(),
    )
    .expect("a workbook")
    .xlsx;
    let many = altered(&plain, |n, t| {
        if n == "xl/worksheets/sheet1.xml" {
            t.replacen(
                "</sheetData>",
                &format!(
                    "</sheetData>{looks}<dataValidations count=\"20000\">{rules}</dataValidations>"
                ),
                1,
            )
        } else {
            t
        }
    });
    let cells: Vec<String> = (0..5000).map(|i| format!("B{}", i * 150 + 1)).collect();
    let start = std::time::Instant::now();
    let out = try_edit(
        &many,
        &json!({ "heseb": 1, "remove": { "S": { "validations": cells, "conditional": cells } } }),
    );
    let took = start.elapsed();
    out.expect("a workbook");
    assert!(took.as_secs() < 30, "{took:?}");
    eprintln!("{took:?}");
    // Every rule against every place cannot be found quickly.
    let cells: Vec<String> = (0..6000).map(|i| format!("B1:B{}", 900_000 + i)).collect();
    let e = try_edit(
        &many,
        &json!({ "heseb": 1, "remove": { "S": { "validations": cells } } }),
    )
    .expect_err("too much");
    assert!(e.to_string().contains("too many rules"), "{e}");
}
