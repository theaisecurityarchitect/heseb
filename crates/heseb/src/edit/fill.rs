//! Data filled into the texts a workbook has: its cells and the texts in its
//! formulas, its headers and footers, notes, text boxes, buttons, diagrams,
//! the titles of its charts, its names and rules, its links and what the file
//! says of itself.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range as Span;
use std::sync::Arc;

use medu_template::{Filler, Insertion, Problem as Wrong, placeholders};
use serde_json::Value as Json;

use super::grow::{Growth, printed};
use super::patch::{self, Change, cell_text};
use super::repeat::Added;
use super::styles::{Shows, StyleBook};
use super::{
    Body, Earlier, Key, MAX_TEXT, MAX_WORK, SetOp, Source, Work, esc, shared_formulas, utf16_len,
};
use crate::addr::CellRef;
use crate::book::{
    CellIx, CellKind, FormulaKind, SharedString, SheetIndex, relationships, unescape_x,
};
use crate::date;
use crate::filling;
use crate::formula::Value;
use crate::formula::ast::{BinOp, Expr};
use crate::formula::parse::parse_stored;
use crate::xml::{Reader, Token, XmlError, attr, escape_text, local, unescape};

/// The longest header or footer, with its codes.
const MAX_HEADER: usize = 255;

/// The longest text in a formula.
const MAX_LITERAL: usize = 255;

/// The longest address of a link.
const MAX_LINK: usize = 2079;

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
pub(super) fn in_text(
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
pub(super) fn replace(xml: &str, all: Span<usize>, new: &[(Span<usize>, String)]) -> String {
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

/// The texts of the notes of a sheet, each as its pieces.
fn notes(xml: &str) -> Result<Vec<Vec<Piece>>, XmlError> {
    let mut r = Reader::new(xml);
    let mut out = Vec::new();
    let mut now: Vec<Piece> = Vec::new();
    while let Some((t, span)) = r.next_token()? {
        let Token::Start { name, empty, .. } = t else {
            continue;
        };
        match local(name) {
            "comment" => out.push(std::mem::take(&mut now)),
            "t" if !empty => {
                let name = name.to_owned();
                let text = unescape_x(&r.text()?);
                now.push(Piece {
                    at: span.start..r.position(),
                    name,
                    open: span.start..span.start,
                    text,
                });
            }
            _ => {}
        }
    }
    out.push(now);
    Ok(out)
}

/// A drawing, a chart, a diagram or notes with the texts filled; `None` if
/// none asks for it.
fn filled_part(
    filler: &mut Filler,
    xml: &str,
    path: &str,
    of_notes: bool,
    wrong: &mut Vec<Wrong>,
) -> Result<Option<(String, usize)>, XmlError> {
    let mut new: Vec<(Span<usize>, String)> = Vec::new();
    let mut count = 0usize;
    let all = if of_notes {
        notes(xml)?
    } else {
        paragraphs(xml)?
    };
    for pieces in all {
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
            if of_notes {
                let text = cell_text(&lines(&t));
                let text = format!("<{name} xml:space=\"preserve\">{text}</{name}>");
                new.push((p.at.clone(), text));
                continue;
            }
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

/// A formula with the placeholders in its texts filled; `None` if it has none
/// there. A text that is nothing but one placeholder takes the kind of the
/// value, as a cell does, unless only texts fit there.
fn in_formula(
    filler: &mut Filler,
    e: &Expr,
    path: &str,
    names: Names<'_>,
    only_texts: bool,
) -> Result<Option<Expr>, Vec<Wrong>> {
    let mut any = false;
    e.walk(|e| any |= matches!(e, Expr::Str(s) if s.contains("{{")));
    if !any {
        return Ok(None);
    }
    let mut out = e.clone();
    let mut wrong: Vec<Wrong> = Vec::new();
    out.walk_mut(&mut |e| {
        let Expr::Str(s) = e else {
            return;
        };
        if !s.contains("{{") || wrong.len() >= 10 {
            return;
        }
        let mut say = |message: String| {
            wrong.push(Wrong {
                path: path.to_owned(),
                message,
                hint: None,
            });
        };
        let filled = if only_texts {
            in_text(filler, s, path, names).map(Json::String)
        } else {
            filler.text_with(s, path, names)
        };
        match filled {
            Ok(Json::Null) => s.clear(),
            Ok(Json::Bool(b)) => *e = Expr::Bool(b),
            Ok(Json::Number(n)) => match n.as_f64().filter(|n| n.is_finite()) {
                Some(n) => *e = Expr::Num(n),
                None => say("the number is too large for a formula".into()),
            },
            Ok(Json::String(t)) => {
                let t = lines(&t);
                let long = utf16_len(&t);
                if long > MAX_LITERAL {
                    say(format!(
                        "filled, a text in the formula has {long} characters; it holds {MAX_LITERAL}"
                    ));
                }
                *s = t.into_owned();
            }
            Ok(_) => say("a list or an object does not fit into a formula".into()),
            Err(e) => wrong.extend(e),
        }
    });
    if wrong.is_empty() {
        Ok(Some(out))
    } else {
        Err(wrong)
    }
}

/// What a formula written as a text becomes.
enum Formula {
    Filled(String),
    /// It holds two braces, but none in a text that Heseb can read.
    Left,
}

/// What a rule asks of the texts in its formulas.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asks {
    Nothing,
    /// The choices of a list, as one text.
    Choices,
    /// A text that cells begin with, end with or hold.
    Part,
}

/// Fills the texts in a formula of a name, a rule or a chart.
fn formula_filled(
    filler: &mut Filler,
    text: &str,
    path: &str,
    asks: Asks,
) -> Result<Formula, Vec<Wrong>> {
    let body = text.trim();
    let body = body.strip_prefix('=').unwrap_or(body);
    if body.len() > crate::formula::parse::MAX_FORMULA_LEN {
        return Ok(Formula::Left);
    }
    let Ok(e) = parse_stored(body) else {
        return Ok(Formula::Left);
    };
    let Some(mut new) = in_formula(filler, &e, path, &[], asks != Asks::Nothing)? else {
        return Ok(Formula::Left);
    };
    let wrong = |message: String| {
        vec![Wrong {
            path: path.to_owned(),
            message,
            hint: None,
        }]
    };
    if asks == Asks::Choices && matches!(&new, Expr::Str(s) if s.trim().is_empty()) {
        return Err(wrong("filled, the list of choices is empty".into()));
    }
    // LEFT(A1,8)="{{name}}" counts the characters of the text beside it.
    if let Expr::Binary(BinOp::Eq, cut, beside) = &mut new {
        if let (Asks::Part, Expr::Call(name, args), Expr::Str(t)) = (asks, &mut **cut, &**beside) {
            let cuts = name.eq_ignore_ascii_case("LEFT") || name.eq_ignore_ascii_case("RIGHT");
            if let (true, Some(Expr::Num(n))) = (cuts, args.get_mut(1)) {
                *n = utf16_len(t) as f64;
            }
        }
    }
    let new = printed(&new);
    let long = utf16_len(&new);
    let most = crate::formula::parse::MAX_FORMULA_LEN;
    if long > most {
        return Err(wrong(format!(
            "filled, the formula has {long} characters; it holds {most}"
        )));
    }
    Ok(Formula::Filled(new))
}

/// What a chart says in its own words beside its titles, and what stands for a
/// picture or a shape where it cannot be seen.
fn filled_words(
    filler: &mut Filler,
    xml: &str,
    path: &str,
    wrong: &mut Vec<Wrong>,
) -> Result<Option<(String, usize)>, XmlError> {
    let mut count = 0usize;
    // Whether the words of a newer chart are a copy of a cell.
    let mut copy = false;
    let out = patch::map_elements(xml, &mut |at| {
        let mut c = Change::default();
        let mut fill = |old: &str| match in_text(filler, old, path, &[]) {
            Ok(new) => {
                count += 1;
                let odd = |c: char| c < ' ' && c != '\n' && c != '\t';
                Some(lines(&new).replace(odd, " "))
            }
            Err(e) => {
                wrong.extend(e);
                None
            }
        };
        match at.name {
            "cNvPr" => {
                for key in ["descr", "title"] {
                    if let Some(old) = attr(at.attrs, key).filter(|t| t.contains("{{")) {
                        c.attrs.extend(fill(&old).map(|new| (key, new)));
                    }
                }
            }
            "txData" => copy = false,
            "f" if at.parent == "txData" => copy = true,
            "v" => {
                let own = match at.parent {
                    "tx" => true,
                    "txData" => !copy,
                    "pt" => at.path.contains(&"strLit"),
                    _ => false,
                };
                let old = at.text.filter(|t| own && t.contains("{{"));
                c.text = old.and_then(|t| fill(&unescape(t)));
            }
            _ => {}
        }
        c
    })?;
    Ok(out.filter(|_| count > 0).map(|o| (o, count)))
}

/// The choices of the lists on a sheet that stand in the list itself.
fn filled_items(
    filler: &mut Filler,
    xml: &str,
    path: &str,
    wrong: &mut Vec<Wrong>,
) -> Result<Option<(String, usize)>, XmlError> {
    let mut count = 0usize;
    let out = patch::map_elements(xml, &mut |at| {
        let old = attr(at.attrs, "val").filter(|t| at.name == "item" && t.contains("{{"));
        let Some(old) = old else {
            return Change::default();
        };
        match in_text(filler, &old, path, &[]) {
            Ok(new) => {
                count += 1;
                Change::attr("val", new.replace(|c: char| c < ' ', " "))
            }
            Err(e) => {
                wrong.extend(e);
                Change::default()
            }
        }
    })?;
    Ok(out.map(|o| (o, count)))
}

/// The texts on buttons and fields, filled. They stand in an old form that is
/// not always good XML, so it is read by its tags alone. Gives the part if
/// something changed, how many texts were filled, and whether two braces stand
/// elsewhere.
fn filled_buttons(
    filler: &mut Filler,
    xml: &str,
    path: &str,
    wrong: &mut Vec<Wrong>,
) -> (Option<String>, usize, bool) {
    let mut new: Vec<(Span<usize>, String)> = Vec::new();
    let (mut count, mut elsewhere) = (0usize, false);
    let mut inside = false;
    let mut now: Vec<Piece> = Vec::new();
    let mut paragraphs: Vec<Vec<Piece>> = Vec::new();
    let mut at = 0usize;
    while at < xml.len() {
        let open = xml[at..].find('<').map_or(xml.len(), |i| at + i);
        let text = &xml[at..open];
        if inside && !text.is_empty() {
            now.push(Piece {
                at: at..open,
                name: String::new(),
                open: at..at,
                text: unescape(text).into_owned(),
            });
        } else if text.contains("{{") {
            elsewhere = true;
        }
        let Some(end) = xml[open..].find('>').map(|i| open + i + 1) else {
            break;
        };
        let tag = &xml[open + 1..end - 1];
        elsewhere |= tag.contains("{{");
        let name = tag.trim_start_matches('/');
        let name = name
            .split(|c: char| c.is_ascii_whitespace() || c == '/')
            .next()
            .unwrap_or_default();
        match local(name) {
            "textbox" => {
                inside = !tag.starts_with('/') && !tag.ends_with('/');
                paragraphs.push(std::mem::take(&mut now));
            }
            "div" | "br" => paragraphs.push(std::mem::take(&mut now)),
            _ => {}
        }
        at = end;
    }
    paragraphs.push(now);
    for pieces in paragraphs {
        let whole: String = pieces.iter().map(|p| p.text.as_str()).collect();
        if !whole.contains("{{") {
            continue;
        }
        let filled = match in_pieces(filler, &pieces, path, &[]) {
            Ok(Some(f)) => Ok(f),
            Ok(None) => in_text(filler, &whole, path, &[]).map(|t| {
                std::iter::once(t)
                    .chain(std::iter::repeat_n(String::new(), pieces.len() - 1))
                    .collect()
            }),
            Err(e) => Err(e),
        };
        match filled {
            Ok(filled) => {
                count += 1;
                for (p, t) in pieces.iter().zip(filled).filter(|(p, t)| *t != p.text) {
                    let t = lines(&t);
                    let t: Vec<String> = t.split('\n').map(|l| plain(l).into_owned()).collect();
                    new.push((p.at.clone(), t.join("<br/>")));
                }
            }
            Err(e) => wrong.extend(e),
        }
    }
    let out = (!new.is_empty()).then(|| replace(xml, 0..xml.len(), &new));
    (out, count, elsewhere)
}

/// The address of a link, filled. What the data gives is a part of the
/// address: only where the address begins with it, it says where that leads.
fn address(filler: &mut Filler, text: &str, path: &str) -> Result<String, Vec<Wrong>> {
    let guard = |at: &Insertion<'_>| -> Result<Cow<'static, str>, String> {
        if at.before == "x" {
            return Ok(at.text.trim().to_owned().into());
        }
        let mut out = String::with_capacity(at.text.len());
        for b in at.text.bytes() {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
                out.push(char::from(b));
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        Ok(out.into())
    };
    let filled = filler.text_guarded(&format!("x{text}"), path, &[], &|at| guard(at))?;
    let filled = filled
        .as_str()
        .and_then(|s| s.strip_prefix('x'))
        .unwrap_or_default();
    let say = |message: String, hint: Option<&str>| {
        Err(vec![Wrong {
            path: path.to_owned(),
            message,
            hint: hint.map(Into::into),
        }])
    };
    let shown: String = filled.chars().take(40).collect();
    let low = filled.to_ascii_lowercase();
    if !["https://", "http://", "mailto:"]
        .iter()
        .any(|s| low.starts_with(s))
    {
        return say(
            format!("the link leads to \"{shown}\""),
            Some("a link starts with https://, http:// or mailto:"),
        );
    }
    if filled.chars().any(|c| c.is_control() || c == ' ') {
        return say(
            format!("the link \"{shown}\" holds a space or a control character"),
            None,
        );
    }
    if utf16_len(filled) > MAX_LINK {
        return say(
            format!("the link has more than {MAX_LINK} characters"),
            None,
        );
    }
    Ok(filled.to_owned())
}

/// The braces of placeholders as programs write them into addresses.
fn with_braces(target: &str) -> Cow<'_, str> {
    if target.contains("%7B%7B") || target.contains("%7b%7b") {
        // Between the braces nothing of the address is left.
        let mut out = String::new();
        let mut rest = target;
        while let Some(i) = rest.find("%7B%7B").or_else(|| rest.find("%7b%7b")) {
            out.push_str(&rest[..i]);
            rest = &rest[i + 6..];
            let end = rest.find("%7D%7D").or_else(|| rest.find("%7d%7d"));
            let inner = &rest[..end.unwrap_or(rest.len())];
            out.push_str("{{");
            out.push_str(&unpercent(inner));
            match end {
                Some(e) => {
                    out.push_str("}}");
                    rest = &rest[e + 6..];
                }
                None => rest = "",
            }
        }
        out.push_str(rest);
        out.into()
    } else {
        target.into()
    }
}

fn unpercent(t: &str) -> String {
    let b = t.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%')
            .then(|| t.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(h) => {
                out.push(h);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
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
        in_names: usize,
    ) -> Result<usize, String> {
        let cells = self.fill_cells(filler, growths, styles)?;
        let mut others = in_names;
        let mut notes = 0usize;
        let mut seen: HashSet<String> = HashSet::new();
        let mut bytes = 0usize;
        for si in 0..self.sheets.len() {
            if self.problems.len() >= 100 {
                return Ok(0);
            }
            let path = format!("/fill/{}", esc(&self.book.sheets[si].name));
            others += self.fill_headers(filler, si, &path)?;
            others += self.fill_messages(filler, si, &path)?;
            others += self.fill_links(filler, si, &path)?;
            others += self.fill_parts(filler, si, &path, &mut seen, &mut bytes, &mut notes)?;
        }
        others += self.fill_properties(filler)?;
        if notes > 0 {
            self.warn(
                "/fill",
                format!("{notes} part(s) with buttons and fields hold placeholders beside their texts, which are not filled there"),
                Some("move them into the texts on the buttons, or into cells, text boxes or notes".into()),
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

    /// Fills the texts in the formulas of names. Gives how many, and the cells
    /// whose formulas use these names.
    pub(super) fn fill_names(
        &mut self,
        filler: &mut Filler,
        earlier: &mut Option<Earlier>,
    ) -> Result<(usize, HashSet<Key>), String> {
        let mut new: HashMap<usize, String> = HashMap::new();
        let mut left: Vec<String> = Vec::new();
        for i in 0..self.book.names.len() {
            if self.problems.len() >= 100 {
                break;
            }
            let n = &self.book.names[i];
            if !n.refers.contains("{{") {
                continue;
            }
            let path = format!("/fill/names/{}", esc(&n.name));
            match formula_filled(filler, &n.refers, &path, Asks::Nothing) {
                Ok(Formula::Filled(t)) => {
                    new.insert(i, t);
                }
                Ok(Formula::Left) => left.push(n.name.clone()),
                Err(e) => self.wrong(e),
            }
        }
        if let Some(first) = left.first() {
            self.warn(
                "/fill/names",
                format!(
                    "{} name(s) hold two braces that Heseb does not fill, such as {first}",
                    left.len()
                ),
                Some(
                    "in a formula placeholders are filled in texts, such as \"Dear {{name}}\""
                        .into(),
                ),
            );
        }
        if new.is_empty() || !self.problems.is_empty() {
            return Ok((0, HashSet::new()));
        }
        if earlier.is_none() && self.has_formulas() {
            *earlier = Some(self.earlier(&[]));
        }
        let part = self.book.workbook_part.clone();
        let text = self.book.pkg.read_text(&part)?;
        let by_text: HashMap<(String, String), &String> = (new.iter())
            .map(|(i, t)| {
                let n = &self.book.names[*i];
                ((n.name.to_lowercase(), n.refers.clone()), t)
            })
            .collect();
        let out = patch::map_elements(&text, &mut |at| {
            let name = (at.name == "definedName")
                .then(|| attr(at.attrs, "name"))
                .flatten();
            let (Some(name), Some(t)) = (name, at.text) else {
                return Change::default();
            };
            let key = (name.to_lowercase(), unescape(t).into_owned());
            Change::text(by_text.get(&key).map(|t| (*t).clone()))
        })
        .map_err(|e| format!("the part {part} cannot be read: {e}"))?;
        if let Some(out) = out {
            self.book.pkg.write(&part, out.into_bytes());
        }
        let count = new.len();
        let mut used: HashSet<String> = HashSet::new();
        for (i, t) in new {
            used.insert(self.book.names[i].name.to_lowercase());
            self.book.names[i].refers = t;
        }
        Ok((count, self.users_of(used)))
    }

    /// The cells whose formulas may use some names, also through other names.
    /// In doubt a cell is one of them.
    fn users_of(&self, mut used: HashSet<String>) -> HashSet<Key> {
        const MANY: usize = 64;
        let mut todo: Vec<(String, String)> = (self.book.names.iter())
            .map(|n| (n.name.to_lowercase(), n.refers.to_lowercase()))
            .collect();
        while used.len() <= MANY {
            let before = todo.len();
            todo.retain(|(name, refers)| {
                let uses = used.len() <= MANY && used.iter().any(|u| refers.contains(u));
                if uses {
                    used.insert(name.clone());
                }
                !uses
            });
            if todo.len() == before {
                break;
            }
        }
        let asks = |text: &str| {
            let text = text.to_lowercase();
            used.len() > MANY || used.iter().any(|u| text.contains(u))
        };
        let mut out = HashSet::new();
        for (si, sheet) in self.sheets.iter().enumerate() {
            let Some(sheet) = sheet else {
                continue;
            };
            let formulas = || {
                let all = sheet.cells.iter();
                all.filter_map(|c| c.formula.as_ref().map(|f| (c, f)))
            };
            let groups: HashSet<u32> = formulas()
                .filter_map(|(_, f)| match f.kind {
                    FormulaKind::SharedMaster { group, .. } => asks(&f.text).then_some(group),
                    _ => None,
                })
                .collect();
            for (c, f) in formulas() {
                let one = match f.kind {
                    FormulaKind::SharedMaster { group, .. } | FormulaKind::SharedUse { group } => {
                        groups.contains(&group)
                    }
                    _ => asks(&f.text),
                };
                if one {
                    out.insert((si, c.row, c.col));
                }
            }
        }
        out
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
            let shared: HashSet<u32> = groups_that_ask(sheet);
            for c in &sheet.cells {
                let key = (si, c.row, c.col);
                if let Some(f) = &c.formula {
                    let asks = match f.kind {
                        FormulaKind::SharedUse { group } => shared.contains(&group),
                        _ => f.text.contains("{{"),
                    };
                    let taken = || {
                        growths
                            .iter()
                            .any(|g| g.repeats && g.claims(si, c.row, c.col))
                    };
                    if asks && !self.ops.contains_key(&key) && !taken() {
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
        let before = formulas.len();
        let formulas = self.fill_formulas(filler, formulas);
        let in_formulas = before - formulas.len();
        self.tell_braces(&formulas, "/fill");
        let labels = self.fill_labels(Some(filler), growths)?;
        let count = found.len() + in_formulas;
        if found.is_empty() {
            return Ok(labels + in_formulas);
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

    /// Fills the texts in formulas, each cell with a formula of its own then.
    /// Gives those that could not be.
    fn fill_formulas(&mut self, filler: &mut Filler, keys: Vec<Key>) -> Vec<Key> {
        let mut left = Vec::new();
        let mut masters: Option<(usize, HashMap<_, _>)> = None;
        for key in keys {
            if self.problems.len() >= 100 {
                break;
            }
            let (si, row, col) = key;
            let Some(sheet) = self.sheets[si].as_ref() else {
                continue;
            };
            if masters.as_ref().is_none_or(|m| m.0 != si) {
                masters = Some((si, shared_formulas(sheet)));
            }
            let Some(c) = sheet.cell(row, col) else {
                continue;
            };
            let read = masters
                .as_ref()
                .filter(|_| !self.arrays.contains_key(&key) && !self.members.contains_key(&key))
                .and_then(|m| super::grow::formula_of(c, &m.1));
            let source = source_of(sheet, c, key);
            let was = self.inserted.as_ref().map_or(row, |i| i.before(si, row));
            let path = format!(
                "/fill/{}/{}",
                esc(&self.book.sheets[si].name),
                CellRef::new(was, col)
            );
            match read.map(|e| in_formula(filler, &e, &path, &[], false)) {
                Some(Ok(Some(e))) => self.set_filled(key, e, source, &path),
                Some(Err(e)) => self.wrong(e),
                _ => left.push(key),
            }
        }
        left
    }

    fn set_filled(&mut self, key: Key, e: Expr, source: Source, path: &str) {
        let op = SetOp {
            body: Body::Formula(Arc::new(e)),
            date: None,
            path: Arc::from(path),
            look: None,
            props: None,
            from: Some(source),
        };
        self.set(key, op);
    }

    /// Fills the texts in the formula of a repeated row for one copy of it.
    /// Says whether it has some.
    pub(super) fn fill_copied(
        &mut self,
        filler: &mut Filler,
        e: &Expr,
        names: Names<'_>,
        (key, source): (Key, Source),
        path: &str,
    ) -> bool {
        match in_formula(filler, e, path, names, false) {
            Ok(Some(e)) => self.set_filled(key, e, source, path),
            Ok(None) => return false,
            Err(e) => self.wrong(e),
        }
        true
    }

    /// Says which formulas hold what looks like a placeholder.
    pub(super) fn tell_braces(&mut self, formulas: &[Key], path: &str) {
        let Some(first) = formulas.first() else {
            return;
        };
        self.warn(
            path,
            format!(
                "{} formula(s) hold two braces that Heseb does not fill, such as that in {}",
                formulas.len(),
                self.place(*first)
            ),
            Some("in a formula placeholders are filled in texts, such as \"Dear {{name}}\"; or put the placeholder into a cell of its own and let the formula read it".into()),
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
                props: None,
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

    /// Fills what a sheet says when somebody types into a cell, or points at a
    /// link, and the formulas of its rules.
    fn fill_messages(
        &mut self,
        filler: &mut Filler,
        si: usize,
        path: &str,
    ) -> Result<usize, String> {
        const TEXTS: [(&str, &str, usize); 5] = [
            ("dataValidation", "promptTitle", 32),
            ("dataValidation", "prompt", 255),
            ("dataValidation", "errorTitle", 32),
            ("dataValidation", "error", 225),
            ("hyperlink", "tooltip", 255),
        ];
        let Some(sheet) = self.sheets[si].as_ref() else {
            return Ok(0);
        };
        let part = self.book.sheets[si].part.clone();
        let rules = format!("{path}/rules");
        let path = format!("{path}/messages");
        let mut wrong = Vec::new();
        let mut count = 0usize;
        let mut left = 0usize;
        let mut asks = Asks::Nothing;
        let new =
            patch::map_elements(&sheet.text, &mut |at| {
                if at.name == "sheetData" {
                    return Change::skip();
                }
                let mut c = Change::default();
                match at.name {
                    "dataValidation" => {
                        let list = attr(at.attrs, "type").as_deref() == Some("list");
                        asks = if list { Asks::Choices } else { Asks::Nothing };
                    }
                    "cfRule" => {
                        asks = match attr(at.attrs, "type").as_deref() {
                            Some(
                                "containsText" | "notContainsText" | "beginsWith" | "endsWith",
                            ) => Asks::Part,
                            _ => Asks::Nothing,
                        };
                        if let Some(old) = attr(at.attrs, "text").filter(|t| t.contains("{{")) {
                            match in_text(filler, &old, &rules, &[]) {
                                Ok(new) => c.attrs.push(("text", lines(&new).into_owned())),
                                // Said of its formula as well.
                                Err(e) => wrong.extend(e),
                            }
                        }
                    }
                    "formula" | "formula1" | "formula2" | "f" => {
                        let old = at.text.filter(|t| t.contains("{{"));
                        if let Some(old) = old.filter(|_| wrong.len() < 100) {
                            match formula_filled(filler, &unescape(old), &rules, asks) {
                                Ok(Formula::Filled(new)) => {
                                    count += 1;
                                    c.text = Some(new);
                                }
                                Ok(Formula::Left) => left += 1,
                                Err(e) => wrong.extend(e),
                            }
                        }
                    }
                    "cfvo" => {
                        if let Some(old) = attr(at.attrs, "val").filter(|t| t.contains("{{")) {
                            match formula_filled(filler, &old, &rules, Asks::Nothing) {
                                Ok(Formula::Filled(new)) => {
                                    count += 1;
                                    c.attrs.push(("val", new));
                                }
                                Ok(Formula::Left) => left += 1,
                                Err(e) => wrong.extend(e),
                            }
                        }
                    }
                    _ => {}
                }
                for (of, key, most) in TEXTS.iter().filter(|t| t.0 == at.name) {
                    let Some(old) = attr(at.attrs, key).filter(|t| t.contains("{{")) else {
                        continue;
                    };
                    match in_text(filler, &unescape_x(&old), &path, &[]) {
                    Ok(new) if utf16_len(&new) <= *most => {
                        count += 1;
                        let new = patch::coded(&lines(&new)).replace('\n', "_x000a_");
                        c.attrs.push((key, new));
                    }
                    Ok(new) => wrong.push(Wrong {
                        path: path.clone(),
                        message: format!(
                            "filled, the text \"{key}\" of a {} has {} characters; it holds {most}",
                            if *of == "hyperlink" { "link" } else { "rule for input" },
                            utf16_len(&new)
                        ),
                        hint: None,
                    }),
                    Err(e) => wrong.extend(e),
                }
                }
                c
            })
            .map_err(|e| format!("the part {part} cannot be read: {e}"))?;
        self.wrong(wrong);
        if left > 0 {
            self.warn(
                &rules,
                format!("{left} formula(s) of rules hold two braces that Heseb does not fill"),
                Some("in a formula placeholders are filled in texts, such as \"{{name}}\"".into()),
            );
        }
        if let Some(new) = new {
            let cells = sheet_cells(self.sheets[si].as_ref());
            self.book.pkg.write(&part, new.into_bytes());
            self.sheets[si] = Some(self.book.sheet_again(si, cells)?);
        }
        Ok(count)
    }

    /// Fills the addresses the links of a sheet and its drawing lead to.
    fn fill_links(&mut self, filler: &mut Filler, si: usize, path: &str) -> Result<usize, String> {
        let home = self.book.sheets[si].part.clone();
        let path = format!("{path}/links");
        let mut parts = vec![home.clone()];
        for (_, kind, target) in relationships(&mut self.book.pkg, &home)? {
            if kind.ends_with("/drawing") && !parts.contains(&target) {
                parts.push(target);
            }
        }
        let mut count = 0usize;
        for part in parts {
            let rels = crate::package::rels_of(&part);
            if !self.book.pkg.has(&rels) {
                continue;
            }
            let text = self.book.pkg.read_text(&rels)?;
            let mut wrong = Vec::new();
            let new = patch::map_elements(&text, &mut |at| {
                let link = at.name == "Relationship"
                    && attr(at.attrs, "TargetMode").as_deref() == Some("External")
                    && attr(at.attrs, "Type").is_some_and(|t| t.ends_with("/hyperlink"));
                let Some(old) = attr(at.attrs, "Target").filter(|_| link) else {
                    return Change::default();
                };
                let old = with_braces(&old);
                if !old.contains("{{") {
                    return Change::default();
                }
                match address(filler, &old, &path) {
                    Ok(new) => {
                        count += 1;
                        Change::attr("Target", new)
                    }
                    Err(e) => {
                        wrong.extend(e);
                        Change::default()
                    }
                }
            })
            .map_err(|e| format!("the part {rels} cannot be read: {e}"))?;
            self.wrong(wrong);
            if let Some(new) = new {
                self.book.pkg.write(&rels, new.into_bytes());
            }
        }
        Ok(count)
    }

    /// Fills what the file says of itself: its title, its subject and so on,
    /// also under names of its own.
    fn fill_properties(&mut self, filler: &mut Filler) -> Result<usize, String> {
        let mut count = 0usize;
        for (_, kind, part) in relationships(&mut self.book.pkg, "")? {
            let own = kind.ends_with("/custom-properties");
            if !(own
                || kind.ends_with("/core-properties")
                || kind.ends_with("/extended-properties"))
                || !self.book.pkg.has(&part)
            {
                continue;
            }
            let text = self.book.pkg.read_text(&part)?;
            if !text.contains("{{") {
                continue;
            }
            let mut wrong = Vec::new();
            let new = patch::map_elements(&text, &mut |at| {
                let holds = if own {
                    matches!(at.name, "lpwstr" | "lpstr")
                } else {
                    at.depth == 1
                };
                let old = at
                    .text
                    .filter(|t| holds && t.contains("{{"))
                    .map(|t| unescape_x(&unescape(t)));
                let Some(old) = old else {
                    return Change::default();
                };
                match in_text(filler, &old, "/fill/properties", &[]) {
                    Ok(new) => {
                        count += 1;
                        let odd = |c: char| c < ' ' && c != '\n' && c != '\t';
                        Change::text(Some(lines(&new).replace(odd, " ")))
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
            }
        }
        Ok(count)
    }

    /// Fills notes, text boxes and diagrams of a sheet and the titles of its
    /// charts.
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
                    "drawing" | "chartUserShapes" | "comments" | "threadedComment" => true,
                    "chart" | "chartEx" | "diagramData" | "diagramDrawing" => drawing,
                    "vmlDrawing" | "ctrlProp" => !drawing,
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
                    continue;
                }
                let mut wrong = Vec::new();
                let place = match kind {
                    "chart" | "chartEx" => "charts",
                    "comments" | "threadedComment" => "notes",
                    "diagramData" | "diagramDrawing" => "diagrams",
                    "vmlDrawing" | "ctrlProp" => "buttons",
                    _ => "drawings",
                };
                let path = format!("{path}/{place}");
                // The braces may stand in two pieces.
                if !text.contains('{') {
                    todo.push((target, true));
                    continue;
                }
                let bad = |e: XmlError| format!("the part {target} cannot be read: {e}");
                let new = match kind {
                    "threadedComment" => filled_threads(filler, &text, &path, &mut wrong),
                    "ctrlProp" => filled_items(filler, &text, &path, &mut wrong),
                    "vmlDrawing" => {
                        let (new, n, elsewhere) = filled_buttons(filler, &text, &path, &mut wrong);
                        *notes += usize::from(elsewhere);
                        Ok(new.map(|new| (new, n)))
                    }
                    _ => filled_part(filler, &text, &path, kind == "comments", &mut wrong),
                }
                .map_err(bad)?;
                let mut now = new;
                if matches!(kind, "drawing" | "chart" | "chartEx" | "chartUserShapes") {
                    let of = now.as_ref().map_or(&text, |n| &n.0);
                    let more = filled_words(filler, of, &path, &mut wrong).map_err(bad)?;
                    if let Some((new, n)) = more {
                        now = Some((new, n + now.map_or(0, |n| n.1)));
                    }
                }
                self.wrong(wrong);
                if let Some((new, n)) = now {
                    count += n;
                    self.book.pkg.write(&target, new.into_bytes());
                }
                todo.push((target, true));
            }
        }
        Ok(count)
    }
}

fn sheet_cells(sheet: Option<&SheetIndex>) -> usize {
    sheet.map_or(0, |s| s.cells.len())
}

/// The formulas cells of a sheet share that hold two braces.
fn groups_that_ask(sheet: &SheetIndex) -> HashSet<u32> {
    let ask = |c: &CellIx| {
        let f = c.formula.as_ref()?;
        match f.kind {
            FormulaKind::SharedMaster { group, .. } => f.text.contains("{{").then_some(group),
            _ => None,
        }
    };
    sheet.cells.iter().filter_map(ask).collect()
}

/// Where a formula stands, and how it is calculated.
pub(super) fn source_of(sheet: &SheetIndex, c: &CellIx, key: Key) -> Source {
    let array = c
        .formula
        .as_ref()
        .is_some_and(|f| matches!(f.kind, FormulaKind::Array { .. }));
    let more = attr(sheet.slice(c.attrs), "cm")
        .filter(|_| array)
        .and_then(|v| v.trim().parse().ok());
    Source {
        cell: Some(key),
        array,
        more,
    }
}

/// Comments people answer to each other, filled. They name people by how
/// many characters stand before the name.
fn filled_threads(
    filler: &mut Filler,
    xml: &str,
    path: &str,
    wrong: &mut Vec<Wrong>,
) -> Result<Option<(String, usize)>, XmlError> {
    // Where people are named in each comment, as Excel counts characters.
    let mut named: Vec<Vec<(usize, usize)>> = Vec::new();
    patch::map_elements(xml, &mut |at| {
        let n = |k: &str| attr(at.attrs, k).and_then(|v| v.trim().parse::<usize>().ok());
        match at.name {
            "threadedComment" => named.push(Vec::new()),
            "mention" => {
                if let (Some(l), Some(a), Some(b)) =
                    (named.last_mut(), n("startIndex"), n("length"))
                {
                    l.push((a, b));
                }
            }
            _ => {}
        }
        Change::default()
    })?;
    let mut named = named.into_iter();
    let mut moved: Vec<(usize, usize)> = Vec::new();
    let mut count = 0usize;
    let out = patch::map_elements(xml, &mut |at| match at.name {
        "threadedComment" => {
            moved = named
                .next()
                .unwrap_or_default()
                .into_iter()
                .map(|(a, _)| (a, a))
                .collect();
            Change::default()
        }
        "text" if at.parent == "threadedComment" => {
            let Some(old) = at.text.map(unescape).filter(|t| t.contains("{{")) else {
                return Change::default();
            };
            // Filled piece by piece between the names.
            let mut cuts: Vec<usize> = moved.iter().map(|m| m.0).collect();
            cuts.sort_unstable();
            cuts.dedup();
            let (mut new, mut long) = (String::new(), 0usize);
            let mut rest: &str = &old;
            let mut at16 = 0usize;
            let mut places = HashMap::new();
            // Counted as written: with line breaks of one sign and no
            // signs that steer.
            let odd = |c: char| c < ' ' && c != '\n' && c != '\t';
            for cut in cuts.into_iter().chain([usize::MAX]) {
                let mut end = rest.len();
                for (i, c) in rest.char_indices() {
                    if at16 >= cut {
                        end = i;
                        break;
                    }
                    at16 += c.len_utf16();
                }
                match in_text(filler, &rest[..end], path, &[]) {
                    Ok(t) => {
                        let t = lines(&t).replace(odd, " ");
                        long += utf16_len(&t);
                        new.push_str(&t);
                    }
                    Err(e) => {
                        wrong.extend(e);
                        return Change::default();
                    }
                }
                rest = &rest[end..];
                places.insert(cut, long);
            }
            for m in &mut moved {
                m.1 = places.get(&m.0).copied().unwrap_or(m.0);
            }
            count += 1;
            Change::text(Some(new))
        }
        "mention" => {
            let old = attr(at.attrs, "startIndex").and_then(|v| v.trim().parse::<usize>().ok());
            let to = old.and_then(|o| moved.iter().find(|m| m.0 == o && m.0 != m.1));
            to.map_or_else(Change::default, |m| {
                Change::attr("startIndex", m.1.to_string())
            })
        }
        _ => Change::default(),
    })?;
    Ok(out.map(|o| (o, count)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filler() -> Filler {
        let words = serde_json::json!({ "data": { "n": "Ann & Bob", "e": "\u{1f600}" } });
        let bounds = filling::bounds(&crate::Limits::default());
        Filler::new(&words, None, &bounds).expect("words")
    }

    #[test]
    fn people_named_in_comments_stay_where_they_are_named() {
        let xml = "<x><threadedComment ref=\"A1\"><text>{{n}}, @Eve and @{{e}} {{n}}</text><mentions><mention mentionId=\"1\" startIndex=\"7\" length=\"4\"/><mention mentionId=\"2\" startIndex=\"16\" length=\"1\"/></mentions></threadedComment><threadedComment><text>{{n}}</text></threadedComment></x>";
        let mut wrong = Vec::new();
        let (out, n) = filled_threads(&mut filler(), xml, "/x", &mut wrong)
            .expect("xml")
            .expect("a change");
        assert!(wrong.is_empty(), "{wrong:?}");
        assert_eq!(n, 2);
        assert!(
            out.contains("<text>Ann &amp; Bob, @Eve and @\u{1f600} Ann &amp; Bob</text>"),
            "{out}"
        );
        assert!(out.contains("startIndex=\"11\""), "{out}");
        assert!(out.contains("startIndex=\"20\""), "{out}");
    }

    #[test]
    fn people_are_named_where_they_stand_after_line_breaks() {
        let words = serde_json::json!({ "data": { "n": "a\r\nb\r\nc" } });
        let bounds = filling::bounds(&crate::Limits::default());
        let mut filler = Filler::new(&words, None, &bounds).expect("words");
        let xml = "<x><threadedComment ref=\"A1\"><text>{{n}} @Eve</text><mentions><mention mentionId=\"1\" startIndex=\"6\" length=\"4\"/></mentions></threadedComment></x>";
        let mut wrong = Vec::new();
        let (out, _) = filled_threads(&mut filler, xml, "/x", &mut wrong)
            .expect("xml")
            .expect("a change");
        assert!(out.contains("<text>a\nb\nc @Eve</text>"), "{out}");
        // "a\nb\nc " has six signs before the name.
        assert!(out.contains("startIndex=\"6\""), "{out}");
    }

    #[test]
    fn the_texts_of_diagrams_are_filled() {
        let xml = "<dgm:dataModel><dgm:pt><dgm:t><a:p><a:r><a:rPr b=\"1\"/><a:t>Hi {{</a:t></a:r><a:r><a:t>n}}!</a:t></a:r></a:p></dgm:t></dgm:pt></dgm:dataModel>";
        let mut wrong = Vec::new();
        let (out, n) = filled_part(&mut filler(), xml, "/x", false, &mut wrong)
            .expect("xml")
            .expect("a change");
        assert_eq!(n, 1);
        assert!(out.contains("<a:t>Hi Ann &amp; Bob</a:t>"), "{out}");
        assert!(out.contains("<a:t>!</a:t>"), "{out}");
    }

    #[test]
    fn braces_in_addresses() {
        for (a, b) in [
            (
                "https://a.org/%7B%7Bx%20%7C%20y%7D%7D/z",
                "https://a.org/{{x | y}}/z",
            ),
            ("https://a.org/%7b%7bx", "https://a.org/{{x"),
            ("https://a.org/%7B/%20", "https://a.org/%7B/%20"),
        ] {
            assert_eq!(with_braces(a), b);
        }
    }
}
