//! Data filled into the texts a workbook has: its cells, its headers and
//! footers, its text boxes and the titles of its charts.

use std::borrow::Cow;
use std::collections::HashSet;
use std::ops::Range as Span;
use std::sync::Arc;

use medu_template::{Filler, Insertion, Problem as Wrong, placeholders};
use serde_json::Value as Json;

use super::grow::Growth;
use super::patch::{self, Change, cell_text};
use super::repeat::Added;
use super::styles::{Shows, StyleBook};
use super::{Body, Key, MAX_TEXT, MAX_WORK, SetOp, Work, esc, utf16_len};
use crate::addr::CellRef;
use crate::book::{CellIx, CellKind, SharedString, SheetIndex, relationships, unescape_x};
use crate::date;
use crate::filling;
use crate::formula::Value;
use crate::xml::{Reader, Token, XmlError, attr, escape_text, local, unescape};

/// The longest header or footer, with its codes.
const MAX_HEADER: usize = 255;

/// The most bytes of drawings and charts that are searched.
const MAX_PARTS: usize = 256 << 20;

/// A piece of a text that has a look of its own.
struct Piece {
    /// Where its `<t>` element stands.
    at: Span<usize>,
    /// The name of that element, with its prefix.
    name: String,
    /// What opens the run around it, up to the `<t>`.
    open: Span<usize>,
    text: String,
}

/// What is gathered while cells are filled.
pub(super) struct Filled {
    /// The part of the shared texts, if the workbook has some.
    strings: String,
    added: Added,
    /// Cells that have lost the looks of parts of their text.
    plainer: Vec<Key>,
}

impl Filled {
    pub(super) fn new(w: &mut Work<'_, '_>) -> Result<Self, String> {
        let strings = match w.book.strings_part.clone() {
            Some(part) => w.book.pkg.read_text(&part)?,
            None => String::new(),
        };
        Ok(Self {
            strings,
            added: Added::new(),
            plainer: Vec::new(),
        })
    }
}

/// A text to fill in a cell.
pub(super) struct Found {
    pub key: Key,
    style: Option<u32>,
    text: Arc<str>,
    /// Where it stands among the shared texts; `None` if in the cell.
    shared: Option<usize>,
}

/// Names that hold for one text, such as the entry of a repeated row.
pub(super) type Names<'n> = &'n [(&'n str, &'n Json)];

/// Fills a text as a part of a longer one: whatever comes is made a text.
fn in_text(
    filler: &mut Filler,
    text: &str,
    path: &str,
    names: Names<'_>,
) -> Result<String, Vec<Wrong>> {
    // With another character beside it, a placeholder is not the whole text.
    let filled = filler.text_with(&format!("x{text}"), path, names)?;
    Ok(filled
        .as_str()
        .and_then(|s| s.strip_prefix('x'))
        .unwrap_or_default()
        .to_owned())
}

/// Fills a text that is cut into pieces. A placeholder takes the look of the
/// piece it begins in, also where it is spread over several. `None` if the
/// pieces do not add up to what the text as a whole gives.
fn in_pieces(
    filler: &mut Filler,
    pieces: &[Piece],
    path: &str,
    names: Names<'_>,
) -> Result<Option<Vec<String>>, Vec<Wrong>> {
    let whole: String = pieces.iter().map(|p| p.text.as_str()).collect();
    let mut left: Vec<Span<usize>> = placeholders(&whole).into_iter().map(|p| p.range).collect();
    left.reverse();
    let mut out = Vec::with_capacity(pieces.len());
    let (mut start, mut done) = (0usize, 0usize);
    for p in pieces {
        let end = start + p.text.len();
        let mut own = String::new();
        done = done.max(start);
        while let Some(at) = left.last().filter(|at| at.start < end).cloned() {
            left.pop();
            own.push_str(&whole[done..at.end]);
            done = at.end;
        }
        if done < end {
            own.push_str(&whole[done..end]);
            done = end;
        }
        out.push(if own.contains("{{") {
            in_text(filler, &own, path, names)?
        } else {
            own
        });
        start = end;
    }
    let all = in_text(filler, &whole, path, names)?;
    Ok((out.concat() == all).then_some(out))
}

/// The pieces of a shared text or of one written into a cell, if it has
/// pieces: the prefix of its elements, what stands in it, what to leave out
/// and the pieces.
struct Rich {
    prefix: String,
    inner: Span<usize>,
    drop: Vec<Span<usize>>,
    pieces: Vec<Piece>,
}

fn rich(xml: &str) -> Result<Option<Rich>, XmlError> {
    let mut r = Reader::new(xml);
    let prefix = loop {
        match r.next_token()? {
            Some((Token::Start { name, empty, .. }, _)) if matches!(local(name), "si" | "is") => {
                if empty {
                    return Ok(None);
                }
                break name[..name.len() - local(name).len()].to_owned();
            }
            Some(_) => {}
            None => return Ok(None),
        }
    };
    let (depth, start) = (r.depth(), r.position());
    let (mut runs, mut open) = (false, start);
    let (mut pieces, mut drop) = (Vec::new(), Vec::new());
    loop {
        let Some((t, span)) = r.next_token()? else {
            return Ok(None);
        };
        match t {
            Token::Start { name, empty, .. } => match local(name) {
                "r" => {
                    runs = true;
                    open = span.start;
                }
                "rPh" | "phoneticPr" => {
                    let end = if empty { span.end } else { r.skip_element()?.1 };
                    drop.push(span.start..end);
                }
                "t" if !empty => {
                    let name = name.to_owned();
                    let text = unescape_x(&r.text()?);
                    pieces.push(Piece {
                        at: span.start..r.position(),
                        name,
                        open: open..span.start,
                        text,
                    });
                }
                _ => {}
            },
            Token::End { .. } if r.depth() < depth => {
                return Ok(runs.then_some(Rich {
                    prefix,
                    inner: start..span.start,
                    drop,
                    pieces,
                }));
            }
            _ => {}
        }
    }
}

/// The text of a rich text with its pieces filled.
fn rich_again(xml: &str, rich: &Rich, filled: &[String]) -> String {
    let mut new: Vec<(Span<usize>, String)> = rich
        .pieces
        .iter()
        .zip(filled)
        .map(|(p, t)| {
            let text = cell_text(&lines(t));
            let name = &p.name;
            (
                p.at.clone(),
                format!("<{name} xml:space=\"preserve\">{text}</{name}>"),
            )
        })
        .chain(rich.drop.iter().map(|d| (d.clone(), String::new())))
        .collect();
    new.sort_by_key(|(at, _)| at.start);
    replace(xml, rich.inner.clone(), &new)
}

/// A part of a text with some places written anew, in rising order.
fn replace(xml: &str, all: Span<usize>, new: &[(Span<usize>, String)]) -> String {
    let mut out = String::with_capacity(all.len());
    let mut copied = all.start;
    for (at, text) in new {
        out.push_str(&xml[copied..at.start]);
        out.push_str(text);
        copied = at.end;
    }
    out.push_str(&xml[copied..all.end]);
    out
}

/// A text with the line breaks a cell has.
fn lines(t: &str) -> Cow<'_, str> {
    if t.contains('\r') {
        t.replace("\r\n", "\n").replace('\r', "\n").into()
    } else {
        t.into()
    }
}

/// The paragraphs of a drawing or a chart, each as its pieces.
fn paragraphs(xml: &str) -> Result<Vec<Vec<Piece>>, XmlError> {
    let mut r = Reader::new(xml);
    let mut out = Vec::new();
    let mut now: Vec<Piece> = Vec::new();
    let mut run: Option<(usize, usize)> = None;
    while let Some((t, span)) = r.next_token()? {
        match t {
            Token::Start { name, empty, .. } => match local(name) {
                "p" | "br" | "fld" => out.push(std::mem::take(&mut now)),
                "r" if !empty => run = Some((span.start, r.depth())),
                "t" if !empty => {
                    if let Some((start, _)) = run.filter(|(_, depth)| r.depth() == depth + 1) {
                        let name = name.to_owned();
                        let text = r.text()?;
                        now.push(Piece {
                            at: span.start..r.position(),
                            name,
                            open: start..span.start,
                            text,
                        });
                    }
                }
                _ => {}
            },
            Token::End { .. } => {
                if run.is_some_and(|(_, depth)| r.depth() < depth) {
                    run = None;
                }
            }
            _ => {}
        }
    }
    out.push(now);
    out.retain(|p| p.iter().any(|p| p.text.contains('{')));
    Ok(out)
}

/// A drawing or a chart with its texts filled; `None` if none asks for it.
fn filled_part(
    filler: &mut Filler,
    xml: &str,
    path: &str,
    wrong: &mut Vec<Wrong>,
) -> Result<Option<(String, usize)>, XmlError> {
    let mut new: Vec<(Span<usize>, String)> = Vec::new();
    let mut count = 0usize;
    for pieces in paragraphs(xml)? {
        let whole: String = pieces.iter().map(|p| p.text.as_str()).collect();
        if !whole.contains("{{") {
            continue;
        }
        let filled = match in_pieces(filler, &pieces, path, &[]) {
            Ok(Some(f)) => f,
            Ok(None) => match in_text(filler, &whole, path, &[]) {
                // All of it in the look of the first piece.
                Ok(t) => std::iter::once(t)
                    .chain(std::iter::repeat_n(String::new(), pieces.len() - 1))
                    .collect(),
                Err(e) => {
                    wrong.extend(e);
                    continue;
                }
            },
            Err(e) => {
                wrong.extend(e);
                continue;
            }
        };
        count += 1;
        for (p, t) in pieces.iter().zip(filled) {
            if t == p.text {
                continue;
            }
            let name = &p.name;
            let prefix = &name[..name.len() - local(name).len()];
            // A line break is an element of its own between two runs.
            let next = format!(
                "</{name}></{prefix}r><{prefix}br/>{}<{name}>",
                &xml[p.open.clone()]
            );
            let t = lines(&t);
            let t: Vec<Cow<'_, str>> = t.split('\n').map(plain).collect();
            new.push((p.at.clone(), format!("<{name}>{}</{name}>", t.join(&next))));
        }
    }
    Ok((count > 0).then(|| (replace(xml, 0..xml.len(), &new), count)))
}

/// A text without the characters XML cannot hold, escaped.
fn plain(t: &str) -> Cow<'_, str> {
    let odd = |c: char| (c < ' ' && c != '\t') || matches!(c, '\u{fffe}' | '\u{ffff}');
    if t.contains(odd) {
        escape_text(&t.replace(odd, " ")).into_owned().into()
    } else {
        escape_text(t)
    }
}

/// Fills a header or a footer, in which `&` begins a code.
fn header(filler: &mut Filler, text: &str, path: &str) -> Result<String, Vec<Wrong>> {
    // As Excel reads it. It is written so again as a whole, so that no code
    // comes about where a text of the data meets another or the template.
    let mut text = unescape_x(text);
    for p in placeholders(&text).into_iter().rev() {
        // A number right after a size would be read as a part of it.
        let before = &text[..p.range.start];
        let size = before.trim_end_matches(|c: char| c.is_ascii_digit());
        let sized = size.len() < before.len() && size.ends_with('&');
        // So would a sign and a number after a page number.
        let paged = before.ends_with("&P") || before.ends_with("&p");
        let open = before.len() - before.trim_end_matches('&').len();
        if open % 2 == 1 {
            // One that stands alone is no code, and must not become one.
            text.insert(p.range.start, '&');
        } else if sized || paged {
            text.insert(p.range.start, ' ');
        }
    }
    let guard = |at: &Insertion<'_>| -> Result<Cow<'static, str>, String> {
        let clean = |c: char| c < ' ' && c != '\n';
        let t = lines(at.text).replace(clean, " ").replace('&', "&&");
        Ok(t.into())
    };
    let filled = filler.text_guarded(&format!("x{text}"), path, &[], &|at| guard(at))?;
    let filled = filled
        .as_str()
        .and_then(|s| s.strip_prefix('x'))
        .unwrap_or_default();
    if utf16_len(filled) > MAX_HEADER {
        return Err(vec![Wrong {
            path: path.to_owned(),
            message: format!(
                "filled, the header or footer has {} characters with its codes; it holds {MAX_HEADER}",
                utf16_len(filled)
            ),
            hint: None,
        }]);
    }
    Ok(patch::coded(filled).into_owned())
}

impl Work<'_, '_> {
    pub(super) fn wrong(&mut self, all: Vec<Wrong>) {
        for p in filling::problems(all) {
            self.err(&p.path, p.message, p.hint);
        }
    }

    /// Fills the placeholders in the texts of the workbook. Cells that are
    /// given new content are left out. Gives how many texts were filled that
    /// do not stand in cells.
    pub(super) fn fill_texts(
        &mut self,
        filler: &mut Filler,
        growths: &[Growth],
        styles: &mut StyleBook,
    ) -> Result<usize, String> {
        let cells = self.fill_cells(filler, growths, styles)?;
        let mut others = 0usize;
        let mut notes = 0usize;
        let mut seen: HashSet<String> = HashSet::new();
        let mut bytes = 0usize;
        for si in 0..self.sheets.len() {
            if self.problems.len() >= 100 {
                return Ok(0);
            }
            let path = format!("/fill/{}", esc(&self.book.sheets[si].name));
            others += self.fill_headers(filler, si, &path)?;
            others += self.fill_parts(filler, si, &path, &mut seen, &mut bytes, &mut notes)?;
        }
        if notes > 0 {
            self.warn(
                "/fill",
                format!("{notes} part(s) with notes or diagrams hold placeholders, which are not filled there"),
                Some("move them into cells, text boxes, headers or the titles of charts".into()),
            );
        }
        if cells + others == 0 && self.problems.is_empty() {
            self.warn(
                "/fill",
                "no text of the workbook holds a placeholder to fill",
                Some("a placeholder is written as {{customer.name}}".into()),
            );
        }
        Ok(others)
    }

    /// Whether the text of a cell holds placeholders.
    pub(super) fn asks(&self, sheet: &SheetIndex, c: &CellIx) -> bool {
        self.found(0, sheet, c).is_some()
    }

    /// The text of a cell of the file, if it holds placeholders.
    pub(super) fn found(&self, si: usize, sheet: &SheetIndex, c: &CellIx) -> Option<Found> {
        if c.formula.is_some() {
            return None;
        }
        let (text, shared): (Arc<str>, _) = match c.kind {
            CellKind::Shared => {
                let i = sheet.slice(c.value?).trim().parse::<usize>().ok()?;
                let text = &self.book.strings.get(i)?.text;
                (
                    Arc::from(text.contains("{{").then_some(text.as_str())?),
                    Some(i),
                )
            }
            CellKind::Inline | CellKind::Str => match self.cached(sheet, c) {
                Value::Text(t) if t.contains("{{") => (Arc::from(&*t), None),
                _ => return None,
            },
            _ => return None,
        };
        Some(Found {
            key: (si, c.row, c.col),
            style: c.style,
            text,
            shared,
        })
    }

    /// The cells with placeholders, and how many formulas hold some.
    fn cells_to_fill(&self, growths: &[Growth]) -> Result<(Vec<Found>, Vec<Key>), String> {
        let (mut found, mut formulas) = (Vec::new(), Vec::new());
        let mut work = self.work;
        for (si, sheet) in self.sheets.iter().enumerate() {
            let Some(sheet) = sheet else {
                continue;
            };
            for c in &sheet.cells {
                let key = (si, c.row, c.col);
                if let Some(f) = &c.formula {
                    if f.text.contains("{{") && !self.ops.contains_key(&key) {
                        formulas.push(key);
                    }
                    continue;
                }
                let Some(one) = self.found(si, sheet, c) else {
                    continue;
                };
                let at = CellRef::new(c.row, c.col);
                let looks = sheet.merges.len() + self.wide.len() + growths.len();
                work = work.saturating_add(looks as u64);
                if work > MAX_WORK {
                    return Err(
                        "the workbook has too many placeholders for its merged cells".into(),
                    );
                }
                // The inner cells of merged ranges show nothing.
                if self.ops.contains_key(&key)
                    || self.members.contains_key(&key)
                    || self.wide.iter().any(|w| w.0 == si && w.1.contains(at))
                    || growths.iter().any(|g| g.claims(si, c.row, c.col))
                    || sheet
                        .merges
                        .iter()
                        .any(|m| m.contains(at) && m.first() != at)
                {
                    continue;
                }
                found.push(one);
            }
        }
        Ok((found, formulas))
    }

    fn fill_cells(
        &mut self,
        filler: &mut Filler,
        growths: &[Growth],
        styles: &mut StyleBook,
    ) -> Result<usize, String> {
        let (found, formulas) = self.cells_to_fill(growths)?;
        self.tell_braces(&formulas, "/fill");
        let labels = self.fill_labels(Some(filler), growths)?;
        let count = found.len();
        if count == 0 {
            return Ok(labels);
        }
        let mut filled = Filled::new(self)?;
        for f in found {
            if self.problems.len() >= 100 {
                return Ok(count);
            }
            let (si, row, col) = f.key;
            // Places are those of the file as it was handed in.
            let was = self.inserted.as_ref().map_or(row, |i| i.before(si, row));
            let path = format!(
                "/fill/{}/{}",
                esc(&self.book.sheets[si].name),
                CellRef::new(was, col)
            );
            self.fill_cell(filler, &[], &f, f.key, &path, &mut filled, styles)?;
        }
        self.finish_filled(filled)?;
        Ok(count)
    }

    /// Says which formulas hold what looks like a placeholder.
    pub(super) fn tell_braces(&mut self, formulas: &[Key], path: &str) {
        let Some(first) = formulas.first() else {
            return;
        };
        self.warn(
            path,
            format!(
                "{} formula(s) hold two braces, such as that in {}; placeholders in formulas are not filled",
                formulas.len(),
                self.place(*first)
            ),
            Some("put the placeholder into a cell of its own and let the formula read it".into()),
        );
    }

    /// Fills the texts in totals rows where the tables say them once more.
    /// Gives how many.
    /// Without a filler only those change whose cells are given something.
    pub(super) fn fill_labels(
        &mut self,
        mut filler: Option<&mut Filler>,
        growths: &[Growth],
    ) -> Result<usize, String> {
        let mut count = 0usize;
        for ti in 0..self.book.tables.len() {
            let t = &self.book.tables[ti];
            let part = t.part.clone();
            let path = format!("/fill/{}", esc(&t.name));
            // A table whose totals row was switched off keeps its labels; its
            // last row is data then.
            let mut rows: Vec<u32> = t.totals.then_some(t.range.r2).into_iter().collect();
            rows.extend(
                growths
                    .iter()
                    .filter(|g| t.totals && g.table == ti && !g.repeats)
                    .map(Growth::bottom),
            );
            let set = rows.iter().any(|r| {
                let cells = (t.sheet, *r, t.range.c1)..=(t.sheet, *r, t.range.c2);
                self.ops.range(cells).next().is_some()
            });
            if filler.is_none() && !set {
                continue;
            }
            let text = self.book.pkg.read_text(&part)?;
            let t = &self.book.tables[ti];
            if !text.contains("totalsRowLabel") || !set && !text.contains("{{") {
                continue;
            }
            let mut col = t.range.c1;
            let out = patch::map_elements(&text, &mut |at| {
                if at.name != "tableColumn" {
                    return Change::default();
                }
                let here = col;
                col += 1;
                let Some(label) = attr(at.attrs, "totalsRowLabel") else {
                    return Change::default();
                };
                let open = label.contains("{{") && filler.is_some();
                count += usize::from(open);
                let write = |t: &str| {
                    Change::attr(
                        "totalsRowLabel",
                        patch::coded(&lines(t)).replace('\n', "_x000a_"),
                    )
                };
                // A cell that is given something else says that.
                let given = rows.iter().find_map(|r| self.ops.get(&(t.sheet, *r, here)));
                if let Some(op) = given {
                    return match &op.body {
                        Body::Value(Value::Text(t)) => write(t),
                        _ => write(""),
                    };
                }
                let Some(filler) = filler.as_deref_mut().filter(|_| open) else {
                    return Change::default();
                };
                // What is wrong with it is said of the cell that shows it.
                match in_text(filler, &unescape_x(&label), &path, &[]) {
                    Ok(new) if utf16_len(&new) <= crate::formula::functions::MAX_TEXT => {
                        write(&new)
                    }
                    _ => Change::default(),
                }
            })
            .map_err(|e| format!("the part {part} cannot be read: {e}"))?;
            if let Some(out) = out {
                self.book.pkg.write(&part, out.into_bytes());
            }
        }
        Ok(count)
    }

    /// Writes the texts that have joined the shared ones, and says what was
    /// lost.
    pub(super) fn finish_filled(&mut self, filled: Filled) -> Result<(), String> {
        self.share(&filled.strings, filled.added)?;
        if let Some(first) = filled.plainer.first() {
            self.warn(
                "/fill",
                format!(
                    "{} cell(s) had looks for parts of their text, which could not be kept, such as {}",
                    filled.plainer.len(),
                    self.place(*first)
                ),
                None,
            );
        }
        Ok(())
    }

    /// Fills the text of one cell and puts it into that cell or another.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn fill_cell(
        &mut self,
        filler: &mut Filler,
        names: Names<'_>,
        f: &Found,
        to: Key,
        path: &str,
        filled: &mut Filled,
        styles: &mut StyleBook,
    ) -> Result<(), String> {
        let offset = if self.book.date1904 { 1462.0 } else { 0.0 };
        let value = match filler.text_with(&f.text, path, names) {
            Ok(v) => v,
            Err(e) => {
                self.wrong(e);
                return Ok(());
            }
        };
        let body = match value {
            Json::Null => Body::Blank,
            Json::Bool(b) => Body::Value(Value::Bool(b)),
            Json::Number(n) => match n.as_f64().filter(|n| n.is_finite()) {
                Some(n) => Body::Value(Value::Num(n)),
                None => {
                    self.err(path, "the number is too large for a cell", None);
                    return Ok(());
                }
            },
            Json::String(s) => {
                let s = lines(&s);
                if utf16_len(&s) > MAX_TEXT {
                    let message = format!(
                        "filled, the text has {} characters; a cell holds {MAX_TEXT}",
                        utf16_len(&s)
                    );
                    self.err(path, message, None);
                    return Ok(());
                }
                // In a cell that shows dates a text that is a date is one.
                let n = match styles.shows(&mut self.book, f.style)? {
                    Shows::Dates if date::parse_time(&s).is_none() => {
                        date::parse_iso(&s).map(|n| n - offset)
                    }
                    Shows::Times if s.contains(':') => {
                        date::parse_time(&s).or_else(|| date::parse_duration(&s))
                    }
                    _ => None,
                };
                match n {
                    Some(n) => Body::Value(Value::Num(n)),
                    None => {
                        let xml = match f.shared {
                            Some(i) => {
                                let span = self.book.strings[i].span;
                                filled.strings.get(span.0 as usize..span.1 as usize)
                            }
                            None => None,
                        };
                        match self.rich_fill(filler, names, f, xml, path) {
                            Ok(Some(new)) => {
                                // Not every program shows the looks of
                                // pieces in a text that stands in the cell.
                                let rich = match xml {
                                    Some(_) => {
                                        let next = self.book.strings.len() + filled.added.len();
                                        let i = *filled.added.entry(new).or_insert(next);
                                        super::Rich::Shared(i)
                                    }
                                    None => super::Rich::Inline(new),
                                };
                                self.rich.insert(to, rich);
                            }
                            Ok(None) => {}
                            Err(()) => filled.plainer.push(to),
                        }
                        Body::Value(Value::text(&*s))
                    }
                }
            }
            _ => {
                self.err(
                    path,
                    "a list or an object does not fit into a cell",
                    Some("name one of its values, or join a list: {{join(tags, ', ')}}".into()),
                );
                return Ok(());
            }
        };
        self.set(
            to,
            SetOp {
                body,
                date: None,
                path: Arc::from(path),
                look: None,
                from: None,
            },
        );
        Ok(())
    }

    /// Adds texts to those the cells of the workbook share.
    fn share(&mut self, text: &str, added: Added) -> Result<(), String> {
        let Some(part) = self.book.strings_part.clone().filter(|_| !added.is_empty()) else {
            return Ok(());
        };
        let bad = |e: String| format!("the part {part} cannot be changed: {e}");
        let end = patch::after_last(text, 1, "si")
            .map_err(|e| bad(e.to_string()))?
            .ok_or_else(|| bad("it holds no texts".into()))?;
        let tag = &text[text[..end].rfind('<').unwrap_or(end)..end];
        let name = tag
            .trim_start_matches(['<', '/'])
            .trim_end_matches(['>', '/', ' ', '\t', '\r', '\n']);
        let prefix = &name[..name.len() - local(name).len()];
        let mut new: Vec<(usize, String)> = added.into_iter().map(|(x, i)| (i, x)).collect();
        new.sort_unstable();
        let mut out = text[..end].to_owned();
        for (_, xml) in &new {
            out.push_str(&format!("<{prefix}si>{xml}</{prefix}si>"));
        }
        out.push_str(&text[end..]);
        let all = (self.book.strings.len() + new.len()).to_string();
        let set = [("count", all.as_str()), ("uniqueCount", all.as_str())];
        if let Some(counted) =
            patch::set_attributes(&out, 0, "sst", &set).map_err(|e| bad(e.to_string()))?
        {
            out = counted;
        }
        self.book.pkg.write(&part, out.into_bytes());
        // Those that come later are counted on from here.
        self.book
            .strings
            .extend(new.into_iter().map(|_| SharedString {
                text: String::new(),
                span: (0, 0),
            }));
        Ok(())
    }

    /// What stands in the cell if parts of its text have looks of their own.
    /// `Err` if it has them and they cannot be kept.
    fn rich_fill(
        &self,
        filler: &mut Filler,
        names: Names<'_>,
        f: &Found,
        shared: Option<&str>,
        path: &str,
    ) -> Result<Option<String>, ()> {
        let Some(sheet) = self.sheets[f.key.0].as_ref() else {
            return Ok(None);
        };
        let xml = match shared {
            Some(xml) => xml,
            None => match sheet.cell(f.key.1, f.key.2) {
                Some(c) if c.kind == CellKind::Inline => sheet.slice(c.span),
                _ => return Ok(None),
            },
        };
        let Some(rich) = rich(xml).map_err(|_| ())? else {
            return Ok(None);
        };
        if shared.is_none() && rich.prefix != sheet.prefix {
            return Err(());
        }
        match in_pieces(filler, &rich.pieces, path, names) {
            Ok(Some(filled)) => Ok(Some(rich_again(xml, &rich, &filled))),
            _ => Err(()),
        }
    }

    fn fill_headers(
        &mut self,
        filler: &mut Filler,
        si: usize,
        path: &str,
    ) -> Result<usize, String> {
        let part = self.book.sheets[si].part.clone();
        let path = format!("{path}/header");
        let read;
        let text = match self.sheets[si].as_ref() {
            Some(sheet) => &sheet.text,
            None => {
                read = self.book.pkg.read_text(&part)?;
                &read
            }
        };
        // It stands after the cells.
        let Some(from) = text.rfind("headerFooter").and_then(|end| {
            let start = text[..end].rfind("headerFooter").unwrap_or(end);
            text[..start].rfind('<')
        }) else {
            return Ok(0);
        };
        if !text[from..].contains("{{") {
            return Ok(0);
        }
        let mut wrong = Vec::new();
        let mut count = 0usize;
        let new = patch::map_elements(text, &mut |at| {
            if at.name == "sheetData" {
                return Change::skip();
            }
            if at.parent != "headerFooter" {
                return Change::default();
            }
            let Some(old) = at.text.map(unescape).filter(|t| t.contains("{{")) else {
                return Change::default();
            };
            match header(filler, &old, &path) {
                Ok(new) => {
                    count += 1;
                    Change::text(Some(new))
                }
                Err(e) => {
                    wrong.extend(e);
                    Change::default()
                }
            }
        })
        .map_err(|e| format!("the part {part} cannot be read: {e}"))?;
        self.wrong(wrong);
        if let Some(new) = new {
            self.book.pkg.write(&part, new.into_bytes());
            if let Some(cells) = self.sheets[si].as_ref().map(|s| s.cells.len()) {
                self.sheets[si] = Some(self.book.sheet_again(si, cells)?);
            }
        }
        Ok(count)
    }

    /// Fills the text boxes of a sheet and the titles of its charts.
    fn fill_parts(
        &mut self,
        filler: &mut Filler,
        si: usize,
        path: &str,
        seen: &mut HashSet<String>,
        bytes: &mut usize,
        notes: &mut usize,
    ) -> Result<usize, String> {
        let mut todo = vec![(self.book.sheets[si].part.clone(), false)];
        let mut count = 0usize;
        while let Some((from, drawing)) = todo.pop() {
            for (_, kind, target) in relationships(&mut self.book.pkg, &from)? {
                let kind = kind.rsplit('/').next().unwrap_or_default();
                let fills = match kind {
                    "drawing" | "chartUserShapes" => true,
                    "chart" | "chartEx" => drawing,
                    "comments" | "threadedComment" | "vmlDrawing" | "diagramData" => false,
                    _ => continue,
                };
                if !self.book.pkg.has(&target) || !seen.insert(target.clone()) {
                    continue;
                }
                let text = self.book.pkg.read_text(&target)?;
                *bytes = bytes.saturating_add(text.len());
                if *bytes > MAX_PARTS {
                    return Err("the drawings of the workbook are too large to fill".into());
                }
                if !fills {
                    *notes += usize::from(text.contains("{{"));
                    continue;
                }
                let mut wrong = Vec::new();
                let place = if kind.starts_with("chart") && kind != "chartUserShapes" {
                    "charts"
                } else {
                    "drawings"
                };
                let new = filled_part(filler, &text, &format!("{path}/{place}"), &mut wrong)
                    .map_err(|e| format!("the part {target} cannot be read: {e}"))?;
                self.wrong(wrong);
                if let Some((new, n)) = new {
                    count += n;
                    self.book.pkg.write(&target, new.into_bytes());
                }
                todo.push((target, true));
            }
        }
        Ok(count)
    }
}
