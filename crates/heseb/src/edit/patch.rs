//! Changing parts in place: one cell, one attribute, one element, and
//! everything else copied as it was.

use std::collections::BTreeMap;

use crate::addr::{CellRef, Range};
use crate::book::{CellIx, FormulaKind, RowIx, SheetData, SheetIndex};
use crate::formula::Value;
use crate::xml::{Attrs, Reader, Token, XmlError, attr, escape_attr, escape_text, local, unescape};

/// What a cell becomes.
#[derive(Debug, Clone, PartialEq)]
pub enum Write {
    /// New content. The look stays, unless `style` gives another.
    Set {
        /// The content.
        content: Content,
        /// The index of another look.
        style: Option<u32>,
    },
    /// The same formula with another stored result; `None` for no result.
    Cached(Option<Value>),
    /// A formula that was shared with other cells, written out for this
    /// cell alone, with its stored result.
    Explicit(String, Option<Value>),
    /// The same, with the stored result left as it is.
    Own(String),
    /// The same cell with the look of an index.
    Look(u32),
    /// The whole cell, as a file writes it.
    Raw(String),
    /// No cell.
    Gone,
}

/// The new content of a cell.
#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    /// Nothing.
    Blank,
    /// A value.
    Value(Value),
    /// A text whose pieces have looks of their own: what stands in `<is>`.
    Rich(String),
    /// One of the texts the cells of the workbook share, by its index.
    Shared(usize),
    /// A formula as stored in a file, with its result.
    Formula {
        /// The text, without a leading `=`.
        text: String,
        /// The result.
        result: Option<Value>,
        /// Whether it is calculated as an array formula.
        array: bool,
        /// What an array formula says more of itself: the number of an
        /// entry in a list of the workbook.
        more: Option<u32>,
    },
}

/// A number as a file stores it: the shortest text that gives the same
/// number back.
pub fn number_text(n: f64) -> String {
    if n == 0.0 {
        return "0".into();
    }
    if needs_exponent(n) {
        format!("{n:e}").replace('e', "E")
    } else {
        format!("{n}")
    }
}

/// Whether a number is written with an exponent, for it is long without.
pub fn needs_exponent(n: f64) -> bool {
    let size = n.abs();
    n != 0.0 && !(1e-15..1e21).contains(&size)
}

/// A text as a cell stores it. A workbook writes characters that XML cannot
/// hold as `_xHHHH_`; a text that looks like that by itself gets its first
/// `_` written so, or it would be read as the character.
pub fn cell_text(t: &str) -> String {
    escape_text(&coded(t)).into_owned()
}

/// The same before it is written into XML.
pub fn coded(t: &str) -> std::borrow::Cow<'_, str> {
    let looks_coded = |rest: &str| {
        let b = rest.as_bytes();
        b.len() >= 7 && b[1] == b'x' && b[6] == b'_' && b[2..6].iter().all(u8::is_ascii_hexdigit)
    };
    let odd =
        |c: char| (c < ' ' && !matches!(c, '\t' | '\n')) || matches!(c, '\u{fffe}' | '\u{ffff}');
    if !t.contains(odd) && !t.contains("_x") {
        return t.into();
    }
    let mut out = String::with_capacity(t.len() + 16);
    for (i, c) in t.char_indices() {
        if odd(c) {
            out.push_str(&format!("_x{:04X}_", c as u32));
        } else if c == '_' && looks_coded(&t[i..]) {
            out.push_str("_x005F_");
        } else {
            out.push(c);
        }
    }
    out.into()
}

/// The `t` attribute and the `<v>` element for a stored value.
fn value_xml(prefix: &str, v: &Value) -> (Option<&'static str>, String) {
    let (kind, text) = match v {
        Value::Num(n) => (None, number_text(*n)),
        Value::Empty => (None, "0".to_owned()),
        Value::Text(t) => (Some("str"), cell_text(t)),
        Value::Bool(b) => (Some("b"), if *b { "1" } else { "0" }.to_owned()),
        Value::Err(k) => (Some("e"), escape_text(k.stored()).into_owned()),
        _ => (Some("e"), "#VALUE!".to_owned()),
    };
    // Spaces at the ends of a text are kept only if the file says so.
    let keep = matches!(v, Value::Text(t) if t.starts_with(char::is_whitespace) || t.ends_with(char::is_whitespace) || t.contains('\n'));
    let space = if keep { " xml:space=\"preserve\"" } else { "" };
    (kind, format!("<{prefix}v{space}>{text}</{prefix}v>"))
}

/// The attributes of a tag written again, without those `drop` names.
pub(super) fn copy_attrs(out: &mut String, attrs: &str, drop: &[&str]) {
    for a in Attrs::new(attrs).flatten() {
        if drop.contains(&a.name) {
            continue;
        }
        out.push(' ');
        out.push_str(a.name);
        out.push_str("=\"");
        // The value as written is already escaped, but for a double quote
        // inside a value that stood in single quotes.
        if a.raw.contains('"') {
            out.push_str(&a.raw.replace('"', "&quot;"));
        } else {
            out.push_str(a.raw);
        }
        out.push('"');
    }
}

/// The XML of a cell after a change. `None` if no cell is left.
fn cell_xml(sheet: &SheetIndex, at: CellRef, old: Option<&CellIx>, w: &Write) -> Option<String> {
    let p = sheet.prefix.as_str();
    let mut out = String::with_capacity(96);
    match w {
        Write::Raw(xml) => out.push_str(xml),
        Write::Gone => return None,
        Write::Look(style) => {
            out.push_str(&format!("<{p}c r=\"{at}\" s=\"{style}\""));
            match old {
                Some(c) => {
                    copy_attrs(&mut out, sheet.slice(c.attrs), &["r", "s"]);
                    out.push_str(sheet.slice((c.attrs.1, c.span.1)));
                }
                None => out.push_str("/>"),
            }
        }
        Write::Set { content, style } => {
            let style = style.or_else(|| old.and_then(|c| c.style));
            if matches!(content, Content::Blank) && style.is_none() {
                return None;
            }
            out.push_str(&format!("<{p}c r=\"{at}\""));
            if let Some(s) = style {
                out.push_str(&format!(" s=\"{s}\""));
            }
            match content {
                Content::Blank => out.push_str("/>"),
                Content::Value(Value::Text(t)) => {
                    // A text of its own, written into the cell: the shared
                    // texts of the file stay as they are.
                    out.push_str(&format!(
                        " t=\"inlineStr\"><{p}is><{p}t xml:space=\"preserve\">{}</{p}t></{p}is></{p}c>",
                        cell_text(t)
                    ));
                }
                Content::Shared(i) => {
                    out.push_str(&format!(" t=\"s\"><{p}v>{i}</{p}v></{p}c>"));
                }
                Content::Rich(xml) => {
                    out.push_str(&format!(" t=\"inlineStr\"><{p}is>{xml}</{p}is></{p}c>"));
                }
                Content::Value(v) => {
                    let (kind, value) = value_xml(p, v);
                    if let Some(k) = kind {
                        out.push_str(&format!(" t=\"{k}\""));
                    }
                    out.push_str(&format!(">{value}</{p}c>"));
                }
                Content::Formula {
                    text,
                    result,
                    array,
                    more,
                } => {
                    let (kind, value) = match result {
                        Some(v) => value_xml(p, v),
                        None => (None, String::new()),
                    };
                    if let Some(k) = kind {
                        out.push_str(&format!(" t=\"{k}\""));
                    }
                    if let Some(n) = more.filter(|_| *array) {
                        out.push_str(&format!(" cm=\"{n}\""));
                    }
                    let how = if *array {
                        format!(" t=\"array\" ref=\"{at}\"")
                    } else {
                        String::new()
                    };
                    out.push_str(&format!(
                        "><{p}f{how}>{}</{p}f>{value}</{p}c>",
                        escape_text(text)
                    ));
                }
            }
        }
        Write::Own(text) => {
            let old = old?;
            let f = old.formula.as_ref()?;
            out.push_str(sheet.slice((old.span.0, f.span.0)));
            out.push_str(&format!("<{p}f>{}</{p}f>", escape_text(text)));
            out.push_str(sheet.slice((f.span.1, old.span.1)));
        }
        Write::Cached(result) | Write::Explicit(_, result) => {
            let old = old?;
            let f = old.formula.as_ref()?;
            out.push_str(&format!("<{p}c"));
            // `vm` says more about the old value, such as a picture in it.
            copy_attrs(&mut out, sheet.slice(old.attrs), &["t", "vm"]);
            let (kind, value) = match result {
                Some(v) => value_xml(p, v),
                None => (None, String::new()),
            };
            if let Some(k) = kind {
                out.push_str(&format!(" t=\"{k}\""));
            }
            out.push('>');
            match w {
                Write::Explicit(text, _) => {
                    out.push_str(&format!("<{p}f>{}</{p}f>", escape_text(text)));
                }
                _ => out.push_str(sheet.slice(f.span)),
            }
            out.push_str(&value);
            out.push_str(&format!("</{p}c>"));
        }
    }
    Some(out)
}

/// A cell of the file written again at a place in the same column, with
/// its look and its stored result, and with another formula if one is given.
pub(super) fn cell_again(
    sheet: &SheetIndex,
    c: &CellIx,
    at: CellRef,
    formula: Option<&str>,
) -> String {
    let p = sheet.prefix.as_str();
    let mut out = format!("<{p}c r=\"{at}\"");
    copy_attrs(&mut out, sheet.slice(c.attrs), &["r"]);
    let Some(f) = &c.formula else {
        out.push_str(sheet.slice((c.attrs.1, c.span.1)));
        return out;
    };
    out.push_str(sheet.slice((c.attrs.1, f.span.0)));
    match &f.kind {
        // Its cells are those of a range, or the cell itself.
        FormulaKind::Array { range } => {
            let range = match range {
                Some(r) if r.area() > 1 => format!("{}:{}", r.first(), r.last()),
                _ => at.to_string(),
            };
            let text = formula.unwrap_or(&f.text);
            out.push_str(&format!(
                "<{p}f t=\"array\" ref=\"{range}\">{}</{p}f>",
                escape_text(text)
            ));
        }
        _ => match formula {
            Some(text) => out.push_str(&format!("<{p}f>{}</{p}f>", escape_text(text))),
            None => out.push_str(sheet.slice(f.span)),
        },
    }
    out.push_str(sheet.slice((f.span.1, c.span.1)));
    out
}

fn row_xml(
    sheet: &SheetIndex,
    out: &mut String,
    row: u32,
    old: Option<&RowIx>,
    writes: &mut std::iter::Peekable<std::collections::btree_map::Iter<'_, (u32, u32), Write>>,
    used: &mut Option<Range>,
) {
    let p = sheet.prefix.as_str();
    let mut body = String::new();
    let cells: &[CellIx] = match old {
        Some(r) => &sheet.cells[r.cells.0 as usize..r.cells.1 as usize],
        None => &[],
    };
    let mut note = |col: u32| {
        let at = Range::cell(CellRef::new(row, col));
        *used = Some(match *used {
            Some(u) => Range {
                r1: u.r1.min(at.r1),
                c1: u.c1.min(at.c1),
                r2: u.r2.max(at.r2),
                c2: u.c2.max(at.c2),
            },
            None => at,
        });
    };
    let mut ci = 0;
    loop {
        let next_write = writes
            .peek()
            .filter(|((r, _), _)| *r == row)
            .map(|((_, c), _)| *c);
        let next_cell = cells.get(ci).map(|c| c.col);
        match (next_cell, next_write) {
            (None, None) => break,
            (Some(c), Some(wc)) if wc == c => {
                let (_, w) = writes.next().expect("peeked");
                if let Some(xml) = cell_xml(sheet, CellRef::new(row, c), Some(&cells[ci]), w) {
                    body.push_str(&xml);
                    note(c);
                } else if cells
                    .get(ci + 1)
                    .is_some_and(|n| crate::xml::attr(sheet.slice(n.attrs), "r").is_none())
                {
                    // The next cell does not say where it stands: it stands
                    // after this one, which therefore has to stay.
                    body.push_str(&format!("<{p}c r=\"{}\"/>", CellRef::new(row, c)));
                }
                ci += 1;
            }
            (Some(c), Some(wc)) if wc > c => {
                body.push_str(sheet.slice(cells[ci].span));
                ci += 1;
            }
            (Some(c), None) => {
                let _ = c;
                body.push_str(sheet.slice(cells[ci].span));
                ci += 1;
            }
            (_, Some(wc)) => {
                let (_, w) = writes.next().expect("peeked");
                if let Some(xml) = cell_xml(sheet, CellRef::new(row, wc), None, w) {
                    body.push_str(&xml);
                    note(wc);
                }
            }
        }
    }
    match old {
        Some(r) => {
            out.push_str(&format!("<{p}row"));
            // The span of columns a row says it has may no longer hold.
            copy_attrs(out, sheet.slice(r.attrs), &["spans"]);
            out.push('>');
            out.push_str(&body);
            // Whatever else the row holds after its cells.
            if let Some(inner) = r.inner {
                let after = cells.last().map_or(inner.1, |c| c.span.1);
                out.push_str(sheet.slice((after.max(inner.0), inner.1)));
            }
            out.push_str(&format!("</{p}row>"));
        }
        None => {
            if !body.is_empty() {
                out.push_str(&format!("<{p}row r=\"{}\">{body}</{p}row>", row + 1));
            }
        }
    }
}

/// The text of a sheet with some cells changed. Everything else is copied
/// as it stands. `writes` are by row and column.
pub fn rewrite_sheet(
    sheet: &SheetIndex,
    writes: &BTreeMap<(u32, u32), Write>,
) -> Result<String, String> {
    if !sheet.ordered {
        return Err(
            "its rows or cells are not in rising order, which a workbook file requires".into(),
        );
    }
    let text = sheet.text.as_str();
    let (head_end, tail_start, was_empty) = match sheet.data {
        SheetData::Open(a, b) => (a as usize, b as usize, false),
        SheetData::Empty(a, b) => (a as usize, b as usize, true),
    };
    let p = sheet.prefix.as_str();
    let mut body = String::with_capacity(tail_start - head_end + writes.len() * 64);
    let mut w = writes.iter().peekable();
    let mut used: Option<Range> = None;
    let mut pos = head_end;
    if !was_empty {
        for row in &sheet.rows {
            // Rows that are new and stand before this one.
            while let Some(((r, _), _)) = w.peek() {
                if *r >= row.row {
                    break;
                }
                let r = *r;
                row_xml(sheet, &mut body, r, None, &mut w, &mut used);
            }
            body.push_str(&text[pos..row.span.0 as usize]);
            if w.peek().is_some_and(|((r, _), _)| *r == row.row) {
                row_xml(sheet, &mut body, row.row, Some(row), &mut w, &mut used);
            } else {
                body.push_str(sheet.slice(row.span));
            }
            pos = row.span.1 as usize;
        }
    }
    while let Some(((r, _), _)) = w.peek() {
        let r = *r;
        row_xml(sheet, &mut body, r, None, &mut w, &mut used);
    }
    if !was_empty {
        body.push_str(&text[pos..tail_start]);
    }

    // The head, with the size of the sheet grown where cells were added.
    let mut out = String::with_capacity(text.len() + body.len());
    let head = &text[..head_end];
    match (sheet.dimension, used) {
        (Some((a, b)), Some(u)) if (b as usize) <= head_end => {
            let old = Range::parse(&unescape(&text[a as usize..b as usize]));
            let grown = match old {
                Some(o) => Range {
                    r1: o.r1.min(u.r1),
                    c1: o.c1.min(u.c1),
                    r2: o.r2.max(u.r2),
                    c2: o.c2.max(u.c2),
                },
                None => u,
            };
            out.push_str(&text[..a as usize]);
            if grown.r1 == grown.r2 && grown.c1 == grown.c2 {
                out.push_str(&CellRef::new(grown.r1, grown.c1).to_string());
            } else {
                out.push_str(&format!(
                    "{}:{}",
                    CellRef::new(grown.r1, grown.c1),
                    CellRef::new(grown.r2, grown.c2)
                ));
            }
            out.push_str(&text[b as usize..head_end]);
        }
        _ => out.push_str(head),
    }
    if was_empty {
        if body.is_empty() {
            out.push_str(&text[head_end..tail_start]);
        } else {
            out.push_str(&format!("<{p}sheetData>{body}</{p}sheetData>"));
        }
    } else {
        out.push_str(&body);
    }
    out.push_str(&text[tail_start..]);
    Ok(out)
}

/// A part without the elements `drop` says to drop. `drop` gets the name
/// without prefix and the attributes. `None` if nothing was dropped.
pub fn remove_elements(
    xml: &str,
    drop: &mut dyn FnMut(&str, &str) -> bool,
) -> Result<Option<String>, XmlError> {
    let mut r = Reader::new(xml);
    let mut out = String::new();
    let mut copied = 0usize;
    let mut changed = false;
    while let Some((t, span)) = r.next_token()? {
        if let Token::Start { name, attrs, empty } = t {
            if drop(local(name), attrs) {
                let end = if empty { span.end } else { r.skip_element()?.1 };
                out.push_str(&xml[copied..span.start]);
                copied = end;
                changed = true;
            }
        }
    }
    if !changed {
        return Ok(None);
    }
    out.push_str(&xml[copied..]);
    Ok(Some(out))
}

/// An element handed to a change.
pub(super) struct Element<'a> {
    /// How deep it stands; the outermost has 0.
    pub depth: usize,
    /// Its name without prefix.
    pub name: &'a str,
    /// The name of the element around it, without prefix.
    pub parent: &'a str,
    /// The name of the element around that one, without prefix.
    pub around: &'a str,
    /// The names of all elements around it, the outermost first.
    pub path: &'a [&'a str],
    /// Its attributes, as written.
    pub attrs: &'a str,
    /// Its text, as written, if it holds nothing else.
    pub text: Option<&'a str>,
}

/// What becomes of an element.
#[derive(Default)]
pub(super) struct Change {
    /// Attributes with new values.
    pub attrs: Vec<(&'static str, String)>,
    /// A new text.
    pub text: Option<String>,
    /// Whether what it holds is not looked at.
    pub skip: bool,
    /// Attributes that are taken out, by their name with its prefix.
    pub drop: Vec<&'static str>,
    /// Whether the element goes with all it holds.
    pub gone: bool,
}

impl Change {
    pub(super) fn attr(name: &'static str, value: String) -> Self {
        Self {
            attrs: vec![(name, value)],
            ..Self::default()
        }
    }

    pub(super) fn text(text: Option<String>) -> Self {
        Self {
            text,
            ..Self::default()
        }
    }

    pub(super) fn skip() -> Self {
        Self {
            skip: true,
            ..Self::default()
        }
    }

    pub(super) fn gone() -> Self {
        Self {
            gone: true,
            ..Self::default()
        }
    }
}

/// A part with some elements changed. `None` if none was.
pub(super) fn map_elements(
    xml: &str,
    f: &mut dyn FnMut(&Element<'_>) -> Change,
) -> Result<Option<String>, XmlError> {
    let mut r = Reader::new(xml);
    let mut out = String::new();
    let mut copied = 0usize;
    let mut open: Vec<&str> = Vec::new();
    while let Some((t, span)) = r.next_token()? {
        let (name, attrs, empty) = match t {
            Token::Start { name, attrs, empty } => (name, attrs, empty),
            Token::End { .. } => {
                open.pop();
                continue;
            }
            _ => continue,
        };
        let text = if empty {
            None
        } else {
            let rest = &xml[span.end..];
            rest.find('<')
                .filter(|i| rest[*i..].starts_with("</"))
                .map(|i| &rest[..i])
        };
        let change = f(&Element {
            depth: open.len(),
            name: local(name),
            parent: open.last().copied().unwrap_or_default(),
            around: open.iter().rev().nth(1).copied().unwrap_or_default(),
            path: &open,
            attrs,
            text,
        });
        if change.gone {
            out.push_str(&xml[copied..span.start]);
            copied = if empty { span.end } else { r.skip_element()?.1 };
            continue;
        }
        let drops = change.drop.iter().any(|k| attr(attrs, k).is_some());
        if !change.attrs.is_empty() || drops {
            out.push_str(&xml[copied..span.start]);
            out.push('<');
            out.push_str(name);
            let mut names: Vec<&str> = change.attrs.iter().map(|(k, _)| *k).collect();
            names.extend(&change.drop);
            copy_attrs(&mut out, attrs, &names);
            for (k, v) in &change.attrs {
                out.push_str(&format!(" {k}=\"{}\"", escape_attr(v)));
            }
            out.push_str(if empty { "/>" } else { ">" });
            copied = span.end;
        }
        if let (Some(new), Some(old)) = (&change.text, text) {
            out.push_str(&xml[copied..span.end]);
            out.push_str(&escape_text(new));
            copied = span.end + old.len();
        }
        if empty {
            continue;
        }
        if change.skip {
            r.skip_element()?;
        } else {
            open.push(local(name));
        }
    }
    if copied == 0 {
        return Ok(None);
    }
    out.push_str(&xml[copied..]);
    Ok(Some(out))
}

/// Where the last element with a name at a depth ends. `name` is without
/// prefix. `None` if there is no such element.
pub fn after_last(xml: &str, depth: usize, name: &str) -> Result<Option<usize>, XmlError> {
    let mut r = Reader::new(xml);
    let mut out = None;
    while let Some((t, span)) = r.next_token()? {
        match t {
            Token::Start {
                name: n,
                empty: true,
                ..
            }
            | Token::End { name: n }
                if local(n) == name && r.depth() == depth =>
            {
                out = Some(span.end);
            }
            _ => {}
        }
    }
    Ok(out)
}

/// The first start tag with a name at a depth, written again with some
/// attributes set. The outermost element has the depth 0. `name` is without
/// prefix. `None` if there is no such element.
pub fn set_attributes(
    xml: &str,
    depth: usize,
    name: &str,
    set: &[(&str, &str)],
) -> Result<Option<String>, XmlError> {
    let mut r = Reader::new(xml);
    while let Some((t, span)) = r.next_token()? {
        if let Token::Start {
            name: n,
            attrs,
            empty,
        } = t
        {
            if local(n) != name || r.depth() - usize::from(!empty) != depth {
                continue;
            }
            let mut out = String::with_capacity(xml.len() + 64);
            out.push_str(&xml[..span.start]);
            out.push('<');
            out.push_str(n);
            let names: Vec<&str> = set.iter().map(|(k, _)| *k).collect();
            copy_attrs(&mut out, attrs, &names);
            for (k, v) in set {
                out.push_str(&format!(" {k}=\"{}\"", escape_attr(v)));
            }
            out.push_str(if empty { "/>" } else { ">" });
            out.push_str(&xml[span.end..]);
            return Ok(Some(out));
        }
    }
    Ok(None)
}

/// Numbers of which each is given once.
#[derive(Default)]
pub(super) struct Ids {
    given: std::collections::HashSet<u32>,
    last: u32,
}

impl Ids {
    /// Keeps a number that is given already.
    pub(super) fn keep(&mut self, id: u32) {
        self.given.insert(id);
        self.last = self.last.max(id);
    }

    /// The number after the last one; the first that is free if there are
    /// none up to `most` behind that.
    pub(super) fn next(&mut self, most: u32) -> u32 {
        let mut id = match self.last < most {
            true => self.last + 1,
            false => 1,
        };
        while self.given.contains(&id) {
            id += 1;
        }
        self.given.insert(id);
        if self.last < most {
            self.last = id;
        }
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_as_a_file_stores_them() {
        assert_eq!(number_text(0.0), "0");
        assert_eq!(number_text(-0.0), "0");
        assert_eq!(number_text(42.0), "42");
        assert_eq!(number_text(0.1), "0.1");
        assert_eq!(number_text(-1234.5), "-1234.5");
        assert_eq!(number_text(1e300), "1E300");
        assert_eq!(number_text(1.5e-300), "1.5E-300");
        for n in [
            1e300,
            1.5e-300,
            123_456_789.123_456_79,
            f64::MAX,
            f64::MIN_POSITIVE,
        ] {
            assert_eq!(number_text(n).parse::<f64>().expect("a number"), n);
        }
    }

    #[test]
    fn texts_as_a_cell_stores_them() {
        assert_eq!(cell_text("a_b & _x12_"), "a_b &amp; _x12_");
        assert_eq!(cell_text("_x0041_"), "_x005F_x0041_");
        assert_eq!(cell_text("a\u{1}\tb\n\r"), "a_x0001_\tb\n_x000D_");
        for t in ["_x0041_", "__x0041__", "\u{1}_x", "_x005F_x0041_", "é_xé"] {
            assert_eq!(crate::book::unescape_x(&cell_text(t)), t);
        }
    }

    #[test]
    fn elements_are_removed_and_attributes_set() {
        let xml = "<r><a k=\"1\"/><b k=\"2\"><c/></b><a k=\"3\"/></r>";
        let out = remove_elements(xml, &mut |n, a| n == "b" || a.contains("\"3\"")).expect("xml");
        assert_eq!(out.as_deref(), Some("<r><a k=\"1\"/></r>"));
        assert_eq!(remove_elements(xml, &mut |_, _| false).expect("xml"), None);
        let out = set_attributes(
            "<w><x><calcPr/></x><calcPr calcId='1' fullCalcOnLoad='0'/></w>",
            1,
            "calcPr",
            &[("fullCalcOnLoad", "1")],
        )
        .expect("xml");
        assert_eq!(
            out.as_deref(),
            Some("<w><x><calcPr/></x><calcPr calcId=\"1\" fullCalcOnLoad=\"1\"/></w>")
        );
        assert_eq!(set_attributes("<w/>", 1, "calcPr", &[]).expect("xml"), None);
    }
}
