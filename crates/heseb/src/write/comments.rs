//! Comments with answers. Excel keeps them in parts of their own. Beside
//! them stands a note with the same text for programs that do not know them.

use std::collections::{BTreeMap, HashMap};

use crate::addr::CellRef;
use crate::book::relationships;
use crate::build::{MAX_NOTE, Plan, PlanComment, PlanSheet, Said};
use crate::package::{Package, rels_of};
use crate::xml::{Reader, Token, attr, escape_attr, escape_text, local};

const SPACE: &str = "http://schemas.microsoft.com/office/spreadsheetml/2018/threadedcomments";
const RELATION: &str = "http://schemas.microsoft.com/office/2017/10/relationships";

/// A number made of some words that others are unlikely to make. The same
/// words give the same number, so that the same workbook gives the same file.
fn id(words: &[&str]) -> String {
    let mut halves = [0xcbf2_9ce4_8422_2325_u64, 0x6c62_272e_07bb_0142];
    for half in &mut halves {
        for w in words {
            for b in w.bytes().chain([0xff]) {
                *half = (*half ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        // Words that differ in one letter give numbers that differ all over.
        *half = (*half ^ (*half >> 33)).wrapping_mul(0xff51_afd7_ed55_8ccd);
        *half = (*half ^ (*half >> 33)).wrapping_mul(0xc4ce_b9fe_1a85_ec53);
        *half ^= *half >> 33;
    }
    let [a, b] = halves;
    format!(
        "{{{:08X}-{:04X}-4{:03X}-{:04X}-{:012X}}}",
        a >> 32,
        (a >> 16) & 0xffff,
        a & 0xfff,
        0x8000 | ((b >> 48) & 0x3fff),
        b & 0xffff_ffff_ffff
    )
}

/// The number of a comment on a cell, or of an answer, counted from 1.
fn comment_id(sheet: usize, at: CellRef, answer: usize) -> String {
    id(&[
        "comment",
        &sheet.to_string(),
        &at.to_string(),
        &answer.to_string(),
    ])
}

fn person_id(name: &str) -> String {
    id(&["person", name])
}

/// The note beside a comment: its author, which says which comment it stands
/// for, and its text.
pub(super) fn note(sheet: usize, at: CellRef, c: &PlanComment) -> (String, String) {
    let mut text = String::from(
        "[Threaded comment]\n\nThis is a comment with answers, shown here as a note. A newer Excel shows the comment itself and drops what is changed in this note.\n\nComment:\n    ",
    );
    text.push_str(&c.said.text);
    for r in &c.replies {
        text.push_str("\nReply:\n    ");
        text.push_str(&r.text);
    }
    let mut left = MAX_NOTE;
    let end = text
        .char_indices()
        .find(|(_, c)| {
            let n = c.len_utf16();
            let full = n > left;
            left = left.saturating_sub(n);
            full
        })
        .map(|(i, _)| i);
    text.truncate(end.unwrap_or(text.len()));
    (format!("tc={}", comment_id(sheet, at, 0)), text)
}

fn comments(s: &PlanSheet) -> impl Iterator<Item = (CellRef, &PlanComment)> {
    s.cells.iter().filter_map(|((row, col), cell)| {
        let c = cell.extra.as_ref()?.comment.as_ref()?;
        Some((CellRef::new(*row, *col), c))
    })
}

pub(super) fn any(plan: &Plan) -> bool {
    plan.sheets.iter().any(|s| comments(s).next().is_some())
}

/// A part with a piece put in before its last closing tag.
pub(super) fn before_end(xml: &str, piece: &str) -> Result<String, String> {
    let at = xml.rfind("</").ok_or("a part of the file has no end")?;
    Ok(format!("{}{piece}{}", &xml[..at], &xml[at..]))
}

/// Adds a relationship from one part to another.
pub(super) fn relate(
    pkg: &mut Package<'_>,
    from: &str,
    id: &str,
    kind: &str,
    to: &str,
) -> Result<(), String> {
    let rels = rels_of(from);
    let piece = format!("<Relationship Id=\"{id}\" Type=\"{kind}\" Target=\"{to}\"/>");
    let xml = before_end(&pkg.read_text(&rels)?, &piece)?;
    pkg.write(&rels, xml.into_bytes());
    Ok(())
}

/// The notes beside the comments, each saying which comment it stands for.
fn linked(xml: &str, ids: &HashMap<String, String>) -> Result<String, String> {
    let bad = |e: crate::xml::XmlError| format!("the notes were written in an unknown form: {e}");
    let mut out = String::with_capacity(xml.len() + ids.len() * 80);
    let mut copied = 0;
    let mut found = 0;
    let mut r = Reader::new(xml);
    while let Some((t, span)) = r.next_token().map_err(bad)? {
        let Token::Start { name, attrs, .. } = t else {
            continue;
        };
        let more = match local(name) {
            "comments" => " xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\" mc:Ignorable=\"xr\" xmlns:xr=\"http://schemas.microsoft.com/office/spreadsheetml/2014/revision\"".to_owned(),
            "comment" => match attr(attrs, "ref").and_then(|at| ids.get(at.as_ref())) {
                Some(id) => {
                    found += 1;
                    format!(" shapeId=\"0\" xr:uid=\"{id}\"")
                }
                None => continue,
            },
            _ => continue,
        };
        out.push_str(&xml[copied..span.end - 1]);
        out.push_str(&more);
        copied = span.end - 1;
    }
    if found != ids.len() {
        return Err("the notes beside the comments were not all written".into());
    }
    out.push_str(&xml[copied..]);
    Ok(out)
}

/// The moment as the comments store it.
fn moment(n: f64) -> Option<String> {
    let (y, month, d, h, m, s) = crate::date::moment(n)?;
    Some(format!("{y:04}-{month:02}-{d:02}T{h:02}:{m:02}:{s:02}.00"))
}

/// Puts the comments of a plan into the file.
pub(super) fn put(plan: &Plan, pkg: &mut Package<'_>) -> Result<(), String> {
    let mut people: BTreeMap<&str, String> = BTreeMap::new();
    let mut types = String::new();
    let mut part = 0;
    for (i, s) in plan.sheets.iter().enumerate() {
        let mut body = String::new();
        let mut ids: HashMap<String, String> = HashMap::new();
        for (at, c) in comments(s) {
            let root = comment_id(i, at, 0);
            let mut put = |said: &'_ Said, n: usize| {
                let who = person_id(&said.author);
                let when = said
                    .date
                    .and_then(moment)
                    .map_or_else(String::new, |d| format!(" dT=\"{d}\""));
                let mut more = String::new();
                if n > 0 {
                    more = format!(" parentId=\"{root}\"");
                } else if c.resolved {
                    more.push_str(" done=\"1\"");
                }
                let mut named = String::new();
                for (k, m) in said.mentions.iter().enumerate() {
                    named.push_str(&format!(
                        "<mention mentionpersonId=\"{}\" mentionId=\"{}\" startIndex=\"{}\" length=\"{}\"/>",
                        person_id(&m.name),
                        id(&["mention", &i.to_string(), &at.to_string(), &n.to_string(), &k.to_string()]),
                        m.start,
                        m.length
                    ));
                }
                if !named.is_empty() {
                    named = format!("<mentions>{named}</mentions>");
                }
                body.push_str(&format!(
                    "<threadedComment ref=\"{at}\"{when} personId=\"{who}\" id=\"{}\"{more}><text>{}</text>{named}</threadedComment>",
                    comment_id(i, at, n),
                    escape_text(&said.text)
                ));
            };
            put(&c.said, 0);
            for (n, r) in c.replies.iter().enumerate() {
                put(r, n + 1);
            }
            for said in std::iter::once(&c.said).chain(&c.replies) {
                for name in
                    std::iter::once(&said.author).chain(said.mentions.iter().map(|m| &m.name))
                {
                    people.entry(name).or_insert_with(|| person_id(name));
                }
            }
            ids.insert(at.to_string(), root);
        }
        if ids.is_empty() {
            continue;
        }
        part += 1;
        let sheet = format!("xl/worksheets/sheet{}.xml", i + 1);
        let notes = relationships(pkg, &sheet)?
            .into_iter()
            .find(|(_, kind, _)| kind.ends_with("/comments"))
            .map(|(_, _, target)| target)
            .ok_or("the comments of a sheet were not written")?;
        let xml = linked(&pkg.read_text(&notes)?, &ids)?;
        pkg.write(&notes, xml.into_bytes());
        let name = format!("threadedComment{part}.xml");
        pkg.write(
            &format!("xl/threadedComments/{name}"),
            format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<ThreadedComments xmlns=\"{SPACE}\">{body}</ThreadedComments>").into_bytes(),
        );
        relate(
            pkg,
            &sheet,
            "rIdComments",
            &format!("{RELATION}/threadedComment"),
            &format!("../threadedComments/{name}"),
        )?;
        types.push_str(&format!("<Override PartName=\"/xl/threadedComments/{name}\" ContentType=\"application/vnd.ms-excel.threadedcomments+xml\"/>"));
    }
    let mut list = String::new();
    for (name, id) in &people {
        let name = escape_attr(name);
        list.push_str(&format!(
            "<person displayName=\"{name}\" id=\"{id}\" userId=\"{name}\" providerId=\"None\"/>"
        ));
    }
    pkg.write(
        "xl/persons/person.xml",
        format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<personList xmlns=\"{SPACE}\">{list}</personList>").into_bytes(),
    );
    relate(
        pkg,
        "xl/workbook.xml",
        "rIdPersons",
        &format!("{RELATION}/person"),
        "persons/person.xml",
    )?;
    types.push_str("<Override PartName=\"/xl/persons/person.xml\" ContentType=\"application/vnd.ms-excel.person+xml\"/>");
    let part = "[Content_Types].xml";
    let xml = before_end(&pkg.read_text(part)?, &types)?;
    pkg.write(part, xml.into_bytes());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_made_once() {
        let mut seen = std::collections::HashSet::new();
        for row in 0..20_000 {
            let new = comment_id(0, CellRef::new(row, 0), 0);
            assert_eq!(new.len(), 38);
            assert!(seen.insert(new));
        }
        assert_eq!(id(&["a", "b"]), id(&["a", "b"]));
        assert_ne!(id(&["a", "b"]), id(&["ab", ""]));
    }
}
