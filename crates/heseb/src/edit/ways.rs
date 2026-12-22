//! What a workbook holds that reaches out of it or runs something: looked for
//! in every part of the file, not only where Heseb changes something. Heseb
//! itself follows and runs none of it, but Excel may, once the file is opened.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{Value as Json, json};

use super::roomy_limits;
use crate::addr::{CellRef, MAX_COLS, MAX_ROWS, quote_sheet};
use crate::book::{Book, Outside, calls_in_cell, calls_out, outside_kind};
use crate::formula::ast::Expr;
use crate::formula::check::{calls_unknown, first_way_out, is_inside, name_key, ways_out};
use crate::formula::functions;
use crate::formula::parse::{MAX_FORMULA_LEN, parse_stored, strip_prefixes};
use crate::package::resolve;
use crate::xml::{Attrs, Reader, Token, attr, attr_local, line_ends, local, unescape};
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
        for f in &self.parts {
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
}

impl Names<'_> {
    /// Whether there is such a name, and whether it stands for a function.
    fn get(&self, name: &str) -> Option<bool> {
        let own = self
            .sheet
            .and_then(|_| self.all.get(&name_key(name, self.sheet)));
        own.or_else(|| self.all.get(&name_key(name, None))).copied()
    }

    /// Whether a word in a formula means a name of the workbook and not the
    /// function that is called like it.
    fn means(&self, word: &str, formula: &str) -> bool {
        let Some(function) = self.get(word) else {
            return false;
        };
        let is_function = functions::runs(word).is_some()
            || functions::reaches_out(word).is_some()
            || word == "HYPERLINK";
        if !is_function || !is_called(word, formula) {
            return true;
        }
        function && !matches!(word, "CALL" | "REGISTER" | "REGISTER.ID")
    }
}

/// Whether a word stands before a parenthesis anywhere in a formula.
fn is_called(word: &str, formula: &str) -> bool {
    let formula = formula.to_ascii_uppercase();
    formula
        .match_indices(word)
        .any(|(at, _)| formula[at + word.len()..].trim_start().starts_with('('))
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
    let mut tidy = String::with_capacity(formula.len() + 2);
    let mut rest = formula;
    while let Some(at) = rest.find("#REF!") {
        let (before, after) = rest.split_at(at + 5);
        tidy.push_str(before);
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
    // Few formulas hold such a word at all, and only these are parsed.
    let hit = calls_out(formula).is_some();
    if !hit && !strict {
        return None;
    }
    // What Google Sheets leaves in place of its own functions is none.
    let has = |n: &str| names.means(n, formula) || n == "__XLUDF.DUMMYFUNCTION";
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
            if ways.is_empty() && strict && calls_unknown(e, formula, &has) {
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
    (!ways.is_empty()).then(|| ways.join(" and "))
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
    let head = String::from_utf8_lossy(&data[..data.len().min(200)]).to_ascii_lowercase();
    if let Some((_, said)) = (head.trim_start_matches('\u{feff}').strip_prefix("<?xml"))
        .and_then(|h| h.split("?>").next())
        .and_then(|h| h.split_once("encoding"))
    {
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
        if !plain.contains(&said[..end].trim()) {
            return None;
        }
    }
    match data.get(..2) {
        Some([0xff, 0xfe] | [b'<', 0]) => wide(true),
        Some([0xfe, 0xff] | [0, b'<']) => wide(false),
        _ => String::from_utf8(data).ok(),
    }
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
    ]
    .into_iter()
    .find_map(|(word, what)| kind.contains(word).then_some(what))
}

/// What is known of the workbook while its parts are gone through.
struct Look<'b> {
    ways: Ways,
    closed: bool,
    sheets: &'b [String],
    names: &'b HashMap<String, bool>,
    /// The sheet and the name of a table, by its part.
    tables: &'b HashMap<String, (usize, String)>,
    /// The parts in which something was found, and those that are something
    /// to be named as a whole.
    precise: HashSet<String>,
    whole: BTreeMap<String, String>,
}

impl Look<'_> {
    fn on(&self, sheet: Option<usize>) -> Names<'_> {
        Names {
            all: self.names,
            sheet: sheet.and_then(|s| self.sheets.get(s)).map(String::as_str),
        }
    }

    fn formula(&self, text: &str, sheet: Option<usize>, kind: Kind) -> Option<String> {
        way(text, &self.on(sheet), kind, self.closed)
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
        chart: &dyn Fn(&str) -> bool,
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
            let external = attr(attrs, "TargetMode")
                .is_some_and(|m| m.trim().eq_ignore_ascii_case("external"));
            let kind = attr(attrs, "Type").unwrap_or_default();
            let target = attr(attrs, "Target").unwrap_or_default();
            let Some(what) = outside_kind(&kind, external, &target) else {
                continue;
            };
            // The numbers of a chart, as another program may keep them, and
            // boxes to tick: what these run is said where they are drawn.
            let low = kind.to_ascii_lowercase();
            let harmless = low.ends_with("/package") && chart(&owner) || low.ends_with("/ctrlprop");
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
        let low = text.to_ascii_lowercase();
        // Each piece from one < to the next is a tag with the text behind it.
        for (piece, small) in text.split('<').zip(low.split('<')) {
            let Some((head, content)) = piece.split_once('>') else {
                continue;
            };
            let name = small.split(|c: char| c.is_whitespace() || matches!(c, '>' | '/'));
            let name = local(name.into_iter().next().unwrap_or(""));
            let formula = unescape(content);
            if !name.starts_with("fmla") || head.ends_with('/') || formula.trim().is_empty() {
                continue;
            }
            if name == "fmlamacro" {
                self.in_part("macros", part);
            } else if let Some(what) = self.formula(&formula, None, Kind::Part) {
                self.in_part(&what, part);
            }
        }
        for word in ["src", "href"] {
            for (at, _) in low.match_indices(word) {
                let rest = text[at + word.len()..].trim_start();
                let Some(rest) = rest.strip_prefix('=').map(str::trim_start) else {
                    continue;
                };
                let Some(quote) = rest.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
                    continue;
                };
                let value = rest[1..].split(quote).next().unwrap_or("");
                let value = unescape(value).trim().to_ascii_lowercase();
                // A link that is clicked may lead to a page; a picture that
                // is loaded may not.
                let clicked = word == "href" && !svg && !low[..at].ends_with("o:");
                if value.strip_prefix('#').is_some_and(is_inside) {
                    continue;
                }
                let web = ["https://", "http://", "mailto:"];
                if clicked && web.iter().any(|w| value.starts_with(w)) {
                    continue;
                }
                let away = value.contains(':') || value.starts_with(['\\', '/']);
                if away && !value.starts_with("data:") {
                    let what = if clicked {
                        "links to files or programs"
                    } else {
                        "other parts from outside"
                    };
                    self.in_part(what, part);
                }
            }
        }
    }

    /// Any other part: a sheet, the workbook, a chart, a list of connections.
    fn part(&mut self, part: &str, text: &str, sheet: Option<usize>) -> Result<(), String> {
        let mut r = Reader::new(text);
        let mut in_cells = false;
        let (mut row, mut col) = (0u32, 0u32);
        // The groups of formulas that are shared: only one cell has the text.
        let mut shared: HashMap<u32, Option<String>> = HashMap::new();
        let mut waiting: Vec<(u32, CellRef)> = Vec::new();
        // The elements that hold formulas, one inside of another at times:
        // how deep, whether it is a name and of which sheet, and the text.
        type Holder = (usize, Option<(String, Option<usize>)>, String);
        let mut holders: Vec<Holder> = Vec::new();
        while let Some((t, _)) = r.next_token().map_err(|e| e.to_string())? {
            let (name, attrs, empty) = match t {
                Token::Start { name, attrs, empty } => (local(name), attrs, empty),
                Token::End { .. } => {
                    in_cells &= r.depth() >= 2;
                    if holders.last().is_some_and(|h| r.depth() < h.0)
                        && let Some((_, name, text)) = holders.pop()
                    {
                        self.held(name, &text, sheet, part);
                    }
                    continue;
                }
                Token::Text(t) => {
                    if let Some(h) = holders.last_mut() {
                        h.2.push_str(&unescape(t));
                    }
                    continue;
                }
                Token::CData(t) => {
                    if let Some(h) = holders.last_mut() {
                        h.2.push_str(&line_ends(t));
                    }
                    continue;
                }
                Token::Other => continue,
            };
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
                        let text = if empty {
                            String::new()
                        } else {
                            r.whole_text().map_err(|e| e.to_string())?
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
                    holders.push((r.depth(), None, String::new()));
                }
                "definedName" if !empty => {
                    let called = attr(attrs, "name").unwrap_or_default().into_owned();
                    let scope = attr(attrs, "localSheetId").and_then(|s| s.parse().ok());
                    holders.push((r.depth(), Some((called, scope)), String::new()));
                }
                "connection" if part.to_ascii_lowercase().contains("connection") => {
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
                "worksheetSource" | "rangeSet"
                    if attr(attrs, "sheet").is_some_and(|s| s.contains(['[', '\\', '/'])) =>
                {
                    self.in_part("a pivot table with its source outside", part);
                }
                "DataMashup" => self.in_part("queries (Power Query)", part),
                "webPublishItem" | "webPublishObject" => {
                    self.in_part("publishing as a web page", part)
                }
                "DataBinding" => self.in_part("links to XML data", part),
                "hyperlink" => {
                    // Beside a relationship it is a place on the page that
                    // one leads to, and may look like "#/a/b".
                    let page = attr_local(attrs, "id").is_some_and(|id| !id.trim().is_empty());
                    let out = |to: &str| {
                        if page {
                            to.contains(['[', '\\']) || to.contains(":/") || to.starts_with("//")
                        } else {
                            !is_inside(to)
                        }
                    };
                    if attr(attrs, "location").is_some_and(|to| out(to.trim())) {
                        self.in_part("links to files or programs", part);
                    }
                }
                _ => {}
            }
            for a in Attrs::new(attrs).flatten() {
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
    fn held(
        &mut self,
        name: Option<(String, Option<usize>)>,
        text: &str,
        sheet: Option<usize>,
        part: &str,
    ) {
        if let Some((name, scope)) = name {
            if let Some(what) = self.formula(text, scope, Kind::Name) {
                self.ways
                    .part(&what, format!("the name \"{}\"", short(&name)));
            }
            return;
        }
        let table = self.tables.get(&part.to_ascii_lowercase()).map(|t| t.0);
        let on = sheet.or(table);
        let kind = on.map_or(Kind::Part, |_| Kind::Cell);
        if let Some(what) = self.formula(text, on, kind) {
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
    let names: HashMap<String, bool> = (book.names.iter())
        .map(|n| {
            let sheet = n.scope.and_then(|s| sheets.get(s)).map(String::as_str);
            let refers = n
                .refers
                .trim_start_matches(|c: char| c.is_whitespace() || c == '=');
            let function = strip_prefixes(refers)
                .to_ascii_uppercase()
                .starts_with("LAMBDA");
            (name_key(&n.name, sheet), function)
        })
        .collect();
    let tables: HashMap<String, (usize, String)> = (book.tables.iter())
        .map(|t| (t.part.to_ascii_lowercase(), (t.sheet, t.name.clone())))
        .collect();
    let mut look = Look {
        ways: Ways::default(),
        closed,
        sheets: &sheets,
        names: &names,
        tables: &tables,
        precise: HashSet::new(),
        whole: BTreeMap::new(),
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
    let all: Vec<String> = book.pkg.names().map(str::to_owned).collect();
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
        let done = text.and_then(|text| {
            if rels {
                let chart = |owner: &str| kind_of(owner).contains("drawingml.chart");
                look.relations(&part, &text, &chart)
            } else if old || svg {
                look.old_drawing(&part, &text, svg);
                Ok(())
            } else {
                look.part(&part, &text, at.get(&low).copied())
            }
        });
        if done.is_err() && !known && !book.pkg.spent_all() {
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
