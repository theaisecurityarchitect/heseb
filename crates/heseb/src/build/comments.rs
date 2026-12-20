//! Comments on cells, with their answers.

use super::*;
use crate::model::Comment;

/// The most comments and answers of a workbook.
pub const MAX_COMMENTS: usize = 20_000;
/// The most answers to one comment.
const MAX_REPLIES: usize = 100;
/// The most people one comment names, and the most places it names them in.
const MAX_MENTIONS: usize = 100;
/// The longest note the writer takes.
pub const MAX_NOTE: usize = MAX_CELL_TEXT - 54;

/// The most `@` looked at in a text that names people.
const MAX_SIGNS: usize = 1_000;

/// Something said by somebody.
#[derive(Debug, Clone, PartialEq)]
pub struct Said {
    /// The text.
    pub text: String,
    /// Who says it.
    pub author: String,
    /// When, if that is known.
    pub date: Option<f64>,
    /// The people the text names, in its order.
    pub mentions: Vec<Mention>,
}

/// A place where a text names somebody with `@`.
#[derive(Debug, Clone, PartialEq)]
pub struct Mention {
    /// Who is named.
    pub name: String,
    /// How many characters stand before the `@`, as Excel counts them.
    pub start: usize,
    /// How long the name is with its `@`.
    pub length: usize,
}

/// A checked comment.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanComment {
    /// What it says.
    pub said: Said,
    /// The answers, in their order.
    pub replies: Vec<Said>,
    /// Whether the matter is settled.
    pub resolved: bool,
}

/// The name of a person, if it can be one.
fn person(name: &str) -> Option<&str> {
    let name = name.trim();
    let bad = |c: char| {
        c.is_control()
            || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FFFE}' | '\u{FFFF}')
    };
    (!name.is_empty() && utf16_len(name) <= 255 && !name.contains(bad)).then_some(name)
}

impl Builder<'_> {
    /// Where a text names people: each `@` followed by one of the names. Of
    /// names that begin alike the longest counts.
    fn mentions(&mut self, text: &str, names: &[String], path: &str) -> Option<Vec<Mention>> {
        let path = format!("{path}/mentions");
        if names.len() > MAX_MENTIONS {
            let message = format!("a comment names up to {MAX_MENTIONS} people");
            self.err(&path, message, None);
            return None;
        }
        let mut people = Vec::with_capacity(names.len());
        for (i, name) in names.iter().enumerate() {
            let Some(name) = person(name.trim().trim_start_matches('@')) else {
                let message = "the name of a person has 1 to 255 characters on one line";
                self.err(&format!("{path}/{i}"), message, None);
                return None;
            };
            people.push((i, name, false));
        }
        people.sort_by_key(|p| std::cmp::Reverse(p.1.len()));
        let mut out = Vec::new();
        if people.is_empty() {
            return Some(out);
        }
        let (mut before, mut counted) = (0, 0);
        for (n, (at, _)) in text.match_indices('@').enumerate() {
            if n >= MAX_SIGNS {
                let message = format!("a comment that names people has up to {MAX_SIGNS} @");
                self.err(&path, message, None);
                return None;
            }
            if at < counted {
                continue;
            }
            before += utf16_len(&text[counted..at]);
            counted = at;
            let rest = &text[at + 1..];
            let hit = people.iter_mut().find(|p| {
                let after = rest.strip_prefix(p.1).map(|r| r.chars().next());
                after.is_some_and(|c| !c.is_some_and(char::is_alphanumeric))
            });
            let Some(hit) = hit else {
                continue;
            };
            hit.2 = true;
            if out.len() >= MAX_MENTIONS {
                let message = format!("a comment names people in up to {MAX_MENTIONS} places");
                self.err(&path, message, None);
                return None;
            }
            let length = 1 + utf16_len(hit.1);
            out.push(Mention {
                name: hit.1.to_owned(),
                start: before,
                length,
            });
            before += length;
            counted = at + 1 + hit.1.len();
        }
        if let Some((i, name, _)) = people.iter().filter(|p| !p.2).min_by_key(|p| p.0) {
            let message = format!("the text of the comment does not hold \"@{name}\"");
            let hint = "write the name in the text with @ before it, letter for letter";
            self.err(&format!("{path}/{i}"), message, Some(hint.into()));
            return None;
        }
        Some(out)
    }

    fn said(
        &mut self,
        text: &str,
        author: Option<&String>,
        date: Option<&String>,
        mentions: &[String],
        path: &str,
    ) -> Option<Said> {
        let text = self.clean(text, &format!("{path}/comment"))?;
        if text.trim().is_empty() {
            self.err(&format!("{path}/comment"), "the comment says nothing", None);
            return None;
        }
        let author = match author {
            Some(a) => {
                let Some(name) = person(a) else {
                    self.err(
                        &format!("{path}/author"),
                        "the name of an author has 1 to 255 characters on one line",
                        None,
                    );
                    return None;
                };
                name.to_owned()
            }
            None => {
                let first = self.wb.info.author.0.first().map(|a| a.trim());
                first
                    .filter(|a| !a.is_empty())
                    .unwrap_or("Author")
                    .to_owned()
            }
        };
        let date = match date.or(self.wb.info.date.as_ref()) {
            None => None,
            // A mistake in the date of the workbook is told there.
            Some(d) => match date::parse_iso(d).filter(|n| *n >= 1.0) {
                Some(n) => Some(n),
                None if date.is_none() => None,
                None => {
                    self.err(
                        &format!("{path}/date"),
                        format!("\"{d}\" is not a date"),
                        Some("write it as \"2026-01-31\" or \"2026-01-31T14:30:00Z\"".into()),
                    );
                    return None;
                }
            },
        };
        let mentions = self.mentions(&text, mentions, path)?;
        Some(Said {
            text,
            author,
            date,
            mentions,
        })
    }

    /// Checks a comment of a cell.
    pub(super) fn comment(&mut self, c: &Comment, path: &str) -> Option<PlanComment> {
        let c = &c.0;
        if c.replies.len() > MAX_REPLIES {
            self.err(
                &format!("{path}/replies"),
                format!("a comment has up to {MAX_REPLIES} answers"),
                None,
            );
            return None;
        }
        let said = self.said(
            &c.comment,
            c.author.as_ref(),
            c.date.as_ref(),
            &c.mentions,
            path,
        )?;
        let mut replies = Vec::with_capacity(c.replies.len());
        for (i, r) in c.replies.iter().enumerate() {
            let path = format!("{path}/replies/{i}");
            replies.push(self.said(
                &r.comment,
                r.author.as_ref(),
                r.date.as_ref(),
                &r.mentions,
                &path,
            )?);
        }
        Some(PlanComment {
            said,
            replies,
            resolved: c.resolved,
        })
    }

    /// Checks what no cell can tell by itself: how many comments there are,
    /// and whether one cell has a note as well.
    pub(super) fn all_comments(&mut self) {
        let mut count = 0;
        for si in 0..self.sheets.len() {
            let mut twice = None;
            for ((row, col), cell) in &self.sheets[si].cells {
                let Some(e) = &cell.extra else {
                    continue;
                };
                if let Some(c) = &e.comment {
                    count += 1 + c.replies.len();
                    if e.note.is_some() && twice.is_none() {
                        twice = Some(CellRef::new(*row, *col));
                    }
                }
            }
            if let Some(at) = twice {
                self.err(
                    &format!("/sheets/{si}"),
                    format!("the cell {at} has a note and a comment; Excel shows one of them"),
                    Some("write the note as a comment, or the other way round".into()),
                );
            }
            if count > MAX_COMMENTS {
                self.err(
                    &format!("/sheets/{si}"),
                    format!("a workbook has up to {MAX_COMMENTS} comments and answers"),
                    None,
                );
                return;
            }
        }
    }
}
