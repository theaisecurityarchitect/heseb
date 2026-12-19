//! Data filled into the texts a workbook has: its cells, its headers and
//! footers, its text boxes and the titles of its charts.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range as Span;
use std::sync::Arc;

use medu_template::{Filler, Insertion, Problem as Wrong, placeholders};
use serde_json::Value as Json;

use super::grow::Growth;
use super::patch::{self, Change, cell_text};
use super::styles::{Shows, StyleBook};
use super::{Body, Key, MAX_TEXT, MAX_WORK, SetOp, Work, esc, utf16_len};
use crate::addr::CellRef;
use crate::book::{CellKind, relationships, unescape_x};
use crate::date;
use crate::filling;
use crate::formula::Value;
use crate::xml::{Reader, Token, XmlError, escape_text, local, unescape};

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

/// A text to fill in a cell.
struct Found {
    key: Key,
    style: Option<u32>,
    text: Arc<str>,
    /// Where it stands among the shared texts; `None` if in the cell.
    shared: Option<usize>,
}

/// Fills a text as a part of a longer one: whatever comes is made a text.
fn in_text(filler: &mut Filler, text: &str, path: &str) -> Result<String, Vec<Wrong>> {
    // With another character beside it, a placeholder is not the whole text.
    let filled = filler.text(&format!("x{text}"), path)?;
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
            in_text(filler, &own, path)?
        } else {
            own
        });
        start = end;
    }
    let all = in_text(filler, &whole, path)?;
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
        let filled = match in_pieces(filler, &pieces, path) {
            Ok(Some(f)) => f,
            Ok(None) => match in_text(filler, &whole, path) {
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
    let mut text = text.to_owned();
    for p in placeholders(&text).into_iter().rev() {
        // A number right after a size would be read as a part of it.
        let before = &text[..p.range.start];
        let size = before.trim_end_matches(|c: char| c.is_ascii_digit());
        if size.len() < before.len() && size.ends_with('&') {
            text.insert(p.range.start, ' ');
        }
    }
    let guard = |at: &Insertion<'_>| -> Result<Cow<'static, str>, String> {
        let clean = |c: char| c < ' ' && c != '\n';
        Ok(lines(at.text).replace(clean, " ").replace('&', "&&").into())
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
    Ok(filled.to_owned())
}

impl Work<'_, '_> {
    fn wrong(&mut self, all: Vec<Wrong>) {
        for p in filling::problems(all) {
            self.err(&p.path, p.message, p.hint);
        }
    }

    /// Fills the placeholders in the texts of the workbook. Cells that are
    /// given new content are left out. Gives how many texts were filled that
    /// do not stand in cells.
    pub(super) fn fill_texts(
        &mut self,
        words: &Json,
        growths: &[Growth],
        styles: &mut StyleBook,
    ) -> Result<usize, String> {
        let mut filler = match Filler::new(words, None, &filling::bounds(self.limits)) {
            Ok(f) => f,
            Err(e) => {
                self.wrong(e);
                return Ok(0);
            }
        };
        let cells = self.fill_cells(&mut filler, growths, styles)?;
        let mut others = 0usize;
        let mut notes = 0usize;
        let mut seen: HashSet<String> = HashSet::new();
        let mut bytes = 0usize;
        for si in 0..self.sheets.len() {
            if self.problems.len() >= 100 {
                return Ok(0);
            }
            let path = format!("/fill/{}", esc(&self.book.sheets[si].name));
            others += self.fill_headers(&mut filler, si, &path)?;
            others += self.fill_parts(&mut filler, si, &path, &mut seen, &mut bytes, &mut notes)?;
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
                let (text, shared) = match c.kind {
                    CellKind::Shared => {
                        let raw = c.value.map(|v| sheet.slice(v));
                        let i = raw.and_then(|v| v.trim().parse::<usize>().ok());
                        match i.and_then(|i| Some((i, self.book.strings.get(i)?))) {
                            Some((i, s)) if s.text.contains("{{") => (Arc::from(&*s.text), Some(i)),
                            _ => continue,
                        }
                    }
                    CellKind::Inline | CellKind::Str => match self.cached(sheet, c) {
                        Value::Text(t) if t.contains("{{") => (Arc::from(&*t), None),
                        _ => continue,
                    },
                    _ => continue,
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
                found.push(Found {
                    key,
                    style: c.style,
                    text,
                    shared,
                });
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
        if let Some(first) = formulas.first() {
            self.warn(
                "/fill",
                format!(
                    "{} formula(s) hold two braces, such as that in {}; placeholders in formulas are not filled",
                    formulas.len(),
                    self.place(*first)
                ),
                Some("put the placeholder into a cell of its own and let the formula read it".into()),
            );
        }
        let strings = match self.book.strings_part.clone() {
            Some(part) if found.iter().any(|f| f.shared.is_some()) => {
                self.book.pkg.read_text(&part)?
            }
            _ => String::new(),
        };
        let offset = if self.book.date1904 { 1462.0 } else { 0.0 };
        let mut plainer: Vec<Key> = Vec::new();
        let count = found.len();
        // Filled texts that join the shared ones, with their index.
        let mut added: HashMap<String, usize> = HashMap::new();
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
            let value = match filler.text(&f.text, &path) {
                Ok(v) => v,
                Err(e) => {
                    self.wrong(e);
                    continue;
                }
            };
            let body = match value {
                Json::Null => Body::Blank,
                Json::Bool(b) => Body::Value(Value::Bool(b)),
                Json::Number(n) => match n.as_f64().filter(|n| n.is_finite()) {
                    Some(n) => Body::Value(Value::Num(n)),
                    None => {
                        self.err(&path, "the number is too large for a cell", None);
                        continue;
                    }
                },
                Json::String(s) => {
                    let s = lines(&s);
                    if utf16_len(&s) > MAX_TEXT {
                        let message = format!(
                            "filled, the text has {} characters; a cell holds {MAX_TEXT}",
                            utf16_len(&s)
                        );
                        self.err(&path, message, None);
                        continue;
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
                                    strings.get(span.0 as usize..span.1 as usize)
                                }
                                None => None,
                            };
                            match self.rich_fill(filler, &f, xml, &path) {
                                Ok(Some(new)) => {
                                    // Not every program shows the looks of
                                    // pieces in a text that stands in the cell.
                                    let rich = match xml {
                                        Some(_) => {
                                            let next = self.book.strings.len() + added.len();
                                            let i = *added.entry(new).or_insert(next);
                                            super::Rich::Shared(i)
                                        }
                                        None => super::Rich::Inline(new),
                                    };
                                    self.rich.insert(f.key, rich);
                                }
                                Ok(None) => {}
                                Err(()) => plainer.push(f.key),
                            }
                            Body::Value(Value::text(&*s))
                        }
                    }
                }
                _ => {
                    self.err(
                        &path,
                        "a list or an object does not fit into a cell",
                        Some("name one of its values, or join a list: {{join(tags, ', ')}}".into()),
                    );
                    continue;
                }
            };
            self.set(
                f.key,
                SetOp {
                    body,
                    date: None,
                    path: Arc::from(path),
                    look: None,
                    from: None,
                },
            );
        }
        self.share(&strings, added)?;
        if let Some(first) = plainer.first() {
            self.warn(
                "/fill",
                format!(
                    "{} cell(s) had looks for parts of their text, which could not be kept, such as {}",
                    plainer.len(),
                    self.place(*first)
                ),
                None,
            );
        }
        Ok(count)
    }

    /// Adds texts to those the cells of the workbook share.
    fn share(&mut self, text: &str, added: HashMap<String, usize>) -> Result<(), String> {
        let Some(part) = self.book.strings_part.clone().filter(|_| !added.is_empty()) else {
            return Ok(());
        };
        let bad = |e: String| format!("the part {part} cannot be changed: {e}");
        let end = text
            .rfind("</")
            .ok_or_else(|| bad("it does not end".into()))?;
        let name = text[end + 2..].trim_end().trim_end_matches('>').trim_end();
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
        Ok(())
    }

    /// What stands in the cell if parts of its text have looks of their own.
    /// `Err` if it has them and they cannot be kept.
    fn rich_fill(
        &self,
        filler: &mut Filler,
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
        match in_pieces(filler, &rich.pieces, path) {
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
