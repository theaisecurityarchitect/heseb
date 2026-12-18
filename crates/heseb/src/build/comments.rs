//! Comments on cells, with their answers.

use super::*;
use crate::model::Comment;

/// The most comments and answers of a workbook.
pub const MAX_COMMENTS: usize = 20_000;
/// The most answers to one comment.
const MAX_REPLIES: usize = 100;
/// The longest note the writer takes.
pub const MAX_NOTE: usize = MAX_CELL_TEXT - 54;

/// Something said by somebody.
#[derive(Debug, Clone, PartialEq)]
pub struct Said {
    /// The text.
    pub text: String,
    /// Who says it.
    pub author: String,
    /// When, if that is known.
    pub date: Option<f64>,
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

impl Builder<'_> {
    fn said(
        &mut self,
        text: &str,
        author: Option<&String>,
        date: Option<&String>,
        path: &str,
    ) -> Option<Said> {
        let text = self.clean(text, &format!("{path}/comment"))?;
        if text.trim().is_empty() {
            self.err(&format!("{path}/comment"), "the comment says nothing", None);
            return None;
        }
        let author = match author {
            Some(a) => {
                let name = a.trim();
                let bad = |c: char| {
                    c.is_control()
                        || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FFFE}' | '\u{FFFF}')
                };
                if name.is_empty() || utf16_len(name) > 255 || name.contains(bad) {
                    self.err(
                        &format!("{path}/author"),
                        "the name of an author has 1 to 255 characters on one line",
                        None,
                    );
                    return None;
                }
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
        Some(Said { text, author, date })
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
        let said = self.said(&c.comment, c.author.as_ref(), c.date.as_ref(), path)?;
        let mut replies = Vec::with_capacity(c.replies.len());
        for (i, r) in c.replies.iter().enumerate() {
            let path = format!("{path}/replies/{i}");
            replies.push(self.said(&r.comment, r.author.as_ref(), r.date.as_ref(), &path)?);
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
