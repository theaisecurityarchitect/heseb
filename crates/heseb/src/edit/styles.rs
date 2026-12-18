//! Looks for dates in an existing workbook.
//!
//! A date is a number that its cell shows as a date. A cell that gets a
//! date and does not show dates yet needs another look: the one it has,
//! with a date format. Such looks are added at the end of the list of the
//! workbook, so every index that is already in use keeps its meaning.

use std::collections::HashMap;

use super::DateKind;
use super::patch::set_attributes;
use crate::book::Book;
use crate::numfmt::{is_date_format, is_time_format};
use crate::xml::{Reader, Token, attr, local};

/// The most looks a workbook holds, as Excel counts.
const MAX_XFS: usize = 65_430;

/// The list of looks of a workbook, read once.
struct Read {
    text: String,
    /// Every `<xf>` of `<cellXfs>`: its bytes.
    xfs: Vec<(usize, usize)>,
    /// Where new looks go: right before `</cellXfs>`.
    insert: usize,
    /// The start tag of `<cellXfs>`.
    tag: (usize, usize),
    /// The format codes the workbook defines itself.
    codes: HashMap<u32, String>,
    /// The prefix of the elements, usually none.
    prefix: String,
}

/// The looks added to a workbook.
pub(crate) struct StyleBook {
    read: Option<Option<Read>>,
    made: HashMap<(Option<u32>, DateKind), u32>,
    added: Vec<String>,
    /// Whether a date found no list of looks to join.
    pub(crate) plain: bool,
}

/// The format Excel has built in for a kind of date. These follow the
/// language of the reader's Excel.
const fn built_in(kind: DateKind) -> u32 {
    match kind {
        DateKind::Date => 14,
        DateKind::Time => 20,
        DateKind::TimeSeconds => 21,
        DateKind::DateTime => 22,
        DateKind::Duration => 46,
    }
}

/// Whether a built-in format shows dates or times.
const fn built_in_is_date(id: u32) -> bool {
    matches!(id, 14..=22 | 27..=36 | 45..=47 | 50..=58)
}

/// Whether a built-in format shows times without a date.
const fn built_in_is_time(id: u32) -> bool {
    matches!(id, 18..=21 | 32..=35 | 45..=47)
}

/// What a look shows numbers as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shows {
    /// Numbers, or whatever else.
    Numbers,
    /// Dates, with or without a time.
    Dates,
    /// Times without a date.
    Times,
}

fn read(book: &mut Book<'_>) -> Result<Option<Read>, String> {
    let Some(part) = book.styles_part.clone() else {
        return Ok(None);
    };
    let text = book.pkg.read_text(&part)?;
    let bad = |e: crate::xml::XmlError| format!("the part {part} cannot be read: {e}");
    let mut xfs = Vec::new();
    let mut codes = HashMap::new();
    let mut insert = None;
    let mut tag = None;
    let mut prefix = String::new();
    let mut in_xfs = false;
    {
        let mut r = Reader::new(&text);
        while let Some((t, span)) = r.next_token().map_err(bad)? {
            match t {
                Token::Start { name, attrs, empty } => {
                    let depth = r.depth() - usize::from(!empty);
                    match (depth, local(name)) {
                        (1, "cellXfs") if !empty && tag.is_none() => {
                            in_xfs = true;
                            tag = Some((span.start, span.end));
                            prefix = name
                                .rsplit_once(':')
                                .map_or_else(String::new, |(p, _)| format!("{p}:"));
                        }
                        (2, "xf") if in_xfs => {
                            let end = if empty {
                                span.end
                            } else {
                                r.skip_element().map_err(bad)?.1
                            };
                            if xfs.len() >= MAX_XFS {
                                return Err(format!("the part {part} lists too many looks"));
                            }
                            xfs.push((span.start, end));
                        }
                        (2, "numFmt") => {
                            let id = attr(attrs, "numFmtId").and_then(|v| v.trim().parse().ok());
                            if let (Some(id), Some(code)) = (id, attr(attrs, "formatCode")) {
                                if codes.len() < 100_000 {
                                    codes.insert(id, code.into_owned());
                                }
                            }
                        }
                        _ => {}
                    }
                }
                Token::End { name } => {
                    if in_xfs && r.depth() == 1 && local(name) == "cellXfs" {
                        in_xfs = false;
                        insert = Some(span.start);
                    }
                }
                _ => {}
            }
        }
    }
    let (Some(insert), Some(tag)) = (insert, tag) else {
        return Ok(None);
    };
    Ok(Some(Read {
        text,
        xfs,
        insert,
        tag,
        codes,
        prefix,
    }))
}

impl Read {
    /// What the look with an index shows numbers as.
    fn shows(&self, look: u32) -> Shows {
        let Some(span) = self.xfs.get(look as usize) else {
            return Shows::Numbers;
        };
        // The start tag of the look, and the format it names.
        let mut r = Reader::new(&self.text[span.0..span.1]);
        let Ok(Some((Token::Start { attrs, .. }, _))) = r.next_token() else {
            return Shows::Numbers;
        };
        let id = attr(attrs, "numFmtId")
            .and_then(|v| v.trim().parse::<u32>().ok())
            .unwrap_or(0);
        let (time, date) = match self.codes.get(&id) {
            Some(code) => (is_time_format(code), is_date_format(code)),
            None => (built_in_is_time(id), built_in_is_date(id)),
        };
        match (time, date) {
            (true, _) => Shows::Times,
            (_, true) => Shows::Dates,
            _ => Shows::Numbers,
        }
    }
}

impl StyleBook {
    pub(crate) fn new() -> Self {
        Self {
            read: None,
            made: HashMap::new(),
            added: Vec::new(),
            plain: false,
        }
    }

    /// What a look shows numbers as.
    pub(crate) fn shows(
        &mut self,
        book: &mut Book<'_>,
        look: Option<u32>,
    ) -> Result<Shows, String> {
        if self.read.is_none() {
            self.read = Some(read(book)?);
        }
        let Some(Some(styles)) = self.read.as_ref() else {
            return Ok(Shows::Numbers);
        };
        Ok(styles.shows(look.unwrap_or(0)))
    }

    /// The look for a cell that gets a date: `None` if the look it has
    /// already shows dates, else the index of a look that does.
    pub(crate) fn date_style(
        &mut self,
        book: &mut Book<'_>,
        old: Option<u32>,
        kind: DateKind,
    ) -> Result<Option<u32>, String> {
        if let Some(i) = self.made.get(&(old, kind)) {
            return Ok(Some(*i));
        }
        if self.read.is_none() {
            self.read = Some(read(book)?);
        }
        let Some(Some(styles)) = self.read.as_ref() else {
            self.plain = true;
            return Ok(None);
        };
        let base = styles
            .xfs
            .get(old.unwrap_or(0) as usize)
            .map(|s| &styles.text[s.0..s.1]);
        if styles.shows(old.unwrap_or(0)) != Shows::Numbers {
            return Ok(None);
        }
        let id = built_in(kind).to_string();
        let set = [("numFmtId", id.as_str()), ("applyNumberFormat", "1")];
        let made = match base {
            Some(base) => set_attributes(base, 0, "xf", &set).ok().flatten(),
            None => None,
        };
        let xml = made.unwrap_or_else(|| {
            format!(
                "<{p}xf numFmtId=\"{id}\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\"/>",
                p = styles.prefix
            )
        });
        let index = styles.xfs.len() + self.added.len();
        if index >= MAX_XFS {
            return Err("the workbook has no room for another look".into());
        }
        self.added.push(xml);
        self.made.insert((old, kind), index as u32);
        Ok(Some(index as u32))
    }

    /// Writes the added looks into the workbook.
    pub(crate) fn finish(self, book: &mut Book<'_>) -> Result<(), String> {
        let (Some(Some(styles)), Some(part)) = (self.read, book.styles_part.clone()) else {
            return Ok(());
        };
        if self.added.is_empty() {
            return Ok(());
        }
        let count = (styles.xfs.len() + self.added.len()).to_string();
        let tag = &styles.text[styles.tag.0..styles.tag.1];
        let new_tag = set_attributes(tag, 0, "cellXfs", &[("count", count.as_str())])
            .ok()
            .flatten()
            .unwrap_or_else(|| tag.to_owned());
        let mut out = String::with_capacity(styles.text.len() + 256);
        out.push_str(&styles.text[..styles.tag.0]);
        out.push_str(&new_tag);
        out.push_str(&styles.text[styles.tag.1..styles.insert]);
        for xf in &self.added {
            out.push_str(xf);
        }
        out.push_str(&styles.text[styles.insert..]);
        book.pkg.write(&part, out.into_bytes());
        Ok(())
    }
}
