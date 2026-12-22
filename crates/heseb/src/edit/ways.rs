//! What a workbook holds that reaches out of it or runs something: looked for
//! in every part of the file, not only where Heseb changes something. Heseb
//! itself follows and runs none of it, but Excel may, once the file is opened.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde_json::{Value as Json, json};

use super::roomy_limits;
use crate::addr::{CellRef, MAX_COLS, MAX_ROWS, quote_sheet};
use crate::book::{
    Book, Outside, calls_in_cell, calls_out, is_known_kind, outside_kind, sheets_in, unescape_x,
};
use crate::formula::ast::Expr;
use crate::formula::check::{
    calls_unknown, first_way_out, gives_function, hands_over, is_inside, name_key, places, ways_out,
};
use crate::formula::functions;
use crate::formula::parse::{MAX_FORMULA_LEN, parse_stored, strip_prefixes};
use crate::package::{is_external, leads_away, resolve};
use crate::xml::{Attrs, Reader, Token, attr, line_ends, local, loosely_in_one_piece, unescape};
use crate::{Error, Limits, Problem};

/// The most that is named one by one; the rest is counted.
const MOST: usize = 100;
/// How many of these are kept for what is not a formula in a cell, so that
/// many formulas do not hide it.
const MOST_PARTS: usize = 50;

/// Something that reaches out of the workbook or runs something.
struct Found {
    what: String,
    place: String,
    hint: String,
}

/// All of it.
#[derive(Default)]
pub(super) struct Ways {
    /// In parts, names and rules.
    parts: Vec<Found>,
    parts_count: usize,
    /// In cells.
    cells: Vec<Found>,
    cells_count: usize,
}

const TAKE_OUT: &str =
    "take it out in Excel, or allow it if the workbook comes from somebody you trust";

fn short(name: &str) -> String {
    let mut out: String = name.chars().take(80).collect();
    if out.len() < name.len() {
        out.push('…');
    }
    out
}

impl Ways {
    fn part(&mut self, what: &str, place: String) {
        self.with_hint(what, place, TAKE_OUT.into());
    }

    fn with_hint(&mut self, what: &str, place: String, hint: String) {
        self.parts_count += 1;
        if self.parts.len() < MOST {
            self.parts.push(Found {
                what: what.to_owned(),
                place,
                hint,
            });
        }
    }

    fn cell(&mut self, what: &str, sheet: &str, at: CellRef) {
        self.cells_count += 1;
        if self.cells.len() < MOST {
            let one = json!({ short(sheet): { at.to_string(): null } });
            self.cells.push(Found {
                what: what.to_owned(),
                place: format!("{}!{at}", quote_sheet(&short(sheet))),
                hint: format!("take it out with the change: \"cells\": {one}"),
            });
        }
    }

    /// Those that are named, and how many are not.
    fn named(&self) -> (impl Iterator<Item = &Found>, usize) {
        let cells = self
            .cells
            .len()
            .min(MOST - self.parts.len().min(MOST_PARTS));
        let parts = self.parts.len().min(MOST - cells);
        let rest = self.parts_count + self.cells_count - parts - cells;
        (self.parts[..parts].iter().chain(&self.cells[..cells]), rest)
    }

    /// As problems, or as warnings where it is allowed.
    fn problems(&self, closed: bool) -> Vec<Problem> {
        let then = if closed {
            "; what reaches out of the workbook or runs something is switched off here"
        } else {
            ", which reaches out of it or runs something once it is opened or clicked"
        };
        let (named, rest) = self.named();
        let mut out: Vec<Problem> = named
            .map(|f| Problem {
                path: String::new(),
                message: format!("the workbook holds {} in {}{then}", f.what, f.place),
                hint: Some(f.hint.clone()),
            })
            .collect();
        if rest > 0 {
            out.push(Problem {
                path: String::new(),
                message: format!("the workbook holds {rest} more like these"),
                hint: Some("inspect counts them under \"outside\"".into()),
            });
        }
        out
    }

    /// For `inspect`: what and where, and how many are not listed.
    pub(super) fn listed(&self) -> (Json, usize) {
        let (named, rest) = self.named();
        let all = named.map(|f| json!({ "what": f.what, "where": f.place }));
        (all.collect(), rest)
    }

    /// Adds to the counts of `inspect` what they do not have.
    pub(super) fn add_to(&self, outside: &mut Outside) {
        let mut more: BTreeMap<&str, usize> = BTreeMap::new();
        for f in self.parts.iter().chain(&self.cells) {
            *more.entry(&f.what).or_default() += 1;
        }
        for (what, n) in more {
            let known = |k: &String| what.contains(k.as_str());
            if !outside.keys().any(known) {
                outside.insert(what.to_owned(), n);
            }
        }
    }
}

/// Looks through a workbook that was changed. Where nothing may reach out it
/// is refused if anything does; else there is a warning for each.
pub(super) fn judge(xlsx: &[u8], limits: &Limits) -> Result<Vec<Problem>, Error> {
    let mut book = Book::open(xlsx, &roomy_limits(limits, xlsx.len())).map_err(Error::Input)?;
    let found = look(&mut book, limits.closed).problems(limits.closed);
    if limits.closed && !found.is_empty() {
        return Err(Error::Invalid(found));
    }
    Ok(found)
}

/// The names of the workbook that count on a sheet, or for the whole workbook.
struct Names<'n> {
    all: &'n HashMap<String, bool>,
    sheet: Option<&'n str>,
    /// All sheets, in small letters.
    sheets: &'n HashSet<String>,
}

/// Whether the name of a sheet ends like that of a file. Many a sheet that is
/// gone was called "Jan. 2024".
fn is_file(name: &str) -> bool {
    let ending = name
        .trim_end()
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase());
    ending.is_some_and(|e| {
        e.starts_with("xl") && e.len() <= 4
            || matches!(
                &*e,
                "accdb"
                    | "csv"
                    | "dbf"
                    | "dif"
                    | "htm"
                    | "html"
                    | "iqy"
                    | "mdb"
                    | "ods"
                    | "odc"
                    | "ots"
                    | "prn"
                    | "slk"
                    | "tsv"
                    | "txt"
                    | "xml"
            )
    })
}

/// Whether a text names a sheet that is not there, and whether what it names
/// looks like a file: `'x.xlsx'!Name` is a name of another workbook.
fn gone(text: &str, sheets: &HashSet<String>) -> (bool, bool) {
    let (mut any, mut file) = (false, false);
    sheets_in(text, &mut |s| {
        if !sheets.contains(&s.to_lowercase()) {
            any = true;
            file |= is_file(s);
        }
    });
    (any, file)
}

impl Names<'_> {
    /// Whether there is such a name, and whether it stands for a function.
    fn get(&self, name: &str) -> Option<bool> {
        let own = self
            .sheet
            .and_then(|_| self.all.get(&name_key(name, self.sheet)));
        let all = || self.all.get(&name_key(name, None));
        // A sheet may stand in front of a name of the whole workbook.
        let bare = || self.all.get(&name_key(name.rsplit_once('!')?.1, None));
        own.or_else(all).or_else(bare).copied()
    }

    /// Whether a word in a formula means a name of the workbook and not the
    /// function that is called like it.
    fn means(&self, word: &str, called: &Called<'_>) -> bool {
        let Some(function) = self.get(word) else {
            return false;
        };
        let is_function = functions::runs(word).is_some()
            || functions::reaches_out(word).is_some()
            || word == "HYPERLINK";
        if !is_function || !called.has(word) {
            return true;
        }
        function && !matches!(word, "CALL" | "REGISTER" | "REGISTER.ID")
    }
}

/// The words of a formula with a parenthesis behind them, in capitals.
struct Called<'f> {
    formula: &'f str,
    words: OnceCell<HashSet<String>>,
}

impl<'f> Called<'f> {
    fn new(formula: &'f str) -> Self {
        Self {
            formula,
            words: OnceCell::new(),
        }
    }

    fn has(&self, word: &str) -> bool {
        let words = self.words.get_or_init(|| {
            let in_word = |c: char| c.is_alphanumeric() || matches!(c, '.' | '_' | '\\' | '?');
            let mut out = HashSet::new();
            let mut rest = self.formula;
            while let Some(at) = rest.find(in_word) {
                rest = &rest[at..];
                let end = rest.find(|c| !in_word(c)).unwrap_or(rest.len());
                if rest[end..].trim_start().starts_with('(') {
                    out.insert(strip_prefixes(&rest[..end]).to_ascii_uppercase());
                }
                rest = &rest[end..];
            }
            out
        });
        words.contains(word)
    }
}

/// Reads a formula of the file. Some that are stored are none by themselves:
/// several areas side by side, and what is left of references to a sheet
/// that is gone. The marks of newer functions do not count for its length.
fn read(formula: &str) -> Option<Expr> {
    const MOST_BYTES: usize = 4 * MAX_FORMULA_LEN;
    if formula.len() > MOST_BYTES {
        return None;
    }
    if let Ok(e) = parse_stored(formula) {
        return Some(e);
    }
    // The errors only newer programs know.
    let mut whole = formula.to_owned();
    for newer in [
        "#BLOCKED!",
        "#BUSY!",
        "#CONNECT!",
        "#EXTERNAL!",
        "#FIELD!",
        "#GETTING_DATA",
        "#PYTHON!",
        "#UNKNOWN!",
    ] {
        whole = whole.replace(newer, "#N/A");
    }
    let whole = on_this_sheet(&whole).replace(":#REF!", "");
    let mut tidy = String::with_capacity(whole.len() + 2);
    let mut rest = &*whole;
    while let Some(at) = rest.find("#REF!") {
        let (before, after) = rest.split_at(at + 5);
        tidy.push_str(before);
        let after = after.trim_start_matches("#REF!");
        let end = after
            .find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '$' | ':'))
            .unwrap_or(after.len());
        rest = if after[end..].trim_start().starts_with('(') {
            after
        } else {
            &after[end..]
        };
    }
    tidy.push_str(rest);
    let tidy = tidy.replace("_xlfn.", "").replace("_xlws.", "");
    parse_stored(&format!("({tidy})")).ok()
}

/// A formula without the ! that means the sheet at hand in a name, as in
/// `!$A$1`.
fn on_this_sheet(formula: &str) -> String {
    let mut out = String::with_capacity(formula.len());
    let mut before = None;
    for c in formula.chars() {
        let belongs = |b: char| b.is_alphanumeric() || matches!(b, '_' | '.' | '\'' | ']' | '?');
        if c != '!' || before.is_some_and(belongs) {
            out.push(c);
        }
        before = Some(c);
    }
    out
}

/// Where a formula stands.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// In a cell or a rule of a sheet, or a column of a table.
    Cell,
    /// In a defined name.
    Name,
    /// In another part, such as a chart.
    Part,
}

/// What a formula of the file does to reach out of the workbook, or to run
/// something. A link to a page or to a place in the workbook is neither.
/// With `closed`, what cannot be told counts as well.
fn way(formula: &str, names: &Names<'_>, kind: Kind, closed: bool) -> Option<String> {
    let formula = formula.trim();
    let formula = formula.strip_prefix('=').unwrap_or(formula);
    // [0]!Name is a name of this workbook.
    let formula = &*formula.replace("[0]!", "");
    let strict = closed && kind != Kind::Part && !formula.is_empty();
    // Few formulas hold such a word at all. Where nothing may reach out, all
    // are parsed; else only these.
    let (gone_any, gone_file) = gone(formula, names.sheets);
    let hit = calls_out(formula).is_some()
        || gone_file
        || [&b"DUMMYFUNCTION"[..], b"_XLETA."].iter().any(|mark| {
            let mut all = formula.as_bytes().windows(mark.len());
            all.any(|w| w.eq_ignore_ascii_case(mark))
        });
    if !hit && !strict {
        return None;
    }
    let called = Called::new(formula);
    let has = |n: &str| names.means(n, &called);
    let is_function = |n: &str| names.get(n) == Some(true);
    let parsed = read(formula);
    let ways: Vec<String> = match &parsed {
        Some(e) => {
            let mut ways: Vec<String> = match kind {
                // In a name, RUN and its like may well be the functions.
                Kind::Name => (first_way_out(e, formula, &has).into_iter())
                    .map(str::to_owned)
                    .collect(),
                _ => (ways_out(e, formula, &has).into_iter())
                    .map(str::to_owned)
                    .collect(),
            };
            if ways.is_empty() && places(e).iter().any(|p| gone(p, names.sheets).1) {
                ways.push("HYPERLINK".into());
            }
            if ways.is_empty()
                && strict
                && (hands_over(e) || calls_unknown(e, formula, &is_function))
            {
                ways.push(
                    "a function Heseb does not know, such as one of an add-in or a macro,".into(),
                );
            }
            ways
        }
        None => {
            let mut seen = Outside::new();
            calls_in_cell(formula, &[], &mut seen);
            let own =
                |what: &str| kind != Kind::Name && functions::runs(what).is_some() && has(what);
            seen.retain(|what, _| !own(what));
            // Where the link leads cannot be told.
            let link = seen.remove("HYPERLINK").is_some();
            if !seen.is_empty() {
                seen.into_keys().collect()
            } else if link {
                vec!["HYPERLINK, in a formula Heseb cannot read,".into()]
            } else if strict {
                vec!["a formula Heseb cannot read".into()]
            } else {
                Vec::new()
            }
        }
    };
    if !ways.is_empty() {
        return Some(ways.join(" and "));
    }
    if gone_file {
        return Some("references to other workbooks".into());
    }
    (gone_any && strict).then(|| "a reference to a sheet that is not there".into())
}

/// Which names of the workbook hold a function, by how they are kept.
fn functions_in(book: &Book<'_>, sheets: &[String]) -> HashMap<String, bool> {
    let mut out: HashMap<String, bool> = HashMap::new();
    let mut used_by: HashMap<String, Vec<String>> = HashMap::new();
    let mut open: Vec<String> = Vec::new();
    for n in &book.names {
        let sheet = n.scope.and_then(|s| sheets.get(s)).map(String::as_str);
        let key = name_key(&n.name, sheet);
        out.insert(key.clone(), false);
        let refers = n.refers.trim();
        let Some(body) = read(refers.strip_prefix('=').unwrap_or(refers)) else {
            continue;
        };
        match gives_function(&body) {
            None => open.push(key),
            // One that stands for another holds what that holds.
            Some(others) => {
                for other in others {
                    if sheet.is_some() {
                        let own = name_key(other, sheet);
                        used_by.entry(own).or_default().push(key.clone());
                    }
                    let all = name_key(other, None);
                    used_by.entry(all).or_default().push(key.clone());
                }
            }
        }
    }
    while let Some(key) = open.pop() {
        if let Some(is @ false) = out.get_mut(&key) {
            *is = true;
            open.extend(used_by.remove(&key).unwrap_or_default());
        }
    }
    out
}

/// The text of a part. Excel writes queries in UTF-16.
fn decoded(data: Vec<u8>) -> Option<String> {
    let wide = |from_le: bool| {
        let units = data.as_chunks::<2>().0.iter().map(|b| {
            if from_le {
                u16::from_le_bytes(*b)
            } else {
                u16::from_be_bytes(*b)
            }
        });
        let text: Result<String, _> = char::decode_utf16(units).collect();
        text.ok()
            .map(|t| t.trim_start_matches('\u{feff}').to_owned())
    };
    // Another encoding may hide words behind other bytes.
    const MOST_HEAD: usize = 4096;
    let from = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data);
    let head = from.get(..5).is_some_and(|h| h == b"<?xml");
    let end = from.iter().take(MOST_HEAD).position(|b| *b == b'>');
    if head && end.is_none() {
        return None;
    }
    let head = String::from_utf8_lossy(&from[..end.filter(|_| head).unwrap_or(0)]);
    if let Some((_, said)) = head.to_ascii_lowercase().split_once("encoding") {
        let said =
            said.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '=' | '"' | '\''));
        let plain = [
            "utf-8",
            "utf8",
            "us-ascii",
            "ascii",
            "iso-8859-1",
            "windows-1252",
        ];
        let end = said.find(['"', '\'']).unwrap_or(said.len());
        let said = said[..end].trim();
        if !plain.contains(&said) {
            return None;
        }
        // One byte for each sign; those of the program itself are no matter.
        if matches!(said, "iso-8859-1" | "windows-1252") && std::str::from_utf8(&data).is_err() {
            let sign = |b: &u8| {
                if (0x80..0xa0).contains(b) {
                    '?'
                } else {
                    char::from(*b)
                }
            };
            return Some(data.iter().map(sign).collect());
        }
    }
    match data.get(..2) {
        Some([0xff, 0xfe] | [b'<', 0]) => wide(true),
        Some([0xfe, 0xff] | [0, b'<']) => wide(false),
        _ => String::from_utf8(data).ok(),
    }
}

/// Where a start tag ends: a > in quotes does not count, unless the quotes
/// are not sound.
fn end_of_tag(piece: &str) -> Option<usize> {
    let mut quote = None;
    let end = piece.bytes().position(|b| {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if matches!(b, b'"' | b'\'') => quote = Some(b),
            None => return b == b'>',
        }
        false
    });
    end.or_else(|| piece.find('>'))
}

/// The attributes of a piece that begins with a tag, in small letters. It
/// need not be sound.
fn loose_attrs(piece: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let end = end_of_tag(piece).unwrap_or(piece.len());
    let space = |c: char| c.is_whitespace() || c == '/';
    let mut rest = piece[..end].split_once(space).map_or("", |(_, r)| r);
    loop {
        rest = rest.trim_start_matches(space);
        let Some(stop) = rest.find(|c| space(c) || c == '=').or(Some(rest.len())) else {
            return out;
        };
        if rest.is_empty() {
            return out;
        }
        let name = &rest[..stop];
        rest = rest[stop..].trim_start();
        let Some(value) = rest.strip_prefix('=').map(str::trim_start) else {
            out.push((name, ""));
            continue;
        };
        let (value, after) = match value.chars().next() {
            Some(q @ ('"' | '\'')) => value[1..].split_once(q).unwrap_or((&value[1..], "")),
            _ => value.split_once(char::is_whitespace).unwrap_or((value, "")),
        };
        out.push((name, value));
        rest = after;
    }
}

/// Whether a piece begins with the end of a style element.
fn closes_style(piece: &str) -> bool {
    let name = piece[1..].split(|c: char| c.is_whitespace() || c == '>');
    name.into_iter().next().map(local) == Some("style")
}

/// What a picture in SVG holds of styles: its attributes, and the text of its
/// style elements. `text` is in small letters.
fn styles(text: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for piece in text.split('<') {
        let name = piece.split(|c: char| c.is_whitespace() || matches!(c, '>' | '/'));
        let name = local(name.into_iter().next().unwrap_or(""));
        for (_, value) in loose_attrs(piece) {
            out.push_str(&unescape(value));
            out.push('\n');
        }
        inside |= name == "style";
        inside &= !(piece.starts_with('/') && closes_style(piece));
        if inside {
            let from = end_of_tag(piece).map_or(0, |e| e + 1);
            out.push_str(&unescape(&piece[from..]));
        }
    }
    out
}

/// The signs of a style as they are meant: `\\75rl(` is `url(`.
fn style_signs(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('\\') {
        out.push_str(before);
        let digits = after.bytes().take(6).take_while(u8::is_ascii_hexdigit);
        let digits = digits.count();
        let sign = u32::from_str_radix(&after[..digits], 16)
            .ok()
            .and_then(char::from_u32);
        out.extend(sign);
        rest = &after[digits..];
        if digits > 0 {
            rest = rest.strip_prefix(char::is_whitespace).unwrap_or(rest);
        }
    }
    out.push_str(rest);
    out
}

/// A style without its comments.
fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("/*") {
        out.push_str(before);
        rest = after.split_once("*/").map_or("", |(_, r)| r);
    }
    out.push_str(rest);
    out
}

/// Whether a style loads something from outside. `text` is in small letters.
fn style_loads(text: &str) -> bool {
    ["@import", "image-set(", "cross-fade("]
        .iter()
        .any(|w| text.contains(w))
        || ["url(", "src(", "image("].iter().any(|word| {
            (text.match_indices(word)).any(|(at, _)| {
                let to = text[at + word.len()..].trim_start_matches(|c: char| {
                    c.is_whitespace() || matches!(c, '"' | '\'' | '(')
                });
                let to: String = to.chars().take(200).collect();
                leads_away(&to) && !is_picture_data(&to)
            })
        })
}

/// Whether an address holds a picture or a font itself, and not one that may
/// lead further, such as another picture in SVG.
fn is_picture_data(to: &str) -> bool {
    to.strip_prefix("data:").is_some_and(|data| {
        // One whose kind is not to be seen may be anything.
        let Some((kind, _)) = data.split_once(',') else {
            return false;
        };
        let further = ["svg", "xml", "html", "script", "text", "css"];
        !further.iter().any(|w| kind.contains(w))
    })
}

/// The most a picture may grow by what stands for something else in it.
const MOST_GROWN: usize = 4;
/// The longest name of an entity that is looked for.
const LONGEST: usize = 100;

/// A picture with what its entities stand for, which is the address of a kind
/// of element with some programs. `None` if they are anything else.
fn without_entities(text: &str) -> Option<String> {
    let mut known: HashMap<&str, &str> = HashMap::new();
    let mut from = 0;
    while let Some(at) = text[from..].find("<!ENTITY") {
        let rest = text[from + at + 8..].trim_start();
        let (name, rest) = rest.split_once(char::is_whitespace)?;
        let rest = rest.trim_start();
        let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (value, rest) = rest[1..].split_once(quote)?;
        let plain =
            |c: char| c.is_ascii_graphic() && !matches!(c, '<' | '>' | '&' | '%' | '"' | '\'');
        if name.starts_with('%')
            || name.len() >= LONGEST
            || value.len() > 200
            || !value.chars().all(plain)
        {
            return None;
        }
        // The first counts.
        known.entry(name).or_insert(value);
        from = text.len() - rest.len();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = &text[from..];
    let most = text
        .len()
        .saturating_mul(MOST_GROWN)
        .saturating_add(1 << 16);
    while let Some((before, after)) = rest.split_once('&') {
        out.push_str(before);
        let end = after.bytes().take(LONGEST).position(|b| b == b';');
        let value = end.and_then(|e| known.get(&after[..e]));
        rest = match (value, end) {
            (Some(value), Some(end)) => {
                out.push_str(value);
                &after[end + 1..]
            }
            _ => {
                out.push('&');
                after
            }
        };
        if out.len() > most {
            return None;
        }
    }
    out.push_str(rest);
    Some(out)
}

/// Whether a text is a picture in SVG, or has one in it.
fn holds_svg(text: &str) -> bool {
    text.contains("svg")
        && (text.split('<').skip(1)).any(|p| {
            let name = p.split(|c: char| c.is_whitespace() || matches!(c, '>' | '/'));
            name.into_iter().next().map(local) == Some("svg")
        })
}

/// What the outermost element of a part says it is, whatever leads to it.
fn root_kind(name: &str) -> Option<&'static str> {
    Some(match name {
        "connections" | "queryTable" => "data connections",
        "externalLink" => "links to other workbooks or programs",
        "webextension" | "taskpanes" => "add-ins",
        "macrosheet" | "dialogsheet" => "macros",
        "customUI" => "buttons of its own",
        _ => return None,
    })
}

/// What the type of a part says it is.
fn type_kind(kind: &str) -> Option<&'static str> {
    [
        ("vbaproject", "macros"),
        ("macrosheet", "macros"),
        ("dialogsheet", "macros"),
        ("activex", "controls"),
        ("oleobject", "embedded files"),
        ("externallink", "links to other workbooks or programs"),
        ("connections+xml", "data connections"),
        ("querytable+xml", "data connections"),
        ("webextension", "add-ins"),
        ("rdrichvaluewebimage", "pictures from the web"),
    ]
    .into_iter()
    .find_map(|(word, what)| kind.contains(word).then_some(what))
}

/// What in a tag of a picture in SVG runs something, or shows another page.
/// `piece` is in small letters.
fn runs_in_picture(piece: &str, name: &str) -> Option<&'static str> {
    if name == "script" {
        return Some("scripts");
    }
    if matches!(name, "iframe" | "object" | "embed" | "meta") {
        return Some("other parts from outside");
    }
    let attrs = loose_attrs(piece);
    if attrs.iter().any(|(n, _)| {
        n.strip_prefix("on")
            .is_some_and(|n| n.starts_with(|c: char| c.is_ascii_alphabetic()))
    }) {
        return Some("scripts");
    }
    // One that is moved to another address.
    let moved = |(n, v): &(&str, &str)| {
        *n == "attributename"
            && ["href", "src"]
                .iter()
                .any(|w| unescape(v).trim().ends_with(w))
    };
    attrs
        .iter()
        .any(moved)
        .then_some("other parts from outside")
}

/// What is known of the workbook while its parts are gone through.
struct Look<'b> {
    ways: Ways,
    closed: bool,
    sheets: &'b [String],
    names: &'b HashMap<String, bool>,
    known: &'b HashSet<String>,
    /// The sheet and the name of a table, by its part.
    tables: &'b HashMap<String, (usize, String)>,
    /// The parts in which something was found, and those that are something
    /// to be named as a whole.
    precise: HashSet<String>,
    whole: BTreeMap<String, String>,
    /// The names of the links to pages, by the part that has them.
    pages: HashMap<String, HashSet<String>>,
    /// All relationships, by the part that has them.
    ids: HashMap<String, HashSet<String>>,
}

/// An element that holds a formula.
struct Holder {
    depth: usize,
    /// Of a name: what it is called, and its sheet.
    name: Option<(String, Option<usize>)>,
    text: String,
    /// Whether another element that holds a formula stands in it, and whether
    /// one stands in it that does not.
    inner: bool,
    tags: bool,
}

impl Holder {
    fn new(depth: usize, name: Option<(String, Option<usize>)>) -> Self {
        Self {
            depth,
            name,
            text: String::new(),
            inner: false,
            tags: false,
        }
    }
}

impl Look<'_> {
    fn on(&self, sheet: Option<usize>) -> Names<'_> {
        Names {
            all: self.names,
            sheet: sheet.and_then(|s| self.sheets.get(s)).map(String::as_str),
            sheets: self.known,
        }
    }

    fn formula(&self, text: &str, sheet: Option<usize>, kind: Kind) -> Option<String> {
        let names = self.on(sheet);
        // Excel may write a sign as _x0057_: what that says counts as well.
        let signs = text.contains("_x").then(|| unescape_x(text));
        (signs.filter(|s| s != text))
            .and_then(|s| way(&s, &names, kind, self.closed))
            .or_else(|| way(text, &names, kind, self.closed))
    }

    /// What to say of a formula with elements in it: nobody can tell what
    /// Excel reads.
    fn odd(&self, tags: bool) -> Option<String> {
        (tags && self.closed).then(|| "a formula Heseb cannot read".into())
    }

    fn in_part(&mut self, what: &str, part: &str) {
        self.precise.insert(part.to_ascii_lowercase());
        self.ways.part(what, format!("the part {}", short(part)));
    }

    /// The relationships of a part.
    fn relations(
        &mut self,
        part: &str,
        text: &str,
        kind_of: &dyn Fn(&str) -> String,
    ) -> Result<(), String> {
        let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
        let folder = dir.get(..dir.len().saturating_sub(5)).unwrap_or("");
        let owner = format!("{folder}{}", file.get(..file.len() - 5).unwrap_or(""));
        let mut r = Reader::new(text);
        while let Some((t, _)) = r.next_token().map_err(|e| e.to_string())? {
            let Token::Start { name, attrs, .. } = t else {
                continue;
            };
            if local(name) != "Relationship" {
                continue;
            }
            let kind = attr(attrs, "Type").unwrap_or_default();
            let target = attr(attrs, "Target").unwrap_or_default();
            let id = attr(attrs, "Id").unwrap_or_default().trim().to_owned();
            let ids = self.ids.entry(owner.to_ascii_lowercase());
            ids.or_default().insert(id.clone());
            let external = is_external(attrs) || leads_away(&target);
            let old =
                owner.to_ascii_lowercase().ends_with(".vml") || kind_of(&owner).contains("vml");
            let what = match outside_kind(&kind, external, &target) {
                Some(what) => what,
                // Such a drawing has its links in itself, not here.
                None if external && old && leads_away(&target) => "other parts from outside".into(),
                None if (target.trim_start().strip_prefix('#'))
                    .is_some_and(|p| gone(p, self.known).1) =>
                {
                    self.in_part("links to files or programs", &owner);
                    continue;
                }
                None if self.closed && !external && !is_known_kind(&kind) => {
                    let what = format!("a relationship Heseb does not know, \"{}\",", short(&kind));
                    self.in_part(&what, part);
                    continue;
                }
                None => {
                    // A link to a page is one that is clicked, unless
                    // something else than a link makes use of it.
                    if external && leads_away(&target) {
                        let ids = self.pages.entry(owner.to_ascii_lowercase());
                        ids.or_default().insert(id);
                    }
                    continue;
                }
            };
            // The numbers of a chart, as another program may keep them, and
            // boxes to tick: what these run is said where they are drawn.
            let low = kind.to_ascii_lowercase();
            let harmless = low.ends_with("/package") && kind_of(&owner).contains("drawingml.chart")
                || low.ends_with("/ctrlprop");
            if !external && harmless {
                continue;
            }
            if external {
                self.precise.insert(owner.to_ascii_lowercase());
                let from = if owner.is_empty() {
                    "the file".to_owned()
                } else {
                    format!("the part {}", short(&owner))
                };
                self.ways
                    .part(&what, format!("{from}, to \"{}\"", short(&target)));
            } else {
                let to = resolve(&owner, &target).unwrap_or_else(|| target.into_owned());
                self.whole.insert(to, what);
            }
        }
        Ok(())
    }

    /// A drawing as older versions of Office have it. It need not be sound
    /// XML, so it is looked through as a text. So is a picture in SVG.
    fn old_drawing(&mut self, part: &str, text: &str, svg: bool) {
        let sheets_of_style = svg && text.to_ascii_lowercase().contains("<?xml-stylesheet");
        let text = loosely_in_one_piece(text);
        // What is said once for a picture, however often it is there.
        let mut once: BTreeSet<&str> = BTreeSet::new();
        let whole = text.to_ascii_lowercase();
        let entities = svg && whole.contains("<!entity");
        let plain = entities.then(|| without_entities(&text)).flatten();
        // Attributes that stand only in the kind of the document.
        if svg && whole.contains("<!attlist") {
            once.insert("something Heseb cannot read");
        }
        if entities
            && (plain.is_none()
                || whole.matches("<!entity").count() != text.matches("<!ENTITY").count())
        {
            once.insert("something Heseb cannot read");
        }
        let text = plain.as_deref().unwrap_or(&text);
        let low = text.to_ascii_lowercase();
        if svg {
            // The kind of the document, which for SVG lies with the W3C.
            let kinds = whole.find("<!doctype").is_some_and(|at| {
                let kind = whole[at..].split(['>', '[']).next().unwrap_or("");
                (kind.split(['"', '\'']).skip(1).step_by(2)).any(|to| {
                    let w3 = ["http://www.w3.org/", "https://www.w3.org/"];
                    leads_away(to) && !w3.iter().any(|w| to.starts_with(w))
                })
            });
            let style = style_signs(&styles(&low)).to_ascii_lowercase();
            if sheets_of_style
                || kinds
                || style_loads(&style)
                || style.contains("/*") && style_loads(&without_comments(&style))
            {
                once.insert("other parts from outside");
            }
        }
        // Each piece from one < to the next is a tag with the text behind it.
        let mut pieces = text.split('<').zip(low.split('<')).peekable();
        while let Some((piece, small)) = pieces.next() {
            let name = small.split(|c: char| c.is_whitespace() || matches!(c, '>' | '/'));
            let name = local(name.into_iter().next().unwrap_or(""));
            self.addresses(part, small, name, svg);
            if svg {
                once.extend(runs_in_picture(small, name));
            }
            if !name.starts_with("fmla") {
                continue;
            }
            let Some(end) = end_of_tag(piece) else {
                continue;
            };
            let formula = unescape(&piece[end + 1..]);
            if piece[..end].ends_with('/') {
                continue;
            }
            // Something may stand inside of it.
            let nested = pieces
                .peek()
                .is_some_and(|(next, _)| !next.starts_with('/'));
            if name == "fmlamacro" {
                if nested || !formula.trim().is_empty() {
                    self.in_part("macros", part);
                }
            } else if nested {
                self.in_part("a formula Heseb cannot read", part);
            } else if let Some(what) = self.formula(&formula, None, Kind::Part) {
                self.in_part(&what, part);
            }
        }
        for what in once {
            self.in_part(what, part);
        }
    }

    /// The addresses in a tag of an old drawing or a picture in SVG, which is
    /// in small letters.
    fn addresses(&mut self, part: &str, piece: &str, name: &str, svg: bool) {
        for (key, value) in loose_attrs(piece) {
            let word = local(key);
            // Also o:althref, formaction and the like.
            let ends = |all: &[&str]| all.iter().any(|w| word.ends_with(w));
            let address = ends(&["src", "href"])
                || svg
                    && (key == "xml:base"
                        || ends(&["srcset", "action"])
                        || matches!(word, "poster" | "data" | "background"));
            if !address {
                continue;
            }
            let value = unescape(value).trim().to_ascii_lowercase();
            if (value.strip_prefix('#')).is_some_and(|p| is_inside(p) && !gone(p, self.known).1) {
                continue;
            }
            // A link that is clicked may lead to a page; a picture that is
            // loaded may not.
            let loaded = matches!(name, "imagedata" | "fill" | "stroke" | "image");
            let clicked = key == "href" && !svg && !loaded;
            let web = ["https://", "http://", "mailto:"];
            if clicked && web.iter().any(|w| value.starts_with(w)) {
                continue;
            }
            let away = value.contains(':') || value.starts_with(['\\', '/']);
            let own = value.starts_with("data:") && (!svg || is_picture_data(&value));
            if away && !own {
                let what = if clicked {
                    "links to files or programs"
                } else {
                    "other parts from outside"
                };
                self.in_part(what, part);
            }
        }
    }

    /// Whether the numbers of a pivot table or a summary lie in another
    /// workbook.
    fn source_away(&self, attrs: &str) -> bool {
        let path = |s: &str| s.contains(['[', '\\', '/']);
        attr(attrs, "sheet")
            .is_some_and(|s| path(&s) || is_file(&s) && !self.known.contains(&s.to_lowercase()))
            || (attr(attrs, "name"))
                .is_some_and(|n| n.contains('!') && path(&n) || gone(&n, self.known).1)
    }

    /// Any other part: a sheet, the workbook, a chart, a list of connections.
    fn part(&mut self, part: &str, text: &str, sheet: Option<usize>) -> Result<(), String> {
        // What is said once for a part, however often it is there, and also
        // if the rest of it cannot be read.
        let mut once = BTreeSet::new();
        let done = self.elements(part, text, sheet, &mut once);
        for what in once {
            self.in_part(what, part);
        }
        done
    }

    fn elements(
        &mut self,
        part: &str,
        text: &str,
        sheet: Option<usize>,
        once: &mut BTreeSet<&'static str>,
    ) -> Result<(), String> {
        let mut r = Reader::new(text);
        let mut in_cells = false;
        let (mut row, mut col) = (0u32, 0u32);
        // The groups of formulas that are shared: only one cell has the text.
        let mut shared: HashMap<u32, Option<String>> = HashMap::new();
        let mut waiting: Vec<(u32, CellRef)> = Vec::new();
        // The elements that hold formulas, one inside of another at times.
        let mut holders: Vec<Holder> = Vec::new();
        let mut first = true;
        let pages = self.pages.remove(&part.to_ascii_lowercase());
        while let Some((t, _)) = r.next_token().map_err(|e| e.to_string())? {
            let (name, attrs, empty) = match t {
                Token::Start { name, attrs, empty } => (local(name), attrs, empty),
                Token::End { .. } => {
                    in_cells &= r.depth() >= 2;
                    if holders.last().is_some_and(|h| r.depth() < h.depth)
                        && let Some(h) = holders.pop()
                    {
                        self.held(h, sheet, part);
                    }
                    continue;
                }
                Token::Text(t) => {
                    if let Some(h) = holders.last_mut() {
                        h.text.push_str(&unescape(t));
                    }
                    continue;
                }
                Token::CData(t) => {
                    if let Some(h) = holders.last_mut() {
                        h.text.push_str(&line_ends(t));
                    }
                    continue;
                }
                Token::Other => continue,
            };
            if std::mem::take(&mut first)
                && let Some(what) = root_kind(name)
            {
                let whole = self.whole.entry(part.to_owned());
                whole.or_insert_with(|| what.into());
            }
            let count = holders.len();
            if in_cells && matches!(name, "row" | "c" | "f" | "v" | "is" | "t") {
                match name {
                    "row" => {
                        row = (attr(attrs, "r").and_then(|v| v.trim().parse().ok()))
                            .unwrap_or(row.saturating_add(1))
                            .min(MAX_ROWS);
                        col = 0;
                    }
                    "c" => {
                        let at = attr(attrs, "r").and_then(|v| CellRef::parse(v.trim()));
                        match at {
                            Some(at) => (row, col) = (at.row + 1, at.col + 1),
                            None => col = (col + 1).min(MAX_COLS),
                        }
                    }
                    "f" => {
                        let at = CellRef::new(row.saturating_sub(1), col.saturating_sub(1));
                        let group = (attr(attrs, "t").as_deref() == Some("shared"))
                            .then(|| attr(attrs, "si").and_then(|v| v.trim().parse().ok()))
                            .flatten();
                        let (text, tags) = if empty {
                            (String::new(), false)
                        } else {
                            r.whole_text_and_tags().map_err(|e| e.to_string())?
                        };
                        let what = match (group, text.trim().is_empty()) {
                            (Some(g), true) => match shared.get(&g) {
                                Some(what) => what.clone(),
                                None => {
                                    waiting.push((g, at));
                                    None
                                }
                            },
                            (group, _) => {
                                let what = self.formula(&text, sheet, Kind::Cell);
                                let what = what.or_else(|| self.odd(tags));
                                if let Some(g) = group {
                                    let known = shared.entry(g).or_default();
                                    if known.is_none() {
                                        known.clone_from(&what);
                                    }
                                }
                                what
                            }
                        };
                        if let Some(what) = what {
                            self.cell(&what, sheet, part, at);
                        }
                    }
                    _ => {}
                }
                continue;
            }
            match name {
                "sheetData" if sheet.is_some() && !empty && r.depth() == 2 => {
                    in_cells = true;
                    continue;
                }
                "f"
                | "formula"
                | "formula1"
                | "formula2"
                | "calculatedColumnFormula"
                | "totalsRowFormula"
                    if !empty =>
                {
                    holders.push(Holder::new(r.depth(), None));
                }
                "definedName" => {
                    let called = attr(attrs, "name").unwrap_or_default().into_owned();
                    let scope = attr(attrs, "localSheetId").and_then(|s| s.trim().parse().ok());
                    // It stands for a macro, or a function of one.
                    let on = |v: &str| !matches!(v.trim(), "" | "0" | "false");
                    if ["xlm", "vbProcedure", "function"]
                        .iter()
                        .any(|a| attr(attrs, a).is_some_and(|v| on(&v)))
                    {
                        let place = format!("the name \"{}\"", short(&called));
                        self.ways.part("macros", place);
                    }
                    if !empty {
                        holders.push(Holder::new(r.depth(), Some((called, scope))));
                    }
                }
                "webImageSrd" => {
                    once.insert("pictures from the web");
                }
                "connection"
                    if self
                        .whole
                        .get(part)
                        .is_some_and(|w| w == "data connections") =>
                {
                    let called = attr(attrs, "name").unwrap_or_default();
                    self.precise.insert(part.to_ascii_lowercase());
                    let place = format!("the connection \"{}\"", short(&called));
                    self.ways.part("data connections", place);
                }
                "ddeLink" => {
                    let to = attr(attrs, "ddeService").unwrap_or_default();
                    self.precise.insert(part.to_ascii_lowercase());
                    let place = format!("the part {}, to \"{}\"", short(part), short(&to));
                    self.ways.part("links to programs (DDE)", place);
                }
                "cacheSource" if attr(attrs, "type").as_deref() == Some("external") => {
                    self.in_part("a pivot table with its source outside", part);
                }
                "worksheetSource" | "rangeSet" if self.source_away(attrs) => {
                    self.in_part("a pivot table with its source outside", part);
                }
                "dataRef" if self.source_away(attrs) => {
                    once.insert("references to other workbooks");
                }
                // Stocks and the like, which a server brings up to date.
                "s" if attr(attrs, "t").is_some_and(|t| t.starts_with("_linkedentity")) => {
                    once.insert("linked data types, such as stocks,");
                }
                // The settings of a control, whatever leads to them.
                "ocx" => {
                    once.insert("controls");
                }
                "oleObject" => {
                    if attr(attrs, "link").is_some_and(|l| !l.trim().is_empty()) {
                        once.insert("links to other workbooks or programs");
                    }
                    let on = |v: &str| !matches!(v.trim(), "" | "0" | "false");
                    if attr(attrs, "autoLoad").is_some_and(|v| on(&v)) {
                        once.insert("embedded files that are loaded by themselves");
                    }
                }
                "DataMashup" => self.in_part("queries (Power Query)", part),
                "webPublishItem" | "webPublishObject" => {
                    self.in_part("publishing as a web page", part)
                }
                "DataBinding" => self.in_part("links to XML data", part),
                "hyperlink" => {
                    // Beside a link to a page it is a place on that, and may
                    // look like anything.
                    let page = pages.as_ref().is_some_and(|pages| {
                        (Attrs::new(attrs).flatten())
                            .any(|a| local(a.name) == "id" && pages.contains(a.value().trim()))
                    });
                    let out = |to: &str| {
                        let signs = unescape_x(to);
                        let here = |to: &str| is_inside(to) && !gone(to, self.known).1;
                        !page && !(here(to.trim()) && here(signs.trim()))
                    };
                    let place = || {
                        let at = attr(attrs, "ref").unwrap_or_default();
                        match sheet.and_then(|s| self.sheets.get(s)) {
                            Some(s) => format!("{}!{}", quote_sheet(&short(s)), short(&at)),
                            None => format!("the part {}", short(part)),
                        }
                    };
                    // One that belongs to nothing Heseb can see.
                    let ids = self.ids.get(&part.to_ascii_lowercase());
                    let lost = self.closed
                        && (Attrs::new(attrs).flatten()).any(|a| {
                            let id = a.value();
                            let id = id.trim();
                            a.name.contains(':')
                                && local(a.name) == "id"
                                && !id.is_empty()
                                && !ids.is_some_and(|ids| ids.contains(id))
                        });
                    // Links in comments have their address in themselves.
                    let url = |to: &str| outside_kind("hyperlink", true, to).is_some();
                    let to = attr(attrs, "location").filter(|to| out(to));
                    let to = to.or_else(|| {
                        attr(attrs, "url").filter(|to| url(to) || url(&unescape_x(to)))
                    });
                    if let Some(to) = to {
                        let place = format!("{}, to \"{}\"", place(), short(&to));
                        self.precise.insert(part.to_ascii_lowercase());
                        self.ways.part("links to files or programs", place);
                    } else if lost {
                        let place = place();
                        self.precise.insert(part.to_ascii_lowercase());
                        self.ways.part("a link that leads to nothing", place);
                    }
                }
                _ => {}
            }
            let inner = holders.len() > count;
            if let Some(outer) = count.checked_sub(1).and_then(|i| holders.get_mut(i)) {
                outer.inner |= inner;
                outer.tags |= !inner;
            }
            let link = name == "hyperlink" || name.starts_with("hlink");
            for a in Attrs::new(attrs).flatten() {
                if let Some(pages) = pages.as_ref().filter(|_| !link && a.name.contains(':'))
                    && pages.contains(a.value().trim())
                {
                    once.insert(if name.to_ascii_lowercase().ends_with("address") {
                        "pictures from the web"
                    } else {
                        "other parts from outside"
                    });
                }
                match local(a.name) {
                    "macro" | "fmlaMacro" if !a.raw.trim().is_empty() => {
                        self.in_part("macros", part);
                    }
                    "val" if name != "cfvo" => {}
                    "val" | "formula" | "textlink" | "fmlaLink" | "fmlaRange" | "fmlaGroup"
                    | "fmlaTxbx" | "fmlaPict" => {
                        let rule = name == "cfvo" && sheet.is_some();
                        let kind = if rule { Kind::Cell } else { Kind::Part };
                        if let Some(what) = self.formula(&a.value(), sheet, kind) {
                            self.rule(&what, sheet, part);
                        }
                    }
                    _ => {}
                }
            }
        }
        for (g, at) in waiting {
            if let Some(what) = shared.get(&g).cloned().flatten() {
                self.cell(&what, sheet, part, at);
            }
        }
        Ok(())
    }

    /// The formula of a name, of a rule or of something else outside of cells.
    fn held(&mut self, held: Holder, sheet: Option<usize>, part: &str) {
        let text = &*held.text;
        let tags = held.tags || held.inner && !text.trim().is_empty();
        if let Some((name, scope)) = held.name {
            let what = self.formula(text, scope, Kind::Name);
            if let Some(what) = what.or_else(|| self.odd(tags)) {
                self.ways
                    .part(&what, format!("the name \"{}\"", short(&name)));
            }
            return;
        }
        let table = self.tables.get(&part.to_ascii_lowercase()).map(|t| t.0);
        let on = sheet.or(table);
        let kind = on.map_or(Kind::Part, |_| Kind::Cell);
        if let Some(what) = self.formula(text, on, kind).or_else(|| self.odd(tags)) {
            self.rule(&what, sheet, part);
        }
    }

    fn cell(&mut self, what: &str, sheet: Option<usize>, part: &str, at: CellRef) {
        match sheet.and_then(|s| self.sheets.get(s)) {
            Some(name) => self.ways.cell(what, name, at),
            None => self
                .ways
                .part(what, format!("{at} of the part {}", short(part))),
        }
    }

    fn rule(&mut self, what: &str, sheet: Option<usize>, part: &str) {
        match sheet.and_then(|s| self.sheets.get(s)) {
            Some(name) => {
                let hint = "take the rule out with \"remove\", or in Excel";
                let place = format!("a rule or an object on the sheet \"{}\"", short(name));
                self.ways.with_hint(what, place, hint.into());
            }
            None => match self.tables.get(&part.to_ascii_lowercase()) {
                Some((_, name)) => {
                    let place = format!("the table \"{}\"", short(name));
                    self.ways.part(what, place);
                }
                None => self.in_part(what, part),
            },
        }
    }
}

/// Goes through all parts of a workbook. A part that cannot be read is named
/// as well: nobody can tell what is in it.
pub(super) fn look(book: &mut Book<'_>, closed: bool) -> Ways {
    let sheets: Vec<String> = book.sheets.iter().map(|s| s.name.clone()).collect();
    let at: HashMap<String, usize> = (book.sheets.iter().enumerate())
        .map(|(i, s)| (s.part.to_ascii_lowercase(), i))
        .collect();
    // A sign of a name may be written as _x000a_ in one place and not in
    // another.
    let known: HashSet<String> = (sheets.iter())
        .flat_map(|s| [s.to_lowercase(), unescape_x(s).to_lowercase()])
        .collect();
    let names = functions_in(book, &sheets);
    let tables: HashMap<String, (usize, String)> = (book.tables.iter())
        .map(|t| (t.part.to_ascii_lowercase(), (t.sheet, t.name.clone())))
        .collect();
    let mut look = Look {
        ways: Ways::default(),
        closed,
        sheets: &sheets,
        names: &names,
        known: &known,
        tables: &tables,
        precise: HashSet::new(),
        whole: BTreeMap::new(),
        pages: HashMap::new(),
        ids: HashMap::new(),
    };
    let types = types(book);
    let kind_of = |part: &str| -> String {
        let low = part.to_ascii_lowercase();
        let ending = low.rsplit_once('.').map_or("", |(_, e)| e);
        let own = types.get(&format!("/{low}"));
        own.or_else(|| types.get(ending))
            .cloned()
            .unwrap_or_default()
    };
    let mut all: Vec<String> = book.pkg.names().map(str::to_owned).collect();
    // What the parts lead to is known before they are read.
    all.sort_by_key(|p| !p.to_ascii_lowercase().ends_with(".rels"));
    for part in all {
        let low = part.to_ascii_lowercase();
        let kind = kind_of(&part);
        if let Some(what) = type_kind(&kind) {
            look.whole.insert(part.clone(), what.into());
        } else if low.ends_with("vbaproject.bin") {
            look.whole.insert(part.clone(), "macros".into());
        }
        let old = low.ends_with(".vml") || kind.contains("vml");
        let rels = low.ends_with(".rels");
        let xml = low.ends_with(".xml") || kind.ends_with("xml");
        let svg = low.ends_with(".svg") || kind.contains("svg");
        let data = book.pkg.read(&part);
        // Whatever its name and its type say, what looks like XML is read.
        let looks = data.as_ref().is_ok_and(|d| {
            let from = d.iter().position(|b| !b.is_ascii_whitespace()).unwrap_or(0);
            let head = &d[from..];
            [&b"<"[..], b"\xef\xbb\xbf", b"\xff\xfe", b"\xfe\xff", b"\0<"]
                .iter()
                .any(|mark| head.starts_with(mark))
        });
        let known = old || svg || rels || xml;
        if !known && !looks && !book.pkg.spent_all() {
            continue;
        }
        let text = data
            .and_then(|d| decoded(d).ok_or_else(|| "it is neither UTF-8 nor UTF-16".to_owned()));
        // What makes use of a link to a page has to be seen.
        let linked = look.pages.contains_key(&low);
        let done = text.and_then(|text| {
            let svg = svg || holds_svg(&text);
            if rels {
                look.relations(&part, &text, &kind_of)
            } else if old || svg {
                look.old_drawing(&part, &text, svg);
                // Its name may say so, and it is a sheet all the same.
                let done = look.part(&part, &text, at.get(&low).copied());
                let other = !kind.is_empty() && !kind.contains("vml") && !kind.contains("svg");
                done.or_else(|e| if other || linked { Err(e) } else { Ok(()) })
            } else {
                look.part(&part, &text, at.get(&low).copied())
            }
        });
        if done.is_err() && !known && !linked && !book.pkg.spent_all() {
            continue;
        }
        if done.is_err() {
            look.in_part("something Heseb cannot read", &part);
            if book.pkg.spent_all() {
                break;
            }
        }
    }
    let Look {
        mut ways,
        precise,
        whole,
        ..
    } = look;
    for (part, what) in whole {
        // What was found inside of it says more.
        if !precise.contains(&part.to_ascii_lowercase()) {
            ways.part(&what, format!("the part {}", short(&part)));
        }
    }
    ways
}

/// The types of the parts: by `/name` for single ones, by ending for others,
/// all in lower case.
fn types(book: &mut Book<'_>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Ok(text) = book.pkg.read_text("[Content_Types].xml") else {
        return out;
    };
    let mut r = Reader::new(&text);
    while let Ok(Some((t, _))) = r.next_token() {
        let Token::Start { name, attrs, .. } = t else {
            continue;
        };
        let key = match local(name) {
            "Override" => {
                attr(attrs, "PartName").map(|p| format!("/{}", p.trim_start_matches('/')))
            }
            "Default" => attr(attrs, "Extension").map(|e| e.trim_start_matches('.').to_owned()),
            _ => None,
        };
        if let (Some(key), Some(kind)) = (key, attr(attrs, "ContentType")) {
            out.insert(key.to_ascii_lowercase(), kind.to_ascii_lowercase());
        }
    }
    out
}
