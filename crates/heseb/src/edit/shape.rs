//! Sheets that are added, copied, renamed, moved and taken out.
//!
//! First it is worked out which sheets there are in the end and which of
//! those of the file each comes from. Then the parts are copied or taken
//! out, and at last every formula is gone through once: what names a sheet
//! names it as it is called now.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range as Span;

use medu_template::Filler;
use serde_json::{Value as Json, json};

use super::fill::{in_text, replace};
use super::grow::{DATA_PARTS, printed};
use super::patch::{self, Change, copy_attrs};
use super::{Earlier, Key, MAX_NEW_BYTES, Work, shared_formulas};
use crate::addr::CellRef;
use crate::book::{Book, BookKind, relationships};
use crate::build::{check_sheet_name, ellipsis};
use crate::decode::{Cx, Decode, Defs, suggest};
use crate::formula::ast::{ErrKind, Expr, SheetRef};
use crate::formula::parse::{MAX_FORMULA_LEN, parse_stored};
use crate::package::{Package, rels_of, resolve};
use crate::xml::{Reader, Token, attr, escape_attr, escape_text, local, unescape};

/// What is done with a sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SheetStep {
    /// A new, empty one is put in.
    #[default]
    Add,
    /// It is copied.
    Copy,
    /// It gets another name.
    Rename,
    /// It is taken out.
    Remove,
    /// It gets another place.
    Move,
    /// Its tab is hidden.
    Hide,
    /// Its tab is shown.
    Show,
}

const STEPS: [(&str, SheetStep); 7] = [
    ("add", SheetStep::Add),
    ("copy", SheetStep::Copy),
    ("rename", SheetStep::Rename),
    ("remove", SheetStep::Remove),
    ("move", SheetStep::Move),
    ("hide", SheetStep::Hide),
    ("show", SheetStep::Show),
];

/// The most changes at a time.
const MAX_STEPS: usize = 5000;

/// One change of the sheets of a workbook.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EditSheet {
    /// What is done.
    pub step: SheetStep,
    /// The sheet it is done with, or the name of the new one.
    pub sheet: String,
    /// The new name.
    pub name: Option<String>,
    /// The sheet it is put in front of.
    pub before: Option<String>,
    /// The sheet it is put behind.
    pub after: Option<String>,
}

impl Decode for EditSheet {
    fn decode(v: &Json, cx: &mut Cx) -> Option<Self> {
        let Json::Object(map) = v else {
            cx.expected(
                "a change of the sheets, such as { \"rename\": \"Sheet1\", \"as\": \"Costs\" }",
                v,
            );
            return None;
        };
        let mut out = Self::default();
        let mut step: Option<SheetStep> = None;
        let mut several = false;
        for (k, v) in map {
            cx.key(k, |cx| {
                let found = STEPS.iter().find(|s| s.0 == k).map(|s| s.1);
                if found.is_none() && !matches!(k.as_str(), "as" | "before" | "after") {
                    let mut all: Vec<&str> = STEPS.iter().map(|s| s.0).collect();
                    all.extend(["as", "before", "after"]);
                    let message = format!("unknown property \"{k}\" in a change of the sheets");
                    cx.error(message, suggest(k, &all));
                    return;
                }
                let Some(text) = String::decode(v, cx) else {
                    return;
                };
                if found.is_some() {
                    several |= step.is_some();
                    step = found;
                    out.sheet = text;
                    return;
                }
                match k.as_str() {
                    "as" => out.name = Some(text),
                    "before" => out.before = Some(text),
                    _ => out.after = Some(text),
                }
            });
        }
        let Some(step) = step.filter(|_| !several) else {
            cx.error(
                "a change of the sheets says one thing: \"add\", \"copy\", \"rename\", \"remove\", \"move\", \"hide\" or \"show\"",
                Some("several changes stand one after the other in the list".into()),
            );
            return None;
        };
        out.step = step;
        let wants = matches!(step, SheetStep::Copy | SheetStep::Rename);
        if wants != out.name.is_some() {
            cx.error(
                if wants {
                    "the new name of the sheet is missing"
                } else {
                    "\"as\" belongs to \"copy\" and \"rename\""
                },
                wants.then(|| "give it as \"as\"".into()),
            );
            return None;
        }
        let placed = out.before.is_some() || out.after.is_some();
        let may = matches!(step, SheetStep::Add | SheetStep::Copy | SheetStep::Move);
        if placed && !may || out.before.is_some() && out.after.is_some() {
            cx.error(
                "\"before\" or \"after\", one of them, belongs to \"add\", \"copy\" and \"move\"",
                None,
            );
            return None;
        }
        if step == SheetStep::Move && !placed {
            cx.error(
                "the new place of the sheet is missing",
                Some("name the sheet next to it as \"before\" or \"after\"".into()),
            );
            return None;
        }
        Some(out)
    }

    fn schema(_: &mut Defs) -> Json {
        let text = |about: &str| json!({ "description": about, "type": "string" });
        json!({
            "description": "A change of the sheets. Exactly one of add, copy, rename, remove, move, hide and show, which names the sheet: { \"copy\": \"May\", \"as\": \"June\" }.",
            "type": "object",
            "properties": {
                "add": text("The name of a new, empty sheet."),
                "copy": text("A sheet to copy, with everything on it. Give the name of the copy as \"as\"."),
                "rename": text("A sheet to rename. Give the new name as \"as\". Formulas follow."),
                "remove": text("A sheet to take out. Nothing that stays may read its cells."),
                "move": text("A sheet to put in another place, \"before\" or \"after\" another one."),
                "hide": text("A sheet whose tab is hidden."),
                "show": text("A sheet whose tab is shown."),
                "as": text("The new name, for copy and rename."),
                "before": text("The sheet it is put in front of, for add, copy and move."),
                "after": text("The sheet it is put behind, for add, copy and move.")
            },
            "additionalProperties": false
        })
    }
}

/// A sheet of the workbook as it will be.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    /// The sheet of the file it is or comes from.
    from: Option<usize>,
    /// Whether it is a copy of that one.
    copy: bool,
    name: String,
    state: String,
}

/// What the main work has to know of it.
pub(super) struct Shaped {
    /// What was known of the formulas before, under their new places.
    pub earlier: Option<Earlier>,
    /// Formulas that may give something else now.
    pub stirred: HashSet<Key>,
    /// Formulas that read what was taken out. They need a new content.
    pub broken: Vec<(Key, Vec<String>)>,
    /// The sheets that are copies.
    pub copied: Vec<usize>,
}

/// Functions whose result hangs on the names, the number or the order of
/// the sheets.
const ASKING: [&str; 7] = [
    "INDIRECT(",
    "CELL(",
    "SHEET(",
    "SHEETS(",
    "FORMULATEXT(",
    "INFO(",
    "HYPERLINK(",
];

/// How the names in formulas change, for one sheet or for all that belongs
/// to none.
struct Names<'n> {
    /// The sheets of the file by name in small letters.
    sheets: &'n HashMap<String, usize>,
    /// What each is called now; `None` if it is gone.
    to: &'n [Option<String>],
    /// The names in small letters, as they stand in formulas, that change.
    changed: &'n [String],
    /// Names and tables that are gone, in small letters.
    gone: &'n HashSet<String>,
    /// For a copy: the sheet it comes from, and its own name.
    own: Option<(usize, &'n str)>,
    /// For a copy: its tables, by the names of those they come from.
    tables: &'n HashMap<String, String>,
    /// Whether the formula read last names something that is gone.
    broke: Cell<bool>,
    /// Formulas that name a sheet that changes and cannot be read.
    unread: Cell<usize>,
    /// Texts in formulas that name a sheet that changes.
    texts: Cell<usize>,
}

/// A formula as a file has it. Says whether brackets were put around it.
fn read_stored(text: &str) -> Option<(Expr, bool)> {
    let body = text.trim();
    let body = body.strip_prefix('=').unwrap_or(body);
    if body.len() > 4 * MAX_FORMULA_LEN {
        None
    } else {
        parse_stored(body).ok().map(|e| (e, false)).or_else(|| {
            // Names hold several ranges without brackets around them.
            let e = parse_stored(&format!("({body})")).ok()?;
            Some((e, true))
        })
    }
}

/// The names a formula reads, in small letters, each once.
fn named_in(text: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    if let Some((mut e, _)) = read_stored(text) {
        e.walk_mut(&mut |e| {
            if let Expr::Name(n) = e {
                out.insert(n.to_lowercase());
            }
        });
    }
    out
}

/// The words of a formula in small letters: whatever may be a name in it.
fn words(text: &str) -> impl Iterator<Item = &str> {
    let part = |c: char| match c.is_ascii() {
        true => c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '\\' | '?'),
        false => !c.is_whitespace(),
    };
    text.split(move |c| !part(c)).filter(|w| !w.is_empty())
}

impl Names<'_> {
    fn called(&self, sheet: usize) -> Option<&str> {
        match self.own {
            Some((from, name)) if from == sheet => Some(name),
            _ => self.to[sheet].as_deref(),
        }
    }

    /// A formula with the names of now. `None` if it stays as it is.
    fn text(&self, text: &str) -> Option<String> {
        self.broke.set(false);
        let sheets = text.contains('!')
            && (self.own.is_some() || {
                let low = text.to_lowercase();
                self.changed.iter().any(|n| low.contains(n.as_str()))
            });
        let words = !(self.gone.is_empty() && self.tables.is_empty()) && {
            let low = text.to_lowercase();
            words(&low).any(|w| self.tables.contains_key(w) || self.gone.contains(w))
        };
        if !sheets && !words {
            return None;
        }
        let read = read_stored(text);
        let Some((mut e, inner)) = read else {
            // Where it names other workbooks, it need not be read.
            let low = text.to_lowercase();
            let named = self.changed.iter().any(|n| {
                low.match_indices(n.as_str()).any(|(i, _)| {
                    low[i + n.len()..].trim_start_matches('\'').starts_with('!')
                        && !low[..i].ends_with(']')
                })
            });
            if named || words {
                self.unread.set(self.unread.get() + 1);
            }
            return None;
        };
        let mut any = false;
        let mut broke = false;
        e.walk_mut(&mut |e| {
            let gone = match e {
                Expr::Ref(r) => {
                    let Some(sheet) = &mut r.sheet else {
                        return;
                    };
                    match self.sheet(sheet) {
                        Some(changed) => {
                            any |= changed;
                            false
                        }
                        None => true,
                    }
                }
                Expr::Table(t) if !t.table.is_empty() => {
                    let low = t.table.to_lowercase();
                    if let Some(new) = self.tables.get(&low) {
                        t.table.clone_from(new);
                        any = true;
                        return;
                    }
                    self.gone.contains(&low)
                }
                Expr::Name(n) => {
                    let low = n.to_lowercase();
                    if let Some(new) = self.tables.get(&low) {
                        n.clone_from(new);
                        any = true;
                        return;
                    }
                    self.gone.contains(&low)
                }
                Expr::Str(s) if s.contains('!') => {
                    let low = s.to_lowercase();
                    if self.changed.iter().any(|n| low.contains(n.as_str())) {
                        self.texts.set(self.texts.get() + 1);
                    }
                    false
                }
                _ => false,
            };
            if gone {
                *e = Expr::Error(ErrKind::Ref);
                broke = true;
            }
        });
        self.broke.set(broke);
        if !any && !broke {
            return None;
        }
        let new = printed(&e);
        if inner {
            let cut = new.strip_prefix('(').and_then(|s| s.strip_suffix(')'));
            return Some(cut.unwrap_or(&new).to_owned());
        }
        Some(new)
    }

    /// The sheets a reference names. Says whether that changed; `None` if
    /// none of them is left.
    fn sheet(&self, at: &mut SheetRef) -> Option<bool> {
        let by = |n: &String| self.sheets.get(&n.to_lowercase()).copied();
        match at {
            SheetRef::One(n) => {
                let Some(i) = by(n) else {
                    return Some(false);
                };
                let new = self.called(i)?;
                let changed = new != n;
                if changed {
                    new.clone_into(n);
                }
                Some(changed)
            }
            SheetRef::Span(a, b) => {
                let (Some(i), Some(j)) = (by(a), by(b)) else {
                    return Some(false);
                };
                // What is left of them, from the first to the last.
                let mut left = (i.min(j)..=i.max(j)).filter_map(|s| self.called(s));
                let first = left.next()?.to_owned();
                let last = left
                    .next_back()
                    .map_or_else(|| first.clone(), str::to_owned);
                let (first, last) = if i <= j { (first, last) } else { (last, first) };
                let changed = first != *a || last != *b;
                if first == last && changed {
                    *at = SheetRef::One(first);
                } else {
                    (*a, *b) = (first, last);
                }
                Some(changed)
            }
        }
    }

    /// A part with all its formulas. `told` hears of those that break, with
    /// the cell they stand in, or else the name of their element.
    fn part(
        &self,
        xml: &str,
        cells: bool,
        told: &mut dyn FnMut(Option<CellRef>, &str),
    ) -> Result<Option<String>, crate::xml::XmlError> {
        let mut cell: Option<CellRef> = None;
        patch::map_elements(xml, &mut |at| {
            let mut c = Change::default();
            let mut place = |key: &'static str, c: &mut Change| {
                if let Some(v) = attr(at.attrs, key).filter(|v| !v.is_empty()) {
                    c.attrs.extend(self.text(&v).map(|v| (key, v)));
                    // A link to a place that is gone leads nowhere, and no
                    // number is wrong for that.
                    if self.broke.get() && at.name != "hyperlink" {
                        told(None, at.name);
                    }
                }
            };
            match at.name {
                "c" if cells => {
                    cell = attr(at.attrs, "r").and_then(|r| CellRef::parse(&r));
                }
                "f"
                | "sqref"
                | "formula"
                | "formula1"
                | "formula2"
                | "calculatedColumnFormula"
                | "totalsRowFormula"
                | "FmlaRange"
                | "FmlaLink"
                | "FmlaTxbx"
                | "FmlaPict"
                | "FmlaGroup" => {
                    let own = at.name == "f" && at.parent == "c" && cells;
                    if let Some(t) = at.text {
                        c.text = self.text(&unescape(t));
                        if self.broke.get() {
                            told(cell.filter(|_| own), at.name);
                        }
                    }
                }
                "sp" => place("textlink", &mut c),
                "hyperlink" => place("location", &mut c),
                "cfvo" => place("val", &mut c),
                "controlPr" => {
                    place("linkedCell", &mut c);
                    place("listFillRange", &mut c);
                }
                "formControlPr" => {
                    for k in ["fmlaRange", "fmlaLink", "fmlaTxbx", "fmlaGroup"] {
                        place(k, &mut c);
                    }
                }
                // The sources of pivot tables, and cells that are added up
                // from several places.
                "worksheetSource" | "rangeSet" | "dataRef" if !at.attrs.contains(":id=") => {
                    if let Some(v) = attr(at.attrs, "sheet") {
                        if let Some(i) = self.sheets.get(&v.to_lowercase()) {
                            match self.called(*i) {
                                Some(new) if new != v => c.attrs.push(("sheet", new.to_owned())),
                                Some(_) => {}
                                None => told(None, at.name),
                            }
                        }
                    }
                    if let Some(v) = attr(at.attrs, "name") {
                        if self.gone.contains(&v.to_lowercase()) {
                            told(None, at.name);
                        }
                    }
                }
                _ => {}
            }
            c
        })
    }
}

/// Parts copied with a sheet, as against those two sheets may share.
const OWN: [&str; 14] = [
    "drawing",
    "vmlDrawing",
    "comments",
    "threadedComment",
    "table",
    "ctrlProp",
    "control",
    "chart",
    "chartEx",
    "chartUserShapes",
    "chartStyle",
    "chartColorStyle",
    "pivotTable",
    "diagramData",
];

/// What a name of a kind of relationship ends with.
fn kind_of(kind: &str) -> &str {
    kind.rsplit('/').next().unwrap_or_default()
}

/// Names of parts that are free.
#[derive(Default)]
pub(super) struct Free(HashMap<String, usize>);

impl Free {
    pub(super) fn like(&mut self, pkg: &Package<'_>, part: &str) -> String {
        let (stem, ext) = part.rsplit_once('.').unwrap_or((part, "xml"));
        let stem = stem.trim_end_matches(|c: char| c.is_ascii_digit());
        let n = self.0.entry(stem.to_lowercase()).or_insert(1);
        loop {
            let name = format!("{stem}{n}.{ext}");
            *n += 1;
            if !pkg.has(&name) {
                return name;
            }
        }
    }
}

/// Copies a part with the parts it has for itself.
struct Copier<'p, 'a> {
    pkg: &'p mut Package<'a>,
    free: &'p mut Free,
    /// The copies of this sheet, by the part they come from.
    made: BTreeMap<String, String>,
    bytes: &'p mut usize,
    slicers: usize,
}

impl Copier<'_, '_> {
    fn copy(&mut self, part: &str, depth: u32) -> Result<String, String> {
        if let Some(new) = self.made.get(&part.to_lowercase()) {
            return Ok(new.clone());
        }
        if depth > 8 {
            return Err(format!(
                "the parts of the sheet lie too deep in each other ({part})"
            ));
        }
        let data = self.pkg.read(part)?;
        *self.bytes = self.bytes.saturating_add(data.len());
        if *self.bytes > MAX_NEW_BYTES {
            return Err("the copies of the sheets would be too large".into());
        }
        let new = self.free.like(self.pkg, part);
        self.made.insert(part.to_lowercase(), new.clone());
        self.pkg.write(&new, data);
        let rels = rels_of(part);
        if !self.pkg.has(&rels) {
            return Ok(new);
        }
        let text = self.pkg.read_text(&rels)?;
        let mut targets: HashMap<String, String> = HashMap::new();
        for (id, kind, target) in relationships(self.pkg, part)? {
            let kind = kind_of(&kind);
            if kind == "queryTable" {
                return Err(
                    "a table of the sheet takes its rows from a query, which cannot be copied"
                        .into(),
                );
            }
            let to = if (OWN.contains(&kind) || kind == "diagramDrawing") && self.pkg.has(&target) {
                self.copy(&target, depth + 1)?
            } else {
                target
            };
            targets.insert(id, format!("/{to}"));
        }
        let mut slicers = 0;
        let out = patch::map_elements(&text, &mut |at| {
            if at.name != "Relationship" {
                return Change::default();
            }
            let kind = attr(at.attrs, "Type").unwrap_or_default();
            if matches!(kind_of(&kind), "slicer" | "timeline") {
                slicers += 1;
                return Change::gone();
            }
            let id = attr(at.attrs, "Id").unwrap_or_default();
            match targets.get(&*id) {
                Some(t) => Change::attr("Target", t.clone()),
                None => Change::default(),
            }
        })
        .map_err(|e| format!("the part {rels} cannot be read: {e}"))?;
        self.slicers += slicers;
        self.pkg
            .write(&rels_of(&new), out.unwrap_or(text).into_bytes());
        Ok(new)
    }
}

/// A part without elements that hold nothing any more.
pub(super) fn without_hollow(xml: String, names: &[&str]) -> Result<String, crate::xml::XmlError> {
    let mut xml = xml;
    loop {
        // Elements by whether something stands in them.
        let mut open: Vec<(bool, Span<usize>)> = Vec::new();
        let mut inside: Vec<&str> = Vec::new();
        let mut cut: Vec<(Span<usize>, String)> = Vec::new();
        let mut r = Reader::new(&xml);
        while let Some((t, span)) = r.next_token()? {
            match t {
                Token::Start { name, empty, .. } => {
                    if let Some(o) = open.last_mut() {
                        // A group of small charts has its colours as well.
                        o.0 |=
                            inside.last() != Some(&"sparklineGroup") || local(name) == "sparklines";
                    }
                    if !empty {
                        inside.push(local(name));
                        open.push((false, span));
                    } else if names.contains(&local(name)) {
                        cut.push((span, String::new()));
                    }
                }
                Token::End { name } => {
                    inside.pop();
                    if let Some((full, start)) = open.pop() {
                        if !full && names.contains(&local(name)) {
                            cut.push((start.start..span.end, String::new()));
                        }
                    }
                }
                _ => {}
            }
        }
        if cut.is_empty() {
            return Ok(xml);
        }
        cut.sort_by_key(|c| c.0.start);
        xml = replace(&xml, 0..xml.len(), &cut);
    }
}

/// A number made from texts, always the same for the same.
pub(super) fn hash(parts: &[&str]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    for b in parts.iter().flat_map(|p| p.bytes().chain([0xff])) {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// The marks of comments, such as `{0F8F…}`, which are there once only.
pub(super) fn new_marks(xml: &str, salt: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let mark = rest.get(..38).filter(|m| {
            m.ends_with('}')
                && m[1..37].chars().enumerate().all(|(i, c)| match i {
                    8 | 13 | 18 | 23 => c == '-',
                    _ => c.is_ascii_hexdigit(),
                })
        });
        match mark {
            // People are the same in all the workbook.
            Some(m)
                if out.len() > 9
                    && out.as_bytes()[out.len() - 10..].eq_ignore_ascii_case(b"personid=\"") =>
            {
                out.push_str(m);
                rest = &rest[38..];
            }
            Some(m) => {
                let m = m.to_uppercase();
                let (a, b) = (hash(&[salt, &m]), hash(&[&m, salt]));
                out.push_str(&format!(
                    "{{{:08X}-{:04X}-4{:03X}-8{:03X}-{:012X}}}",
                    a >> 32,
                    (a >> 16) & 0xffff,
                    a & 0xfff,
                    b >> 52,
                    b & 0xffff_ffff_ffff
                ));
                rest = &rest[38..];
            }
            None => {
                out.push('{');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A defined name as the workbook writes it.
struct Defined {
    tag: String,
    attrs: String,
    name: String,
    scope: Option<usize>,
    refers: String,
}

impl Work<'_, '_> {
    /// Which sheets there are after the steps.
    fn planned(&mut self, steps: &[EditSheet], filler: Option<&mut Filler>) -> Vec<Entry> {
        let mut all: Vec<Entry> = Vec::new();
        for (i, s) in self.book.sheets.iter().enumerate() {
            all.push(Entry {
                from: Some(i),
                copy: false,
                name: s.name.clone(),
                state: s.state.clone(),
            });
        }
        let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
        if let Some(filler) = filler {
            for i in 0..all.len() {
                if !all[i].name.contains("{{") {
                    continue;
                }
                let path = "/fill/sheets";
                match in_text(filler, &all[i].name, path, &[]) {
                    Ok(name) => {
                        let taken = all
                            .iter()
                            .enumerate()
                            .any(|(j, e)| j != i && same(&e.name, &name));
                        if let Err((message, hint)) = check_sheet_name(&name) {
                            self.err(path, format!("filled, {message}"), hint);
                        } else if taken {
                            self.err(
                                path,
                                format!("filled, two sheets have the name \"{name}\""),
                                None,
                            );
                        }
                        all[i].name = name;
                    }
                    Err(e) => self.wrong(e),
                }
            }
        }
        for (i, s) in steps.iter().enumerate() {
            let path = format!("/sheets/{i}");
            let find = |w: &mut Self, all: &[Entry], name: &str| {
                let at = all.iter().position(|e| same(&e.name, name.trim()));
                if at.is_none() {
                    let names: Vec<&str> = all.iter().map(|e| e.name.as_str()).collect();
                    let hint = suggest(name, &names).or_else(|| {
                        Some(format!(
                            "there are the sheets {}",
                            ellipsis(&names.join(", "), 300)
                        ))
                    });
                    w.err(&path, format!("there is no sheet \"{name}\" here"), hint);
                }
                at
            };
            let new = match s.step {
                SheetStep::Add => Some(&s.sheet),
                SheetStep::Copy | SheetStep::Rename => s.name.as_ref(),
                _ => None,
            };
            if let Some(name) = new {
                if let Err((message, hint)) = check_sheet_name(name) {
                    self.err(&path, message, hint);
                    continue;
                }
                // A sheet may be named anew in other letters only.
                let own = s.step == SheetStep::Rename && same(name, &s.sheet);
                if !own && all.iter().any(|e| same(&e.name, name)) {
                    self.err(&path, format!("there is a sheet \"{name}\" already"), None);
                    continue;
                }
            }
            let at = if s.step == SheetStep::Add {
                None
            } else {
                match find(self, &all, &s.sheet) {
                    Some(at) => Some(at),
                    None => continue,
                }
            };
            let entry = match (s.step, at) {
                (SheetStep::Add, _) => Entry {
                    from: None,
                    copy: false,
                    name: s.sheet.clone(),
                    state: "visible".into(),
                },
                (SheetStep::Copy, Some(at)) => {
                    if all[at].from.is_none() {
                        self.err(&path, "a sheet that is new itself cannot be copied", None);
                        continue;
                    }
                    Entry {
                        copy: true,
                        name: s.name.clone().unwrap_or_default(),
                        ..all[at].clone()
                    }
                }
                (SheetStep::Move, Some(at)) => all[at].clone(),
                (SheetStep::Rename, Some(at)) => {
                    all[at].name = s.name.clone().unwrap_or_default();
                    continue;
                }
                (SheetStep::Remove, Some(at)) => {
                    all.remove(at);
                    continue;
                }
                (SheetStep::Hide, Some(at)) => {
                    "hidden".clone_into(&mut all[at].state);
                    continue;
                }
                (_, Some(at)) => {
                    "visible".clone_into(&mut all[at].state);
                    continue;
                }
                (_, None) => continue,
            };
            let next = match (&s.before, &s.after) {
                (Some(n), _) | (_, Some(n)) => match find(self, &all, n) {
                    Some(j) => Some((j, s.before.is_some())),
                    None => continue,
                },
                _ => at.map(|at| (at, false)),
            };
            let mut to = next.map_or(all.len(), |(j, before)| j + usize::from(!before));
            if let (SheetStep::Move, Some(at)) = (s.step, at) {
                all.remove(at);
                to -= usize::from(at < to);
            }
            all.insert(to, entry);
            if all.len() > self.limits.sheets {
                let message = format!(
                    "the workbook would have more than {} sheets",
                    self.limits.sheets
                );
                self.err(&path, message, None);
                return all;
            }
        }
        if self.problems.is_empty() && !all.iter().any(|e| e.state == "visible") {
            self.err("/sheets", "no sheet would be left that can be seen", None);
        }
        all
    }

    /// Changes the sheets as the steps say, and fills their names. `None` if
    /// nothing changes.
    pub(super) fn shape(
        &mut self,
        steps: &[EditSheet],
        filler: Option<&mut Filler>,
    ) -> Result<Option<Shaped>, String> {
        if steps.len() > MAX_STEPS {
            let message = format!("up to {MAX_STEPS} changes of the sheets at a time");
            self.err("/sheets", message, None);
            return Ok(None);
        }
        let plan = self.planned(steps, filler);
        let before: Vec<Entry> = (self.book.sheets.iter().enumerate())
            .map(|(i, s)| Entry {
                from: Some(i),
                copy: false,
                name: s.name.clone(),
                state: s.state.clone(),
            })
            .collect();
        if !self.problems.is_empty() || plan == before {
            return Ok(None);
        }
        // A copy of a sheet that is gone or was renamed is a copy still: the
        // first one that is no copy is the sheet itself.
        let stays = |i: usize| plan.iter().any(|e| e.from == Some(i) && !e.copy);
        let gone: Vec<usize> = (0..before.len()).filter(|i| !stays(*i)).collect();
        if !gone.is_empty() && matches!(self.book.kind, BookKind::Macros | BookKind::MacroTemplate)
        {
            self.err(
                "/sheets",
                "sheets of a workbook with macros cannot be removed: the macros hold a module for each",
                Some("hide the sheet instead".into()),
            );
            return Ok(None);
        }
        let known = if self.has_formulas() {
            Some(self.earlier(&[]))
        } else {
            None
        };
        // Without its formulas the order of calculation means nothing.
        let mut free = Free::default();
        let mut bytes = 0usize;
        let mut parts: Vec<String> = Vec::new();
        let mut made: Vec<BTreeMap<String, String>> = Vec::new();
        let mut slicers = 0usize;
        let mut again: Vec<(usize, crate::model::Slicer)> = Vec::new();
        let mut again_timed: Vec<(usize, crate::model::Timeline)> = Vec::new();
        let copies: Vec<(usize, usize)> = (plan.iter().enumerate())
            .filter_map(|(i, e)| Some((i, e.from.filter(|_| e.copy)?)))
            .collect();
        for (i, from) in copies {
            let all = self.slicers_said(from)?;
            for (s, on) in all {
                // The sheet of the pivot tables as it is called afterwards.
                let on = on.and_then(|o| plan.iter().find(|e| e.from == Some(o) && !e.copy));
                let named = |pivots: &mut Vec<String>| {
                    if let Some(e) = on {
                        for p in pivots {
                            *p = format!("{}!{p}", crate::addr::quote_sheet(&e.name));
                        }
                    }
                };
                match s {
                    super::slicers::Said::Slicer(mut s) => {
                        named(&mut s.pivot.0);
                        again.push((i, s));
                    }
                    super::slicers::Said::Timeline(mut t) => {
                        named(&mut t.pivot.0);
                        again_timed.push((i, t));
                    }
                }
            }
            if again.len() + again_timed.len() > super::slicers::MAX_COPIED {
                return Err("the copies of the sheets would have too many slicers".into());
            }
        }
        for e in &plan {
            match e.from {
                Some(i) if e.copy => {
                    let part = self.book.sheets[i].part.clone();
                    let mut c = Copier {
                        pkg: &mut self.book.pkg,
                        free: &mut free,
                        made: BTreeMap::new(),
                        bytes: &mut bytes,
                        slicers: 0,
                    };
                    let name = &before[i].name;
                    let new = c
                        .copy(&part, 0)
                        .map_err(|e| format!("the sheet \"{name}\" cannot be copied: {e}"))?;
                    slicers += c.slicers;
                    made.push(c.made);
                    parts.push(new);
                }
                Some(i) => {
                    made.push(BTreeMap::new());
                    parts.push(self.book.sheets[i].part.clone());
                }
                None => {
                    let like = self.book.sheets.iter().find(|s| s.cells);
                    let like = like
                        .map_or("xl/worksheets/sheet1.xml", |s| &s.part)
                        .to_owned();
                    let new = free.like(&self.book.pkg, &like);
                    let xml = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetViews><sheetView workbookViewId=\"0\"/></sheetViews><sheetFormatPr defaultRowHeight=\"15\"/><sheetData/></worksheet>";
                    self.book.pkg.write(&new, xml.as_bytes().to_vec());
                    made.push(BTreeMap::new());
                    parts.push(new);
                }
            }
        }
        let tables = self.new_tables(&plan, &made)?;
        for (i, mut s) in again {
            if let Some(t) = &mut s.table
                && let Some(new) = tables[i].get(&t.to_lowercase())
            {
                t.clone_from(new);
            }
            self.slicers_again.push((plan[i].name.clone(), s));
        }
        for (i, t) in again_timed {
            self.timelines_again.push((plan[i].name.clone(), t));
        }
        self.tidy_copies(&plan, &parts, &made, slicers > 0)?;
        let dead = self.drop_slicers(&plan, &gone)?;

        // ----- what the sheets are called now -----
        let mut sheets: HashMap<String, usize> = HashMap::new();
        for (i, s) in before.iter().enumerate() {
            sheets.entry(s.name.to_lowercase()).or_insert(i);
        }
        let to: Vec<Option<String>> = (0..before.len())
            .map(|i| {
                let e = plan.iter().find(|e| e.from == Some(i) && !e.copy);
                e.map(|e| e.name.clone())
            })
            .collect();
        let changed: Vec<String> = (before.iter().zip(&to))
            .filter(|(b, t)| t.as_ref() != Some(&b.name))
            .map(|(b, _)| b.name.to_lowercase().replace('\'', "''"))
            .collect();
        let none = HashMap::new();
        let mut lost: HashSet<String> = (self.book.tables.iter())
            .filter(|t| gone.contains(&t.sheet))
            .map(|t| t.name.to_lowercase())
            .collect();
        let part = self.book.workbook_part.clone();
        let text = self.book.pkg.read_text(&part)?;
        let defined = defined(&text).map_err(|e| format!("the part {part} cannot be read: {e}"))?;
        // Names that name what is gone are gone, and so on.
        let mut more: Vec<String> = Vec::new();
        {
            let names = Names {
                sheets: &sheets,
                to: &to,
                changed: &changed,
                gone: &lost,
                own: None,
                tables: &none,
                broke: Cell::new(false),
                unread: Cell::new(0),
                texts: Cell::new(0),
            };
            for d in defined.iter().filter(|d| d.scope.is_none()) {
                names.text(&d.refers);
                if names.broke.get() {
                    more.push(d.name.to_lowercase());
                }
            }
        }
        if !more.is_empty() {
            let mut by: HashMap<String, Vec<&Defined>> = HashMap::new();
            for d in defined.iter().filter(|d| d.scope.is_none()) {
                for n in named_in(&d.refers) {
                    by.entry(n).or_default().push(d);
                }
            }
            while let Some(low) = more.pop() {
                if let Some(all) = by.get(&low) {
                    let all = all.iter().map(|d| d.name.to_lowercase());
                    more.extend(all.filter(|n| *n != low && !lost.contains(n)));
                }
                lost.insert(low);
            }
        }
        let names = |i: Option<usize>| Names {
            sheets: &sheets,
            to: &to,
            changed: &changed,
            gone: &lost,
            own: i.and_then(|i| Some((plan[i].from?, plan[i].name.as_str()))),
            tables: i.map_or(&none, |i| &tables[i]),
            broke: Cell::new(false),
            unread: Cell::new(0),
            texts: Cell::new(0),
        };
        self.new_workbook(&text, &plan, &parts, &defined, &names, &lost, &dead)?;
        self.new_links(&plan, &parts, &made, &gone)?;

        // ----- every formula -----
        let all = names(None);
        let (mut unread, mut texts) = (0usize, 0usize);
        let mut broken: Vec<(usize, CellRef)> = Vec::new();
        let others: RefCell<Vec<String>> = RefCell::new(Vec::new());
        let mut done: HashSet<String> = HashSet::new();
        let moved = !changed.is_empty() || !lost.is_empty();
        for (i, e) in plan.iter().enumerate() {
            if e.from.is_none() || !(e.copy || moved) {
                continue;
            }
            let own = names(Some(i));
            let names = if e.copy { &own } else { &all };
            let mut mine: Vec<(String, bool)> = vec![(parts[i].clone(), true)];
            if e.copy {
                let rest = made[i].values().filter(|p| **p != parts[i]);
                mine.extend(rest.map(|p| (p.clone(), false)));
            } else {
                for (_, kind, target) in relationships(&mut self.book.pkg, &parts[i])? {
                    let kind = kind_of(&kind);
                    if matches!(kind, "table" | "ctrlProp" | "vmlDrawing" | "drawing") {
                        mine.push((target, false));
                    }
                }
            }
            for (part, cells) in mine {
                if !self.book.pkg.has(&part) || !done.insert(part.to_lowercase()) {
                    continue;
                }
                if !(part.to_ascii_lowercase().ends_with(".xml") || part.ends_with(".vml")) {
                    continue;
                }
                let text = self.book.pkg.read_text(&part)?;
                let new = names.part(&text, cells, &mut |cell, what| match cell {
                    Some(c) => broken.push((i, c)),
                    None => others.borrow_mut().push(format!(
                        "{} of the sheet \"{}\"",
                        told(what),
                        e.name
                    )),
                });
                match new {
                    Ok(Some(new)) => self.book.pkg.write(&part, new.into_bytes()),
                    Ok(None) => {}
                    // The old form of notes and fields need not be in order.
                    Err(_) if part.ends_with(".vml") => {}
                    Err(e) => return Err(format!("the part {part} cannot be read: {e}")),
                }
            }
            if e.copy {
                unread += names.unread.get();
                texts += names.texts.get();
            }
        }
        if moved {
            let rest: Vec<String> = (self.book.pkg.names())
                .filter(|n| {
                    let n = n.to_ascii_lowercase();
                    n.ends_with(".xml")
                        && DATA_PARTS.iter().any(|d| n.contains(d))
                        && !n.contains("records")
                        && !done.contains(&n)
                })
                .map(str::to_owned)
                .collect();
            for part in rest {
                let text = self.book.pkg.read_text(&part)?;
                let new = all
                    .part(&text, false, &mut |_, what| {
                        others.borrow_mut().push(told(what).to_owned());
                    })
                    .map_err(|e| format!("the part {part} cannot be read: {e}"))?;
                if let Some(new) = new {
                    self.book.pkg.write(&part, new.into_bytes());
                }
            }
        }
        unread += all.unread.get();
        texts += all.texts.get();
        let mut others = others.into_inner();
        others.sort_unstable();
        others.dedup();
        if !others.is_empty() {
            let more = others.len().saturating_sub(5);
            let mut shown = others[..others.len().min(5)].join(", ");
            if more > 0 {
                shown.push_str(&format!(" and {more} more"));
            }
            self.err(
                "/sheets",
                format!("a sheet cannot be removed whose cells are read by others: {shown}"),
                Some("remove what reads it first, or hide the sheet".into()),
            );
            return Ok(None);
        }
        if unread > 0 {
            self.err(
                "/sheets",
                format!("{unread} formula(s) name a sheet that changes and cannot be read by Heseb, so they cannot follow"),
                None,
            );
            return Ok(None);
        }
        if texts > 0 {
            self.warn(
                "/sheets",
                format!("{texts} formula(s) hold the name of a sheet in a text, as INDIRECT(\"Old!A1\") does; such texts stay as they are"),
                None,
            );
        }

        // ----- the workbook as it is now -----
        let limits = self.book.limits.clone();
        self.book = Book::of(self.book.pkg.clone(), &limits)?;
        self.sheets.clear();
        for si in 0..self.book.sheets.len() {
            let sheet = if self.book.sheets[si].cells {
                Some(self.book.sheet(si)?)
            } else {
                None
            };
            self.sheets.push(sheet);
        }
        self.members.clear();
        self.arrays.clear();
        self.wide.clear();
        self.index_arrays()?;
        let order = |list: &[Entry]| -> Vec<Option<usize>> {
            list.iter().map(|e| e.from.filter(|_| !e.copy)).collect()
        };
        let stirred = self.asking(order(&plan) != order(&before));
        let earlier = known.map(|k| {
            let mut to: HashMap<usize, Vec<usize>> = HashMap::new();
            for (i, e) in plan.iter().enumerate() {
                if let Some(from) = e.from {
                    to.entry(from).or_default().push(i);
                }
            }
            let all = |k: Key| -> Vec<Key> {
                let to = to.get(&k.0).map_or(&[][..], Vec::as_slice);
                to.iter().map(|s| (*s, k.1, k.2)).collect()
            };
            Earlier {
                distrust: k.distrust.into_iter().flat_map(all).collect(),
                unsure: k.unsure.into_iter().flat_map(all).collect(),
                was: (k.was.into_iter())
                    .flat_map(|(k, v)| all(k).into_iter().map(move |k| (k, v.clone())))
                    .collect(),
            }
        });
        let names: Vec<String> = gone.iter().map(|i| before[*i].name.clone()).collect();
        let copies = plan.iter().enumerate().filter(|(_, e)| e.copy);
        Ok(Some(Shaped {
            copied: copies.map(|(i, _)| i).collect(),
            earlier,
            stirred,
            broken: (broken.into_iter())
                .map(|(s, c)| ((s, c.row, c.col), names.clone()))
                .collect(),
        }))
    }

    /// The formulas whose result hangs on the sheets as such. `order` says
    /// that there are others now, or in another order.
    fn asking(&self, order: bool) -> HashSet<Key> {
        self.formulas_with(&ASKING, order)
    }

    /// The formulas that hold one of some words, and with `order` those over
    /// several sheets.
    pub(super) fn formulas_with(&self, words: &[&str], order: bool) -> HashSet<Key> {
        let mut out = HashSet::new();
        for (si, sheet) in self.sheets.iter().enumerate() {
            let Some(sheet) = sheet else {
                continue;
            };
            let mut masters: Option<HashMap<_, _>> = None;
            for c in &sheet.cells {
                let Some(f) = &c.formula else {
                    continue;
                };
                let asks = |t: &str| {
                    let up = t.to_ascii_uppercase();
                    words.iter().any(|a| up.contains(a))
                        || order
                            && t.contains(':')
                            && t.contains('!')
                            && {
                                let mut span = false;
                                if let Ok(e) = parse_stored(t) {
                                    e.walk(|e| {
                                    span |= matches!(e, Expr::Ref(r) if matches!(r.sheet, Some(SheetRef::Span(..))));
                                });
                                }
                                span
                            }
                };
                let yes = if let crate::book::FormulaKind::SharedUse { group } = f.kind {
                    let masters = masters.get_or_insert_with(|| {
                        let all = shared_formulas(sheet);
                        all.into_iter()
                            .map(|(g, (_, e))| (g, e.is_none_or(|e| asks(&printed(&e)))))
                            .collect()
                    });
                    masters.get(&group).copied().unwrap_or(true)
                } else {
                    asks(&f.text)
                };
                if yes {
                    out.insert((si, c.row, c.col));
                }
            }
        }
        out
    }

    /// Gives the tables of copies names and numbers of their own. For each
    /// sheet the names by those they come from, in small letters.
    fn new_tables(
        &mut self,
        plan: &[Entry],
        made: &[BTreeMap<String, String>],
    ) -> Result<Vec<HashMap<String, String>>, String> {
        let mut out = vec![HashMap::new(); plan.len()];
        if !plan.iter().any(|e| e.copy) || self.book.tables.is_empty() {
            return Ok(out);
        }
        let mut taken: HashSet<String> = (self.book.names.iter().map(|n| &n.name))
            .chain(self.book.tables.iter().map(|t| &t.name))
            .map(|n| n.to_lowercase())
            .collect();
        let mut ids = patch::Ids::default();
        for t in &self.book.tables {
            let text = self.book.pkg.read_text(&t.part)?;
            let mut r = Reader::new(&text);
            while let Ok(Some((token, _))) = r.next_token() {
                if let Token::Start { attrs, .. } = token {
                    let id = attr(attrs, "id").and_then(|v| v.trim().parse::<u32>().ok());
                    id.into_iter().for_each(|id| ids.keep(id));
                    break;
                }
            }
        }
        let mut counts: HashMap<String, usize> = HashMap::new();
        let tables = self.book.tables.clone();
        for (i, e) in plan.iter().enumerate().filter(|(_, e)| e.copy) {
            for t in tables.iter().filter(|t| Some(t.sheet) == e.from) {
                let Some(part) = made[i].get(&t.part.to_lowercase()) else {
                    continue;
                };
                let stem = t.name.trim_end_matches(|c: char| c.is_ascii_digit());
                let stem = if stem.is_empty() { &t.name } else { stem };
                let n = counts.entry(stem.to_lowercase()).or_insert(1);
                let name = loop {
                    *n += 1;
                    let mut name = format!("{stem}{n}");
                    // A name such as AB12 is a cell.
                    if crate::addr::Range::parse(&name).is_some() {
                        name = format!("{stem}_{n}");
                    }
                    if taken.insert(name.to_lowercase()) {
                        break name;
                    }
                };
                let id = ids.next(i32::MAX as u32);
                let text = self.book.pkg.read_text(part)?;
                let new = patch::set_attributes(
                    &text,
                    0,
                    "table",
                    &[
                        ("id", &id.to_string()),
                        ("name", &name),
                        ("displayName", &name),
                    ],
                )
                .map_err(|e| format!("the part {part} cannot be read: {e}"))?;
                self.book.pkg.write(part, new.unwrap_or(text).into_bytes());
                out[i].insert(t.name.to_lowercase(), name);
            }
        }
        Ok(out)
    }

    /// Takes out of the copies what a sheet has for itself alone.
    fn tidy_copies(
        &mut self,
        plan: &[Entry],
        parts: &[String],
        made: &[BTreeMap<String, String>],
        slicers: bool,
    ) -> Result<(), String> {
        for (i, e) in plan.iter().enumerate().filter(|(_, e)| e.copy) {
            for part in made[i].values() {
                let low = part.to_ascii_lowercase();
                if !low.ends_with(".xml") {
                    continue;
                }
                let mut text = self.book.pkg.read_text(part)?;
                let bad = |e: crate::xml::XmlError| format!("the part {part} cannot be read: {e}");
                if low.contains("comment") {
                    text = new_marks(&text, &e.name);
                }
                let sheet = *part == parts[i];
                let mut cut = false;
                let new = patch::map_elements(&text, &mut |at| match at.name {
                    "sheetData" => Change::skip(),
                    "worksheet" | "chartsheet" | "table" if at.depth == 0 => Change {
                        drop: vec!["xr:uid"],
                        ..Change::default()
                    },
                    "sheetPr" if sheet => Change {
                        drop: vec!["codeName"],
                        ..Change::default()
                    },
                    "sheetView" if sheet => Change {
                        drop: vec!["tabSelected"],
                        ..Change::default()
                    },
                    "slicerList" | "timelineRefs" if slicers => {
                        cut = true;
                        Change::gone()
                    }
                    _ => Change::default(),
                })
                .map_err(bad)?;
                text = new.unwrap_or(text);
                if slicers && low.contains("drawing") {
                    text = without_slicers(&text).map_err(bad)?;
                }
                if cut {
                    text = without_hollow(text, &["ext", "extLst"]).map_err(bad)?;
                }
                self.book.pkg.write(part, text.into_bytes());
            }
        }
        Ok(())
    }

    /// Lets go of the slicers and timelines that only sheets had that are
    /// gone. Gives the names that stand for them, in small letters.
    fn drop_slicers(&mut self, plan: &[Entry], gone: &[usize]) -> Result<HashSet<String>, String> {
        let mut dead: HashSet<String> = HashSet::new();
        if gone.is_empty() {
            return Ok(dead);
        }
        let home = self.book.workbook_part.clone();
        // What the slicers of the sheets that stay filter by.
        let mut used: HashSet<String> = HashSet::new();
        for e in plan.iter().filter(|e| !e.copy) {
            let Some(i) = e.from else { continue };
            let part = self.book.sheets[i].part.clone();
            for (_, kind, target) in relationships(&mut self.book.pkg, &part)? {
                if !matches!(kind_of(&kind), "slicer" | "timeline") || !self.book.pkg.has(&target) {
                    continue;
                }
                let text = self.book.pkg.read_text(&target)?;
                patch::map_elements(&text, &mut |at| {
                    if matches!(at.name, "slicer" | "timeline") {
                        used.extend(attr(at.attrs, "cache").map(|c| c.to_lowercase()));
                    }
                    Change::default()
                })
                .map_err(|e| format!("the part {target} cannot be read: {e}"))?;
            }
        }
        let ids = self.sheet_ids()?;
        let dead_ids: HashSet<&String> = gone.iter().filter_map(|i| ids.get(*i)).collect();
        let mut dead_tables: HashSet<String> = HashSet::new();
        let tables: Vec<String> = (self.book.tables.iter())
            .filter(|t| gone.contains(&t.sheet))
            .map(|t| t.part.clone())
            .collect();
        for part in tables {
            let text = self.book.pkg.read_text(&part)?;
            let mut r = Reader::new(&text);
            while let Ok(Some((token, _))) = r.next_token() {
                if let Token::Start { attrs, .. } = token {
                    dead_tables.extend(attr(attrs, "id").map(std::borrow::Cow::into_owned));
                    break;
                }
            }
        }
        for (_, kind, target) in relationships(&mut self.book.pkg, &home)? {
            if !matches!(kind_of(&kind), "slicerCache" | "timelineCache")
                || !self.book.pkg.has(&target)
            {
                continue;
            }
            let text = self.book.pkg.read_text(&target)?;
            let (mut name, mut left, mut cut) = (String::new(), 0usize, false);
            let new = patch::map_elements(&text, &mut |at| {
                match at.name {
                    "slicerCacheDefinition" | "timelineCacheDefinition" => {
                        name = attr(at.attrs, "name").unwrap_or_default().to_lowercase();
                    }
                    "pivotTable" => {
                        if attr(at.attrs, "tabId")
                            .is_some_and(|t| dead_ids.contains(&t.into_owned()))
                        {
                            cut = true;
                            return Change::gone();
                        }
                        left += 1;
                    }
                    "tableSlicerCache" => {
                        if attr(at.attrs, "tableId").is_some_and(|t| dead_tables.contains(&*t)) {
                            cut = true;
                        } else {
                            left += 1;
                        }
                    }
                    _ => {}
                }
                Change::default()
            })
            .map_err(|e| format!("the part {target} cannot be read: {e}"))?;
            if !used.contains(&name) {
                dead.insert(name);
                self.book.pkg.remove(&target);
            } else if cut && left == 0 {
                self.err(
                    "/sheets",
                    "a sheet cannot be removed whose table is filtered by a slicer on another sheet",
                    Some("remove that sheet as well, or hide this one".into()),
                );
            } else if let Some(new) = new {
                self.book.pkg.write(&target, new.into_bytes());
            }
        }
        Ok(dead)
    }

    /// The numbers the file has for its sheets.
    fn sheet_ids(&mut self) -> Result<Vec<String>, String> {
        let part = self.book.workbook_part.clone();
        let text = self.book.pkg.read_text(&part)?;
        let mut out = Vec::new();
        patch::map_elements(&text, &mut |at| {
            if at.name == "sheet" && at.depth == 2 {
                out.push(attr(at.attrs, "sheetId").unwrap_or_default().into_owned());
            }
            Change::default()
        })
        .map_err(|e| format!("the part {part} cannot be read: {e}"))?;
        Ok(out)
    }

    /// The workbook with its new list of sheets and names.
    #[allow(clippy::too_many_arguments)]
    fn new_workbook<'n>(
        &mut self,
        text: &str,
        plan: &[Entry],
        parts: &[String],
        defined: &[Defined],
        names: &dyn Fn(Option<usize>) -> Names<'n>,
        lost: &HashSet<String>,
        dead: &HashSet<String>,
    ) -> Result<(), String> {
        let part = self.book.workbook_part.clone();
        let bad = |e: crate::xml::XmlError| format!("the part {part} cannot be read: {e}");
        let caches = self.dead_caches(plan)?;
        // The links of parts that are gone.
        let mut dead_links: HashSet<String> = HashSet::new();
        for (id, kind, target) in relationships(&mut self.book.pkg, &part)? {
            if matches!(kind_of(&kind), "slicerCache" | "timelineCache")
                && !self.book.pkg.has(&target)
            {
                dead_links.insert(id);
            }
        }
        dead_links.extend(caches.values().cloned());

        let mut sheet_tags: Vec<(String, String)> = Vec::new();
        let mut new: Vec<(Span<usize>, String)> = Vec::new();
        let mut view: Vec<(Span<usize>, String, String, bool)> = Vec::new();
        let mut r = Reader::new(text);
        let mut top = 0u32;
        let mut ids = patch::Ids::default();
        let mut prefix = String::new();
        while let Some((t, span)) = r.next_token().map_err(bad)? {
            let Token::Start { name, attrs, empty } = t else {
                continue;
            };
            let depth = r.depth() - usize::from(!empty);
            match local(name) {
                _ if depth == 0 => name[..name.len() - local(name).len()].clone_into(&mut prefix),
                "sheet" if depth == 2 => {
                    sheet_tags.push((name.to_owned(), attrs.to_owned()));
                    let id = attr(attrs, "sheetId").and_then(|v| v.trim().parse::<u32>().ok());
                    id.into_iter().for_each(|id| ids.keep(id));
                }
                "workbookView" if depth == 2 => {
                    view.push((span, name.to_owned(), attrs.to_owned(), empty));
                }
                "pivotCache" | "slicerCache" | "timelineCacheRef" => {
                    let link = crate::xml::attr_local(attrs, "id");
                    if link.is_some_and(|l| dead_links.contains(&*l)) {
                        let end = if empty {
                            span.end
                        } else {
                            r.skip_element().map_err(bad)?.1
                        };
                        new.push((span.start..end, String::new()));
                    }
                }
                _ => top += 1,
            }
        }
        let _ = top;
        if sheet_tags.len() != self.book.sheets.len() {
            return Err(format!(
                "the part {part} lists its sheets in a way Heseb does not know"
            ));
        }
        // ----- the list of sheets -----
        let mut list = String::new();
        for (i, e) in plan.iter().enumerate() {
            let (tag, attrs) = &sheet_tags[e.from.unwrap_or(0)];
            let link = crate::xml::Attrs::new(attrs)
                .flatten()
                .find(|a| {
                    !a.name.starts_with("xmlns") && a.name.contains(':') && local(a.name) == "id"
                })
                .map(|a| a.name.to_owned())
                .ok_or_else(|| format!("the part {part} names a sheet without its part"))?;
            list.push_str(&format!("<{tag} name=\"{}\"", escape_attr(&e.name)));
            let own = e.from.is_some() && !e.copy;
            if !own {
                // Excel knows no higher ones.
                let next_id = ids.next(65_534);
                list.push_str(&format!(" sheetId=\"{next_id}\""));
            }
            if e.state != "visible" {
                list.push_str(&format!(" state=\"{}\"", escape_attr(&e.state)));
            }
            if own {
                copy_attrs(&mut list, attrs, &["name", "state"]);
            } else {
                list.push_str(&format!(" {link}=\"{}\"", self.link_of(&parts[i], i)));
            }
            list.push_str("/>");
        }
        let place = |name: &str| -> Result<Option<(Span<usize>, Span<usize>)>, String> {
            let mut r = Reader::new(text);
            while let Some((t, span)) = r.next_token().map_err(bad)? {
                if let Token::Start { name: n, empty, .. } = t {
                    if local(n) == name && r.depth() - usize::from(!empty) == 1 {
                        if empty {
                            return Ok(Some((span.clone(), span.end..span.end)));
                        }
                        let (inner, end) = r.skip_element().map_err(bad)?;
                        return Ok(Some((span.start..end, inner)));
                    }
                }
            }
            Ok(None)
        };
        let (sheets_at, inner) = place("sheets")?.ok_or("the workbook lists no sheets")?;
        new.push((inner, list));

        // ----- the names -----
        let at_now = |from: usize| plan.iter().position(|e| e.from == Some(from) && !e.copy);
        let all = names(None);
        let mut out = String::new();
        let write = |out: &mut String, d: &Defined, scope: Option<usize>, refers: &str| {
            out.push_str(&format!("<{}", d.tag));
            copy_attrs(out, &d.attrs, &["localSheetId"]);
            if let Some(s) = scope {
                out.push_str(&format!(" localSheetId=\"{s}\""));
            }
            out.push_str(&format!(">{}</{}>", escape_text(refers), d.tag));
        };
        let mut removed: Vec<&str> = Vec::new();
        for d in defined {
            let low = d.name.to_lowercase();
            if d.scope.is_none() && (lost.contains(&low) || dead.contains(&low)) {
                if lost.contains(&low) {
                    removed.push(&d.name);
                }
                continue;
            }
            let scope = match d.scope {
                Some(s) => match at_now(s) {
                    Some(s) => Some(s),
                    None => continue,
                },
                None => None,
            };
            let refers = all.text(&d.refers);
            if all.broke.get() {
                let message = format!(
                    "a sheet cannot be removed whose cells the name \"{}\" reads",
                    d.name
                );
                self.err("/sheets", message, None);
            }
            write(&mut out, d, scope, refers.as_deref().unwrap_or(&d.refers));
        }
        if !removed.is_empty() {
            removed.truncate(8);
            let message = format!(
                "names for cells of a sheet that was removed are gone as well: {}",
                removed.join(", ")
            );
            self.warn("/sheets", message, None);
        }
        for (i, e) in plan.iter().enumerate() {
            let Some(from) = e.from.filter(|_| e.copy) else {
                continue;
            };
            let own = names(Some(i));
            let home = self.book.sheets[from].name.to_lowercase();
            for d in defined {
                let here = d.scope == Some(from);
                let double = || {
                    let mut all = defined.iter().filter(|o| o.scope == Some(from));
                    all.any(|o| crate::formula::value::same_name(&o.name, &d.name))
                };
                // A name of the workbook for cells of the sheet gets one of
                // the same name on the copy for the cells there.
                let about = d.scope.is_none()
                    && d.refers.contains('!')
                    && !double()
                    && {
                        let mut named = false;
                        let body = d.refers.trim();
                        if let Ok(e) = parse_stored(body.strip_prefix('=').unwrap_or(body)) {
                            e.walk(|e| {
                            named |= matches!(e, Expr::Ref(r) if matches!(&r.sheet, Some(SheetRef::One(s)) if s.to_lowercase() == home));
                        });
                        }
                        named
                    };
                if !here && !about {
                    continue;
                }
                let refers = own.text(&d.refers);
                if own.broke.get() || own.unread.get() > 0 {
                    continue;
                }
                write(&mut out, d, Some(i), refers.as_deref().unwrap_or(&d.refers));
            }
        }
        if all.unread.get() > 0 {
            let message = format!(
                "{} name(s) name a sheet that changes and cannot be read by Heseb",
                all.unread.get()
            );
            self.err("/sheets", message, None);
        }
        match place("definedNames")? {
            Some((_, inner)) if !out.is_empty() => new.push((inner, out)),
            Some((all, _)) => new.push((all, String::new())),
            None if !out.is_empty() => {
                let out = format!("<{prefix}definedNames>{out}</{prefix}definedNames>");
                new.push((sheets_at.end..sheets_at.end, out));
            }
            None => {}
        }
        // ----- the tab that is in front -----
        for (span, tag, attrs, empty) in view {
            let old = |k: &str| attr(&attrs, k).and_then(|v| v.trim().parse::<usize>().ok());
            let seen = |i: usize| plan.get(i).is_some_and(|e| e.state == "visible");
            let first = (0..plan.len()).find(|i| seen(*i)).unwrap_or(0);
            let active = at_now(old("activeTab").unwrap_or(0)).filter(|i| seen(*i));
            let active = active.unwrap_or(first);
            let mut t = format!("<{tag}");
            copy_attrs(&mut t, &attrs, &["activeTab", "firstSheet"]);
            if active > 0 {
                t.push_str(&format!(" activeTab=\"{active}\""));
            }
            if let Some(f) = old("firstSheet")
                .and_then(at_now)
                .filter(|f| *f > 0 && *f <= active)
            {
                t.push_str(&format!(" firstSheet=\"{f}\""));
            }
            t.push_str(if empty { "/>" } else { ">" });
            new.push((span, t));
        }
        new.sort_by_key(|n| (n.0.start, n.0.end));
        let mut out = replace(text, 0..text.len(), &new);
        if !dead_links.is_empty() {
            out = without_hollow(
                out,
                &[
                    "pivotCaches",
                    "slicerCaches",
                    "timelineCacheRefs",
                    "ext",
                    "extLst",
                ],
            )
            .map_err(bad)?;
        }
        self.book.pkg.write(&part, out.into_bytes());
        // The links of the workbook.
        let rels = rels_of(&part);
        let text = self.book.pkg.read_text(&rels)?;
        let gone: HashSet<String> = (self.book.sheets.iter().enumerate())
            .filter(|(i, _)| at_now(*i).is_none())
            .map(|(_, s)| s.part.to_lowercase())
            .collect();
        let mut kinds: HashMap<String, String> = HashMap::new();
        for (_, kind, target) in relationships(&mut self.book.pkg, &part)? {
            kinds.insert(target.to_lowercase(), kind);
        }
        let bad = |e: crate::xml::XmlError| format!("the part {rels} cannot be read: {e}");
        let out = patch::map_elements(&text, &mut |at| {
            let outside = attr(at.attrs, "TargetMode").as_deref() == Some("External");
            let target = attr(at.attrs, "Target").filter(|_| !outside);
            let target = target.and_then(|t| resolve(&part, &t));
            let id = attr(at.attrs, "Id");
            let cut = at.name == "Relationship"
                && (target.is_some_and(|t| gone.contains(&t.to_lowercase()))
                    || id.is_some_and(|i| dead_links.contains(&*i)));
            if cut {
                Change::gone()
            } else {
                Change::default()
            }
        })
        .map_err(bad)?;
        let mut out = out.unwrap_or(text);
        let end = out
            .rfind("</")
            .ok_or_else(|| format!("the part {rels} holds no links"))?;
        let tag = &out[end + 2..];
        let prefix = tag.split_once(':').map_or("", |(p, _)| p).to_owned();
        let prefix = if prefix.is_empty() {
            prefix
        } else {
            format!("{prefix}:")
        };
        let mut more = String::new();
        for (i, e) in plan.iter().enumerate() {
            if e.from.is_some() && !e.copy {
                continue;
            }
            let kind = e
                .from
                .and_then(|f| kinds.get(&self.book.sheets[f].part.to_lowercase()).cloned())
                .unwrap_or_else(|| {
                    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet"
                        .into()
                });
            more.push_str(&format!(
                "<{prefix}Relationship Id=\"{}\" Type=\"{}\" Target=\"/{}\"/>",
                self.link_of(&parts[i], i),
                escape_attr(&kind),
                escape_attr(&parts[i])
            ));
        }
        out.insert_str(end, &more);
        self.book.pkg.write(&rels, out.into_bytes());
        Ok(())
    }

    /// The name of the link to a new sheet.
    fn link_of(&self, part: &str, index: usize) -> String {
        format!("heseb{index}x{:08x}", hash(&[part]) & 0xffff_ffff)
    }

    /// The stores of pivot tables that only sheets had that are gone: their
    /// numbers with their links.
    fn dead_caches(&mut self, plan: &[Entry]) -> Result<HashMap<String, String>, String> {
        let home = self.book.workbook_part.clone();
        let mut mine: HashSet<String> = HashSet::new();
        let mut others: HashSet<String> = HashSet::new();
        for i in 0..self.book.sheets.len() {
            let stays = plan.iter().any(|e| e.from == Some(i));
            let part = self.book.sheets[i].part.clone();
            for (_, kind, target) in relationships(&mut self.book.pkg, &part)? {
                if kind_of(&kind) != "pivotTable" {
                    continue;
                }
                for (_, kind, cache) in relationships(&mut self.book.pkg, &target)? {
                    if kind_of(&kind) == "pivotCacheDefinition" {
                        if stays { &mut others } else { &mut mine }.insert(cache.to_lowercase());
                    }
                }
            }
        }
        let mut out = HashMap::new();
        for (id, kind, target) in relationships(&mut self.book.pkg, &home)? {
            let low = target.to_lowercase();
            if kind_of(&kind) == "pivotCacheDefinition"
                && mine.contains(&low)
                && !others.contains(&low)
            {
                out.insert(low, id);
            }
        }
        Ok(out)
    }

    /// What the package says of its parts: those that are new, and no more
    /// of those that are gone.
    fn new_links(
        &mut self,
        plan: &[Entry],
        parts: &[String],
        made: &[BTreeMap<String, String>],
        gone: &[usize],
    ) -> Result<(), String> {
        // Parts that nothing leads to any more go as well.
        let mut dead: HashSet<String> = HashSet::new();
        if !gone.is_empty() {
            let mut live: HashSet<String> = HashSet::new();
            let mut todo: Vec<String> = vec![String::new()];
            while let Some(p) = todo.pop() {
                for (_, _, t) in relationships(&mut self.book.pkg, &p)? {
                    if live.insert(t.to_lowercase()) {
                        todo.push(t);
                    }
                }
            }
            let mut todo: Vec<String> = gone
                .iter()
                .map(|i| self.book.sheets[*i].part.clone())
                .collect();
            let home = self.book.workbook_part.to_lowercase();
            while let Some(p) = todo.pop() {
                let low = p.to_lowercase();
                if live.contains(&low) || low == home || !dead.insert(low) {
                    continue;
                }
                for (_, _, t) in relationships(&mut self.book.pkg, &p)? {
                    todo.push(t);
                }
            }
            // Stores that went with the sheets hang on pivot tables there.
            for p in &dead {
                self.book.pkg.remove(p);
                self.book.pkg.remove(&rels_of(p));
            }
        }
        let types = "[Content_Types].xml";
        let text = self.book.pkg.read_text(types)?;
        let bad = |e: crate::xml::XmlError| format!("the part {types} cannot be read: {e}");
        let mut known: HashMap<String, String> = HashMap::new();
        let mut tag = String::from("Override");
        let out = patch::map_elements(&text, &mut |at| {
            if at.name != "Override" {
                return Change::default();
            }
            let part = attr(at.attrs, "PartName").unwrap_or_default();
            let part = part.trim_start_matches('/').to_lowercase();
            let kind = attr(at.attrs, "ContentType").unwrap_or_default();
            let cut = !self.book.pkg.has(&part);
            known.insert(part, kind.into_owned());
            if cut {
                Change::gone()
            } else {
                Change::default()
            }
        })
        .map_err(bad)?;
        let mut out = out.unwrap_or(text);
        let end = out
            .rfind("</")
            .ok_or_else(|| format!("the part {types} is empty"))?;
        if let Some((p, _)) = out[end + 2..].split_once(':') {
            tag = format!("{p}:Override");
        }
        let mut more = String::new();
        let mut say = |part: &str, kind: &str| {
            more.push_str(&format!(
                "<{tag} PartName=\"/{}\" ContentType=\"{}\"/>",
                escape_attr(part),
                escape_attr(kind)
            ));
        };
        for (i, e) in plan.iter().enumerate() {
            if e.from.is_none() {
                say(
                    &parts[i],
                    "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml",
                );
            }
            for (old, new) in &made[i] {
                if let Some(kind) = known.get(old) {
                    say(new, kind);
                }
            }
        }
        out.insert_str(end, &more);
        self.book.pkg.write(types, out.into_bytes());
        // What the file says of its sheets elsewhere would be wrong now.
        for (_, kind, part) in relationships(&mut self.book.pkg, "")? {
            if kind_of(&kind) == "extended-properties" && self.book.pkg.has(&part) {
                let text = self.book.pkg.read_text(&part)?;
                let new = patch::remove_elements(&text, &mut |n, _| {
                    matches!(n, "HeadingPairs" | "TitlesOfParts")
                })
                .map_err(|e| format!("the part {part} cannot be read: {e}"))?;
                if let Some(new) = new {
                    self.book.pkg.write(&part, new.into_bytes());
                }
            }
        }
        Ok(())
    }

    /// Formulas that read what is gone and were given nothing new.
    pub(super) fn tell_broken(&mut self, broken: &[(Key, Vec<String>)], now: &dyn Fn(Key) -> Key) {
        let left: Vec<Key> = (broken.iter())
            .map(|(k, _)| now(*k))
            .filter(|k| !self.ops.contains_key(k))
            .collect();
        let Some((_, names)) = broken.first().filter(|_| !left.is_empty()) else {
            return;
        };
        let shown: Vec<String> = left.iter().take(8).map(|k| self.place(*k)).collect();
        let more = if left.len() > 8 {
            format!(" and {} more", left.len() - 8)
        } else {
            String::new()
        };
        let message = format!(
            "{} formula(s) read cells of what is removed ({}): {}{more}",
            left.len(),
            names.join(", "),
            shown.join(", ")
        );
        self.err(
            "/sheets",
            message,
            Some("give these cells a new content under \"cells\", or hide the sheet".into()),
        );
    }
}

/// What an element is called for a reader.
fn told(element: &str) -> &'static str {
    match element {
        "worksheetSource" | "rangeSet" => "a pivot table",
        "f" | "sqref" => "a chart or a rule",
        "formula" | "formula1" | "formula2" | "cfvo" => "a rule",
        "calculatedColumnFormula" | "totalsRowFormula" => "a column of a table",
        "dataRef" => "a consolidation",
        _ => "a shape or a field",
    }
}

/// The defined names of a workbook.
fn defined(text: &str) -> Result<Vec<Defined>, crate::xml::XmlError> {
    let mut out = Vec::new();
    let mut r = Reader::new(text);
    while let Some((t, _)) = r.next_token()? {
        let Token::Start { name, attrs, empty } = t else {
            continue;
        };
        if local(name) != "definedName" || empty {
            continue;
        }
        let (tag, attrs) = (name.to_owned(), attrs.to_owned());
        let refers = r.text()?;
        out.push(Defined {
            name: attr(&attrs, "name").unwrap_or_default().into_owned(),
            scope: attr(&attrs, "localSheetId").and_then(|s| s.trim().parse().ok()),
            tag,
            attrs,
            refers,
        });
    }
    Ok(out)
}

/// A drawing without the boxes of slicers and timelines.
fn without_slicers(xml: &str) -> Result<String, crate::xml::XmlError> {
    let mut cut: Vec<(Span<usize>, String)> = Vec::new();
    // Where the box begins that is read, and how deep it stands.
    let mut open: Option<(usize, usize)> = None;
    let mut slicer = false;
    let mut r = Reader::new(xml);
    while let Some((t, span)) = r.next_token()? {
        match t {
            Token::Start { name, empty, .. }
                if open.is_none() && !empty && local(name).ends_with("Anchor") =>
            {
                open = Some((span.start, r.depth()));
                slicer = false;
            }
            Token::Start { name, attrs, .. } if local(name) == "graphicData" => {
                slicer |= attr(attrs, "uri")
                    .is_some_and(|u| u.ends_with("/slicer") || u.ends_with("/timeslicer"));
            }
            Token::End { .. } => {
                if let Some((start, _)) = open.filter(|o| r.depth() < o.1) {
                    if slicer {
                        cut.push((start..span.end, String::new()));
                    }
                    open = None;
                }
            }
            _ => {}
        }
    }
    Ok(replace(xml, 0..xml.len(), &cut))
}
