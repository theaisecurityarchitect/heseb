//! How the sheets of an existing workbook are laid out: merged cells, tables
//! over cells that are there, what stays in place, the view, protection and
//! print. What the instructions do not name stays as it is.
//!
//! The words are those of new workbooks, so a small new workbook is made of
//! them, and the elements it has are put into the sheets.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde_json::{Value as Json, json};

use super::add::Which;
use super::fill::replace;
use super::graft::{MAIN, RELATION, TYPES, join_list, opened, relate, tops, with};
use super::patch::{self, Change, coded};
use super::{Edit, Work, esc, grow};
use crate::addr::{MAX_COLS, MAX_ROWS, Range, quote_sheet};
use crate::book::FormulaKind;
use crate::build::{check_name, ellipsis, plain, table_style};
use crate::color::Color;
use crate::decode::{Cx, Decode, Defs};
use crate::files::Files;
use crate::formula::Value;
use crate::model::{FilterSpec, Freeze, Margins, Print, ProtectSpec, Sheet, TableFilter, Workbook};
use crate::object;
use crate::package::{Package, PackageLimits};
use crate::xml::{XmlError, attr, escape_attr, escape_text};

/// The most merged cells of a sheet.
const MAX_MERGED: usize = 100_000;
/// The most tables laid over cells at a time.
const MAX_TABLES: usize = 1000;

/// Something, or `false` to take it away.
#[derive(Debug, Clone, PartialEq)]
pub struct OrNot<T>(pub Option<T>);

impl<T: Decode> Decode for OrNot<T> {
    fn decode(v: &Json, cx: &mut Cx) -> Option<Self> {
        match v {
            Json::Bool(false) => Some(Self(None)),
            _ => T::decode(v, cx).map(|t| Self(Some(t))),
        }
    }

    fn schema(defs: &mut Defs) -> Json {
        json!({ "anyOf": [{ "const": false }, T::schema(defs)] })
    }
}

/// How a sheet is printed, with the words that were said.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EditPrint {
    print: Print,
    said: BTreeSet<String>,
}

/// The words that take something away with `false`.
const PRINT_OFF: [&str; 7] = [
    "area",
    "repeat_rows",
    "repeat_columns",
    "fit",
    "scale",
    "header",
    "footer",
];

impl Decode for EditPrint {
    fn decode(v: &Json, cx: &mut Cx) -> Option<Self> {
        let Json::Object(map) = v else {
            cx.expected("an object", v);
            return None;
        };
        let mut rest = map.clone();
        rest.retain(|k, v| *v != Json::Bool(false) || !PRINT_OFF.contains(&k.as_str()));
        let print = Print::decode(&Json::Object(rest), cx)?;
        let mut said: BTreeSet<String> = map.keys().cloned().collect();
        if let Some(Json::Object(m)) = map.get("margins") {
            said.extend(m.keys().map(|k| format!("margins/{k}")));
        }
        Some(Self { print, said })
    }

    fn schema(defs: &mut Defs) -> Json {
        let print = Print::schema(defs);
        json!({
            "description": "How the sheet is printed. What is not named stays. false takes away \"area\", \"repeat_rows\", \"repeat_columns\", \"fit\", \"scale\", \"header\" and \"footer\".",
            "anyOf": [print]
        })
    }
}

object! {
    /// A table laid over cells that are there. The cells keep their content and looks.
    pub struct EditTableOver {
        /// All its cells with the header row and, if it has one, the totals row, such as "A1:D20". The names of the columns are the texts of the header.
        pub range: String,
        /// The name, used in formulas: Sales[Amount]. By default Table1, Table2 and so on.
        pub name: Option<String>,
        /// The look: "light1" to "light21", "medium1" to "medium28", "dark1" to "dark11", or "none".
        pub style: Option<String>,
        /// Whether the first row is a header. Without one the columns are called Column1, Column2 and so on, and there are no filter buttons.
        pub header: bool = true,
        /// Whether the last row holds totals: texts and formulas such as "=SUBTOTAL(109,B2:B19)".
        pub totals: bool,
        /// Whether rows are striped.
        pub banded_rows: bool = true,
        /// Whether columns are striped.
        pub banded_columns: bool,
        /// Whether the first column stands out.
        pub first_column: bool,
        /// Whether the last column stands out.
        pub last_column: bool,
        /// Whether the header has filter buttons (it has by default), or what is shown by column: { "Region": { "only": ["East"] } }.
        pub filter: TableFilter,
    }
    required(range)
}

object! {
    /// How a sheet is laid out. What is not named stays. The places are those of the finished sheet.
    pub struct EditLayout {
        /// Cells to merge, such as ["A1:D1"]. Only the first cell of each may hold something.
        pub merge: Vec<String>,
        /// Merged cells to take apart: true for all, or those that touch these cells.
        pub unmerge: Which,
        /// Tables to lay over cells that are there.
        pub tables: Vec<EditTableOver>,
        /// What stays in place while the rest scrolls, or false for nothing.
        pub freeze: Option<OrNot<Freeze>>,
        /// Where the window is split, or false.
        pub split: Option<OrNot<Freeze>>,
        /// The zoom in per cent, from 10 to 400.
        pub zoom: Option<u16>,
        /// Whether the grid lines are seen.
        pub gridlines: Option<bool>,
        /// Whether zeros are seen.
        pub show_zeros: Option<bool>,
        /// Whether the sheet runs from right to left.
        pub right_to_left: Option<bool>,
        /// The colour of the tab, or false for none.
        pub tab_color: Option<OrNot<Color>>,
        /// The protection of the sheet, or false to take it off.
        pub protect: Option<ProtectSpec>,
        /// Buttons to filter a range with its header row, such as "A1:F20", or an object with conditions: { "range": "A1:F20", "columns": { "Region": { "only": ["East"] } } }; false to take them away.
        pub filter: Option<OrNot<FilterSpec>>,
        /// How the sheet is printed.
        pub print: Option<EditPrint>,
    }
}

type Said<T> = Result<T, XmlError>;

/// Sets and takes away attributes of an element right under the outermost
/// one, which is made if it is not there.
fn attributes(xml: &str, name: &str, set: &[(&str, String)], drop: &[&str]) -> Said<String> {
    let t = tops(xml)?;
    let Some(top) = t.find(name) else {
        if set.is_empty() {
            return Ok(xml.to_owned());
        }
        let at = t.place(name);
        let empty = format!("<{name} xmlns=\"{MAIN}\"/>");
        let xml = replace(xml, 0..xml.len(), &[(at..at, empty)]);
        return attributes(&xml, name, set, drop);
    };
    let all = top.all.clone();
    let piece = with_attributes(&xml[all.clone()], set, drop)?;
    Ok(replace(xml, 0..xml.len(), &[(all, piece)]))
}

/// An element with attributes of its start tag set and taken away.
fn with_attributes(piece: &str, set: &[(&str, String)], drop: &[&str]) -> Said<String> {
    let start = piece.find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/');
    let t = tops(piece)?;
    let mut attrs = String::new();
    for a in crate::xml::Attrs::new(t.attrs).flatten() {
        if !drop.contains(&a.name) && !set.iter().any(|s| s.0 == a.name) {
            let v = escape_attr(&crate::xml::unescape(a.raw)).into_owned();
            attrs.push_str(&format!(" {}=\"{v}\"", a.name));
        }
    }
    for (k, v) in set {
        attrs.push_str(&format!(" {k}=\"{}\"", escape_attr(v)));
    }
    // After the start tag: quotes may hold a ">".
    let mut quote = None;
    let mut end = piece.len();
    for (i, c) in piece.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (None, '"' | '\'') => quote = Some(c),
            (None, '>') => {
                end = i;
                break;
            }
            _ => {}
        }
    }
    let close = if piece[..end].ends_with('/') { "/" } else { "" };
    let name = &piece[..start.unwrap_or(end)];
    Ok(format!("{name}{attrs}{close}{}", &piece[end..]))
}

/// Puts an element under one right below the outermost one, in place of those
/// of the same name; `front` says whether it goes first or last.
fn child(xml: &str, parent: &str, name: &str, new: Option<&str>, front: bool) -> Said<String> {
    let t = tops(xml)?;
    let (at, old) = match (t.find(parent), new) {
        (Some(p), _) => (p.all.clone(), xml[p.all.clone()].to_owned()),
        (None, None) => return Ok(xml.to_owned()),
        (None, Some(_)) => {
            let at = t.place(parent);
            (at..at, format!("<{parent} xmlns=\"{MAIN}\"/>"))
        }
    };
    let old = opened(old)?;
    let p = tops(&old)?;
    let mut swaps: Vec<_> = (p.all.iter())
        .filter(|c| c.name == name)
        .map(|c| (c.all.clone(), String::new()))
        .collect();
    if let Some(new) = new {
        let first = p.all.first().map_or(p.end, |c| c.all.start);
        let to = if front { first } else { p.end };
        let new = with(new, &format!(" xmlns=\"{MAIN}\""));
        // In front of what goes away at the same place.
        swaps.insert(if front { 0 } else { swaps.len() }, (to..to, new));
    }
    let new = replace(&old, 0..old.len(), &swaps);
    Ok(replace(xml, 0..xml.len(), &[(at, new)]))
}

/// Puts an element right under the outermost one in place of the old one.
pub(super) fn whole(xml: &str, name: &str, new: Option<&str>) -> Said<String> {
    let t = tops(xml)?;
    let mut swaps: Vec<_> = (t.all.iter())
        .filter(|c| c.name == name)
        .map(|c| (c.all.clone(), String::new()))
        .collect();
    if let Some(new) = new {
        let at = swaps.first().map_or_else(|| t.place(name), |s| s.0.start);
        let new = with(new, &format!(" xmlns=\"{MAIN}\""));
        swaps.insert(0, (at..at, new));
    }
    Ok(replace(xml, 0..xml.len(), &swaps))
}

/// A range with its signs that keep it in place.
fn fixed(r: Range) -> String {
    let at = |c: u32, r: u32| format!("${}${}", crate::addr::col_name(c), r + 1);
    format!("{}:{}", at(r.c1, r.r1), at(r.c2, r.r2))
}

/// Splits a list of areas at its commas, not at those in names of sheets.
fn areas(list: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut from, mut quoted) = (0, false);
    for (i, c) in list.char_indices() {
        match c {
            '\'' => quoted = !quoted,
            ',' if !quoted => {
                out.push(&list[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push(&list[from..]);
    out
}

/// Whether an area is made of whole columns, such as `$A:$B`.
fn of_columns(area: &str) -> bool {
    let cells = area.rsplit('!').next().unwrap_or(area);
    !cells.contains(|c: char| c.is_ascii_digit())
}

/// What a new workbook says of a sheet.
struct New {
    text: String,
    /// The names that belong to the sheet.
    names: HashMap<String, String>,
}

impl New {
    /// An element right under the outermost one.
    fn piece(&self, name: &str) -> Said<Option<&str>> {
        let t = tops(&self.text)?;
        Ok(t.find(name).map(|p| &self.text[p.all.clone()]))
    }

    /// The attributes of one, by name.
    fn attributes(&self, name: &str) -> Said<HashMap<String, String>> {
        let t = tops(&self.text)?;
        let attrs = t.find(name).map_or("", |p| p.attrs);
        Ok(crate::xml::Attrs::new(attrs)
            .flatten()
            .map(|a| (a.name.to_owned(), crate::xml::unescape(a.raw).into_owned()))
            .collect())
    }

    /// An element under such a one.
    fn under(&self, parent: &str, name: &str) -> Said<Option<String>> {
        let Some(p) = self.piece(parent)? else {
            return Ok(None);
        };
        let t = tops(p)?;
        Ok(t.find(name).map(|c| p[c.all.clone()].to_owned()))
    }
}

/// The view of a sheet.
fn view(xml: String, ask: &EditLayout, new: &New) -> Said<String> {
    let scroll = ask.freeze.is_some() || ask.split.is_some();
    let mut set: Vec<(&str, String)> = Vec::new();
    let mut drop: Vec<&str> = Vec::new();
    let flag = |b: bool| if b { "1" } else { "0" }.to_owned();
    for (word, v) in [
        ("showGridLines", ask.gridlines),
        ("showZeros", ask.show_zeros),
        ("rightToLeft", ask.right_to_left),
    ] {
        set.extend(v.map(|v| (word, flag(v))));
    }
    if let Some(z) = ask.zoom {
        set.push(("zoomScale", z.to_string()));
        set.push(("zoomScaleNormal", z.to_string()));
    }
    if scroll {
        // Where somebody had scrolled to would be what stays.
        drop.push("topLeftCell");
    }
    if set.is_empty() && !scroll {
        return Ok(xml);
    }
    let fresh =
        format!("<sheetViews xmlns=\"{MAIN}\"><sheetView workbookViewId=\"0\"/></sheetViews>");
    let (xml, at) = {
        let t = tops(&xml)?;
        let found = t.find("sheetViews").map(|p| p.all.clone());
        match found {
            Some(at) => (xml.clone(), at),
            None => {
                let at = t.place("sheetViews");
                let end = at + fresh.len();
                (replace(&xml, 0..xml.len(), &[(at..at, fresh)]), at..end)
            }
        }
    };
    let views = &xml[at.clone()];
    let t = tops(views)?;
    let Some(one) = t.find("sheetView") else {
        return Ok(xml);
    };
    let old = &views[one.all.clone()];
    if scroll && attr(one.attrs, "view").is_some_and(|v| v == "pageLayout") {
        drop.push("view");
    }
    let mut piece = with_attributes(old, &set, &drop)?;
    if scroll {
        piece = opened(piece)?;
        let p = tops(&piece)?;
        let mut swaps: Vec<_> = (p.all.iter())
            .filter(|c| matches!(c.name, "pane" | "selection" | "pivotSelection"))
            .map(|c| (c.all.clone(), String::new()))
            .collect();
        let first = p.all.first().map_or(p.end, |c| c.all.start);
        let mut body = String::new();
        if let Some(v) = new.under("sheetViews", "sheetView")? {
            let more = format!(" xmlns=\"{MAIN}\"");
            for c in tops(&v)?.all {
                if matches!(c.name, "pane" | "selection") {
                    body.push_str(&with(&v[c.all], &more));
                }
            }
        }
        swaps.insert(0, (first..first, body));
        piece = replace(&piece, 0..piece.len(), &swaps);
    }
    let start = at.start + one.all.start;
    let end = at.start + one.all.end;
    Ok(replace(&xml, 0..xml.len(), &[(start..end, piece)]))
}

/// How a sheet is printed, but for the names that go with it.
fn print(mut xml: String, ask: &EditPrint, new: &New) -> Said<String> {
    let said = |word: &str| ask.said.contains(word);
    let p = &ask.print;
    let flag = |b: bool| if b { "1" } else { "0" }.to_owned();
    let options: Vec<(&str, String)> = [
        (
            "horizontalCentered",
            "center_horizontally",
            p.center_horizontally,
        ),
        ("verticalCentered", "center_vertically", p.center_vertically),
        ("headings", "headings", p.headings),
        ("gridLines", "gridlines", p.gridlines),
    ]
    .into_iter()
    .filter(|o| said(o.1))
    .map(|o| (o.0, flag(o.2)))
    .collect();
    xml = attributes(&xml, "printOptions", &options, &[])?;

    let margins = new.attributes("pageMargins")?;
    let there = tops(&xml)?.find("pageMargins").is_some();
    let sides = ["left", "right", "top", "bottom", "header", "footer"];
    let set: Vec<(&str, String)> = (sides.into_iter())
        .filter(|s| said(&format!("margins/{s}")) || !there && p.margins != Margins::default())
        .filter_map(|s| Some((s, margins.get(s)?.clone())))
        .collect();
    xml = attributes(&xml, "pageMargins", &set, &[])?;

    let page = new.attributes("pageSetup")?;
    let mut set: Vec<(&str, String)> = Vec::new();
    let mut drop: Vec<&str> = Vec::new();
    for (word, names) in [
        ("orientation", &["orientation"][..]),
        ("paper", &["paperSize"]),
        ("first_page", &["firstPageNumber", "useFirstPageNumber"]),
        ("across_first", &["pageOrder"]),
        ("black_and_white", &["blackAndWhite"]),
        ("scale", &["scale"]),
        ("fit", &["fitToWidth", "fitToHeight"]),
    ] {
        if !said(word) {
            continue;
        }
        for n in names {
            match page.get(*n) {
                Some(v) => set.push((n, v.clone())),
                None => drop.push(n),
            }
        }
        if word == "paper" {
            drop.extend(["paperWidth", "paperHeight"]);
        }
    }
    if said("orientation") && !page.contains_key("orientation") {
        drop.retain(|d| *d != "orientation");
        set.push(("orientation", "portrait".into()));
    }
    let fits = said("fit").then_some(p.fit.is_some());
    let fits = fits.or(p.scale.map(|_| false));
    match fits {
        Some(true) => drop.push("scale"),
        Some(false) => drop.extend(["fitToWidth", "fitToHeight"]),
        None => {}
    }
    drop.retain(|d| !set.iter().any(|s| s.0 == *d));
    xml = attributes(&xml, "pageSetup", &set, &drop)?;
    if let Some(fits) = fits {
        let old = {
            let t = tops(&xml)?;
            match t.find("sheetPr") {
                Some(p) => {
                    let pr = &xml[p.all.clone()];
                    tops(pr)?
                        .find("pageSetUpPr")
                        .map(|c| pr[c.all.clone()].to_owned())
                }
                None => None,
            }
        };
        if fits || old.is_some() {
            let one = old.unwrap_or_else(|| "<pageSetUpPr/>".into());
            let one = with_attributes(&one, &[("fitToPage", flag(fits))], &["xmlns"])?;
            xml = child(&xml, "sheetPr", "pageSetUpPr", Some(&one), false)?;
        }
    }

    for (word, end) in [("header", "Header"), ("footer", "Footer")] {
        if !said(word) {
            continue;
        }
        // It is on every page, also where the first or the even ones had one
        // of their own.
        let text = new.under("headerFooter", &format!("odd{end}"))?;
        let own = {
            let t = tops(&xml)?;
            let attrs = t.find("headerFooter").map_or("", |h| h.attrs);
            let on = |k: &str| attr(attrs, k).is_some_and(|v| v == "1" || v == "true");
            [
                ("odd", true),
                ("even", on("differentOddEven")),
                ("first", on("differentFirst")),
            ]
        };
        for (which, on) in own {
            let name = format!("{which}{end}");
            let piece = text.as_ref().filter(|_| on);
            // Only the tags: the text is escaped and holds no "<".
            let piece = piece.map(|t| {
                t.replace(&format!("<odd{end}"), &format!("<{name}"))
                    .replace(&format!("</odd{end}>"), &format!("</{name}>"))
            });
            xml = in_order(&xml, &name, piece.as_deref())?;
        }
    }
    for (word, name) in [
        ("breaks_after_rows", "rowBreaks"),
        ("breaks_after_columns", "colBreaks"),
    ] {
        if said(word) {
            xml = whole(&xml, name, new.piece(name)?)?;
        }
    }
    Ok(xml)
}

/// Puts a text of a header or a footer where it has to stand.
fn in_order(xml: &str, name: &str, new: Option<&str>) -> Said<String> {
    const ORDER: [&str; 6] = [
        "oddHeader",
        "oddFooter",
        "evenHeader",
        "evenFooter",
        "firstHeader",
        "firstFooter",
    ];
    let mut xml = child(xml, "headerFooter", name, new, false)?;
    let t = tops(&xml)?;
    let Some(h) = t.find("headerFooter") else {
        return Ok(xml);
    };
    let at = h.all.clone();
    let piece = opened(xml[at.clone()].to_owned())?;
    let inner = tops(&piece)?;
    let mut all: Vec<_> = inner.all.iter().collect();
    let Some((first, last)) = all.first().zip(all.last()) else {
        if h.attrs.trim().is_empty() {
            xml.replace_range(at, "");
        }
        return Ok(xml);
    };
    let span = first.all.start..last.all.end;
    all.sort_by_key(|c| ORDER.iter().position(|o| *o == c.name));
    let body: String = all.iter().map(|c| &piece[c.all.clone()]).collect();
    let piece = replace(&piece, 0..piece.len(), &[(span, body)]);
    xml.replace_range(at, &piece);
    Ok(xml)
}

impl Work<'_, '_> {
    /// Lays the sheets out as the instructions say. `written` are the sheets
    /// that were written before.
    pub(super) fn lay_out(
        &mut self,
        edit: &Edit,
        written: &HashSet<usize>,
        files: &Files,
    ) -> Result<(), String> {
        let asked: Vec<(usize, &EditLayout, String)> = (edit.layout.iter())
            .filter_map(|(name, l)| {
                let path = format!("/layout/{}", esc(name));
                Some((self.sheet_named(name, &path)?, l, path))
            })
            .collect();
        if asked.iter().all(|a| *a.1 == EditLayout::default()) || !self.problems.is_empty() {
            return Ok(());
        }
        let new = self.laid_out_anew(&asked, edit, written, files)?;
        if !self.problems.is_empty() {
            return Ok(());
        }
        let mut names: BTreeMap<(usize, &str), Option<String>> = BTreeMap::new();
        let mut over: Vec<(usize, &EditLayout, &str)> = Vec::new();
        for ((si, ask, path), new) in asked.iter().zip(&new) {
            let si = *si;
            let part = self.book.sheets[si].part.clone();
            let name = self.book.sheets[si].name.clone();
            let bad = |e: XmlError| format!("the sheet \"{name}\" cannot be changed: {e}");
            let mut xml = opened(self.book.pkg.read_text(&part)?).map_err(bad)?;
            if tops(&xml)
                .map_err(bad)?
                .attrs
                .contains("purl.oclc.org/ooxml")
            {
                return Err(format!(
                    "the sheet \"{name}\" cannot be laid out: the workbook is kept in the strict form of the format; save it as an ordinary XLSX first"
                ));
            }
            xml = view(xml, ask, new).map_err(bad)?;
            if ask.tab_color.is_some() {
                let color = new.under("sheetPr", "tabColor").map_err(bad)?;
                xml = child(&xml, "sheetPr", "tabColor", color.as_deref(), true).map_err(bad)?;
            }
            if ask.protect.is_some() {
                let piece = new.piece("sheetProtection").map_err(bad)?;
                xml = whole(&xml, "sheetProtection", piece).map_err(bad)?;
            }
            if let Some(filter) = &ask.filter {
                let range = filter
                    .0
                    .as_ref()
                    .and_then(|f| Range::parse(f.0.range.trim()));
                if range.is_none()
                    && let Some(f) = &filter.0
                {
                    let message = format!("\"{}\" is not a range", ellipsis(&f.0.range, 60));
                    let hint = "write the range with its header row, such as \"A1:F20\"";
                    self.err(&format!("{path}/filter"), message, Some(hint.into()));
                    continue;
                }
                // A table has filter buttons of its own; Excel lets none of
                // the sheet lie over it.
                if let Some(r) = range {
                    let there = (self.book.tables.iter())
                        .find(|t| t.sheet == si && t.range.overlaps(&r))
                        .map(|t| t.name.clone());
                    let new = (ask.tables.iter())
                        .filter_map(|t| Range::parse(t.range.trim()))
                        .any(|t| t.overlaps(&r));
                    if there.is_some() || new {
                        let message = match there {
                            Some(t) => format!("the range lies over the table \"{t}\""),
                            None => "the range lies over a table laid over the cells here".into(),
                        };
                        let hint =
                            "a table has filter buttons of its own; give it a filter in \"tables\"";
                        self.err(&format!("{path}/filter"), message, Some(hint.into()));
                        continue;
                    }
                }
                // What the old one hid is seen again.
                let old = {
                    let t = tops(&xml).map_err(bad)?;
                    let f = t.find("autoFilter");
                    let f = f.filter(|f| xml[f.all.clone()].contains("filterColumn"));
                    let r = f.and_then(|f| attr(f.attrs, "ref"));
                    r.and_then(|r| Range::parse(r.trim()))
                };
                self.opened.extend(old.map(|r| (si, r)));
                let piece = range.map(|r| format!("<autoFilter ref=\"{}\"/>", plain(r)));
                xml = whole(&xml, "autoFilter", piece.as_deref()).map_err(bad)?;
                // The order the old filter had brought about.
                xml = whole(&xml, "sortState", None).map_err(bad)?;
                let place = range.map(|r| format!("{}!{}", quote_sheet(&name), fixed(r)));
                names.insert((si, "_xlnm._FilterDatabase"), place);
            }
            if let Some(p) = &ask.print {
                xml = print(xml, p, new).map_err(bad)?;
                self.print_names(si, p, new, &mut names);
            }
            self.book.pkg.write(&part, xml.into_bytes());
            if !ask.merge.is_empty()
                || ask.unmerge != Which::None
                || !ask.tables.is_empty()
                || ask.filter.is_some()
            {
                over.push((si, ask, path));
            }
        }
        for (si, ask, path) in over {
            self.lay_over(si, ask, path)?;
        }
        if names.is_empty() || !self.problems.is_empty() {
            return Ok(());
        }
        self.set_names(&names)
    }

    /// A new workbook with only the layout, read again.
    fn laid_out_anew(
        &mut self,
        asked: &[(usize, &EditLayout, String)],
        edit: &Edit,
        written: &HashSet<usize>,
        files: &Files,
    ) -> Result<Vec<New>, String> {
        let mut wb = Workbook {
            heseb: crate::model::FORMAT_VERSION,
            lang: edit.lang.clone(),
            region: edit.region.clone(),
            ..Workbook::default()
        };
        wb.sheets = (self.book.sheets.iter())
            .map(|s| Sheet {
                name: s.name.clone(),
                ..Sheet::default()
            })
            .collect();
        for (si, ask, _) in asked {
            let s = &mut wb.sheets[*si];
            s.merge.clone_from(&ask.merge);
            s.freeze = ask.freeze.as_ref().and_then(|f| f.0);
            s.split = ask.split.as_ref().and_then(|f| f.0);
            s.zoom = ask.zoom;
            s.tab_color = ask.tab_color.as_ref().and_then(|c| c.0);
            s.protect.clone_from(&ask.protect);
            if let Some(p) = &ask.print {
                s.print = p.print.clone();
            }
        }
        // Where a window is split depends on the sizes of rows and columns.
        let near: Vec<_> = (asked.iter())
            .filter(|a| a.1.split.as_ref().is_some_and(|s| s.0.is_some()))
            .map(|a| (a.0, 0, 0))
            .collect();
        let host = self.host(&near, written)?;
        let mut cx = Cx::new(64);
        let plan = crate::build::build_on(&wb, self.limits, files, &mut cx, Some(host));
        let place = |path: &str| -> String {
            let hit = asked.iter().find_map(|(si, _, p)| {
                let rest = path.strip_prefix(&format!("/sheets/{si}"))?;
                (rest.is_empty() || rest.starts_with('/')).then(|| format!("{p}{rest}"))
            });
            hit.unwrap_or_else(|| path.to_owned())
        };
        for p in cx.finish() {
            self.err(&place(&p.path), p.message, p.hint);
        }
        let Some(mut plan) = plan.filter(|_| self.problems.is_empty()) else {
            return Ok(Vec::new());
        };
        for p in std::mem::take(&mut plan.warnings) {
            self.warn(
                &place(&p.path),
                p.message,
                p.hint.as_deref().map(Into::into),
            );
        }
        // The names are written with the sheet they belong to.
        let bytes = crate::write::write(&plan)?;
        let limits = PackageLimits {
            file_bytes: usize::MAX,
            parts: usize::MAX,
            part_bytes: u64::from(u32::MAX),
            total_bytes: u64::MAX,
        };
        let mut pkg = Package::open(&bytes, &limits)?;
        let mut names: HashMap<usize, HashMap<String, String>> = HashMap::new();
        let text = pkg.read_text("xl/workbook.xml")?;
        patch::map_elements(&text, &mut |at| {
            if at.name == "definedName" {
                let get = |k| attr(at.attrs, k);
                let si = get("localSheetId").and_then(|v| v.parse::<usize>().ok());
                if let (Some(si), Some(name), Some(text)) = (si, get("name"), at.text) {
                    let text = crate::xml::unescape(text).into_owned();
                    let of = names.entry(si).or_default();
                    of.insert(name.into_owned(), text);
                }
            }
            Change::default()
        })
        .map_err(|e| e.to_string())?;
        (asked.iter())
            .map(|(si, ..)| {
                Ok(New {
                    text: pkg.read_text(&format!("xl/worksheets/sheet{}.xml", si + 1))?,
                    names: names.remove(si).unwrap_or_default(),
                })
            })
            .collect()
    }

    /// The names that say what is printed, and what is repeated on every page.
    fn print_names(
        &self,
        si: usize,
        ask: &EditPrint,
        new: &New,
        names: &mut BTreeMap<(usize, &str), Option<String>>,
    ) {
        if ask.said.contains("area") {
            let area = new.names.get("_xlnm.Print_Area").cloned();
            names.insert((si, "_xlnm.Print_Area"), area);
        }
        let (rows, cols) = (
            ask.said.contains("repeat_rows"),
            ask.said.contains("repeat_columns"),
        );
        if !rows && !cols {
            return;
        }
        const TITLES: &str = "_xlnm.Print_Titles";
        let old = self.book.names.iter();
        let mut old = old.filter(|n| n.scope == Some(si) && n.name.eq_ignore_ascii_case(TITLES));
        let old = old.next().map_or("", |n| n.refers.trim());
        let new = new.names.get(TITLES).map_or("", String::as_str);
        let pick = |from: &str, columns: bool| -> Option<String> {
            let mut all = areas(from).into_iter().filter(|a| !a.trim().is_empty());
            all.find(|a| of_columns(a) == columns).map(str::to_owned)
        };
        let columns = pick(if cols { new } else { old }, true);
        let rows = pick(if rows { new } else { old }, false);
        let both: Vec<String> = columns.into_iter().chain(rows).collect();
        names.insert((si, TITLES), (!both.is_empty()).then(|| both.join(",")));
    }

    /// Writes names that belong to sheets, in place of those there are.
    fn set_names(&mut self, names: &BTreeMap<(usize, &str), Option<String>>) -> Result<(), String> {
        let part = self.book.workbook_part.clone();
        let bad = |e: XmlError| format!("the part {part} cannot be read: {e}");
        let text = self.book.pkg.read_text(&part)?;
        let cut = patch::map_elements(&text, &mut |at| {
            if at.name != "definedName" {
                return Change::default();
            }
            let si = attr(at.attrs, "localSheetId").and_then(|v| v.trim().parse::<usize>().ok());
            let name = attr(at.attrs, "name").unwrap_or_default();
            let hit = si.is_some_and(|si| {
                names
                    .keys()
                    .any(|k| k.0 == si && crate::formula::value::same_name(k.1, &name))
            });
            if hit {
                Change::gone()
            } else {
                Change::default()
            }
        });
        let mut text = cut.map_err(bad)?.unwrap_or(text);
        let t = tops(&text).map_err(bad)?;
        let p = t.prefix;
        let entries: String = (names.iter())
            .filter_map(|((si, name), refers)| {
                let hidden = if *name == "_xlnm._FilterDatabase" { " hidden=\"1\"" } else { "" };
                Some(format!(
                    "<{p}definedName name=\"{name}\" localSheetId=\"{si}\"{hidden}>{}</{p}definedName>",
                    escape_text(refers.as_ref()?)
                ))
            })
            .collect();
        match t
            .find("definedNames")
            .map(|l| (l.all.clone(), l.inner.clone()))
        {
            Some((all, inner)) => {
                let had = inner.map(|i| text[i].to_owned()).unwrap_or_default();
                let list = format!("{had}{entries}");
                let new = match list.trim().is_empty() {
                    true => String::new(),
                    false => format!("<{p}definedNames>{list}</{p}definedNames>"),
                };
                text.replace_range(all, &new);
            }
            None if entries.is_empty() => {}
            None => {
                let before = ["sheets", "functionGroups", "externalReferences"];
                let last = t.all.iter().rev().find(|x| before.contains(&x.name));
                let at = last.map_or(t.end, |x| x.all.end);
                text.insert_str(at, &format!("<{p}definedNames>{entries}</{p}definedNames>"));
            }
        }
        self.book.pkg.write(&part, text.into_bytes());
        Ok(())
    }

    /// Merges cells, takes them apart, and lays tables over cells.
    fn lay_over(&mut self, si: usize, ask: &EditLayout, path: &str) -> Result<(), String> {
        let part = self.book.sheets[si].part.clone();
        let name = self.book.sheets[si].name.clone();
        let bad = |e: XmlError| format!("the sheet \"{name}\" cannot be changed: {e}");
        let mut xml = self.book.pkg.read_text(&part)?;
        let known = self.sheets[si].as_ref().map_or(0, |s| s.cells.len());
        let sheet = self.book.sheet_again(si, known)?;
        let mut parsed = |list: &[String], word: &str, least: u64| -> Vec<Range> {
            let mut out = Vec::new();
            for (i, r) in list.iter().enumerate() {
                match Range::parse(r.trim()).filter(|r| r.area() >= least) {
                    Some(r) => out.push(r),
                    None => self.err(
                        &format!("{path}/{word}/{i}"),
                        format!("\"{r}\" is not a range"),
                        Some("write cells such as \"A1:D1\"".into()),
                    ),
                }
            }
            out
        };
        let apart = match &ask.unmerge {
            Which::None => Vec::new(),
            Which::All => vec![Range {
                r1: 0,
                c1: 0,
                r2: MAX_ROWS - 1,
                c2: MAX_COLS - 1,
            }],
            Which::These(l) => parsed(l, "unmerge", 1),
        };
        let fresh = parsed(&ask.merge, "merge", 2);
        if !self.problems.is_empty() {
            return Ok(());
        }
        let mut merged: Vec<Range> = Vec::new();
        let mut gone = 0usize;
        let apart = super::graft::Cells::new(&apart);
        let mut trouble = None;
        let cut = patch::map_elements(&xml, &mut |at| {
            if at.name == "sheetData" {
                return Change::skip();
            }
            let r = attr(at.attrs, "ref").filter(|_| at.name == "mergeCell");
            let Some(r) = r.and_then(|r| Range::parse(r.trim())) else {
                return Change::default();
            };
            match apart.holds(&r) {
                Ok(true) => {
                    gone += 1;
                    Change::gone()
                }
                Ok(false) => {
                    merged.push(r);
                    Change::default()
                }
                Err(e) => {
                    trouble.get_or_insert(e);
                    Change::default()
                }
            }
        });
        xml = cut.map_err(bad)?.unwrap_or(xml);
        if let Some(e) = trouble {
            return Err(e);
        }
        if merged.len() + fresh.len() > MAX_MERGED {
            return Err(format!("a sheet has up to {MAX_MERGED} merged ranges"));
        }
        let tables: Vec<(String, Range)> = (self.book.tables.iter())
            .filter(|t| t.sheet == si)
            .map(|t| (t.name.clone(), t.range))
            .collect();
        let old = super::graft::Cells::new(&merged);
        let mut entries = String::new();
        for (i, r) in fresh.iter().enumerate() {
            let at = format!("{path}/merge/{i}");
            if let Some(o) = old.near(r)?.first() {
                let message = format!("the cells {} are merged already", plain(*o));
                let hint = "take them apart with \"unmerge\" in the same change";
                self.err(&at, message, Some(hint.into()));
                continue;
            }
            if let Some(t) = tables.iter().find(|t| t.1.overlaps(r)) {
                let message = format!(
                    "the cells reach into the table \"{}\"; cells of a table cannot be merged",
                    t.0
                );
                self.err(&at, message, None);
                continue;
            }
            let mut inside = (sheet.rows_in(*r).iter())
                .flat_map(|x| sheet.cells_in(x, r.c1, r.c2))
                .filter(|c| (c.row, c.col) != (r.r1, r.c1));
            let full = inside.find(|c| c.formula.is_some() || grow::filled(c));
            if let Some(c) = full {
                let message = format!(
                    "the cell {} lies inside the merged range {} and has content",
                    plain(Range::cell(crate::addr::CellRef::new(c.row, c.col))),
                    plain(*r)
                );
                let hint = "only the first cell of a merged range holds something; empty the others with null under \"cells\"";
                self.err(&at, message, Some(hint.into()));
                continue;
            }
            entries.push_str(&format!(
                "<mergeCell xmlns=\"{MAIN}\" ref=\"{}\"/>",
                plain(*r)
            ));
        }
        if !self.problems.is_empty() {
            return Ok(());
        }
        merged.extend(&fresh);
        if !entries.is_empty() {
            xml = join_list(&xml, "mergeCells", &entries).map_err(bad)?;
        }
        if gone > 0 || !entries.is_empty() {
            xml = match merged.len() {
                0 => whole(&xml, "mergeCells", None),
                n => attributes(&xml, "mergeCells", &[("count", n.to_string())], &[]),
            }
            .map_err(bad)?;
        }
        self.book.pkg.write(&part, xml.into_bytes());
        self.tables_over(si, ask, path, &sheet, &merged)
    }

    /// Lays tables over cells.
    fn tables_over(
        &mut self,
        si: usize,
        ask: &EditLayout,
        path: &str,
        sheet: &crate::book::SheetIndex,
        merged: &[Range],
    ) -> Result<(), String> {
        if ask.tables.is_empty() {
            return Ok(());
        }
        if ask.tables.len() > MAX_TABLES {
            self.err(
                &format!("{path}/tables"),
                format!("up to {MAX_TABLES} tables are laid over cells at a time"),
                None,
            );
            return Ok(());
        }
        let part = self.book.sheets[si].part.clone();
        let sheet_name = self.book.sheets[si].name.clone();
        let bad = |e: XmlError| format!("the sheet \"{sheet_name}\" cannot be changed: {e}");
        let mut xml = self.book.pkg.read_text(&part)?;
        let filter = {
            let t = tops(&xml).map_err(bad)?;
            let f = t.find("autoFilter").and_then(|f| attr(f.attrs, "ref"));
            f.and_then(|r| Range::parse(r.trim()))
        };
        let pivots = self.book.pivots()?;
        let merged = super::graft::Cells::new(merged);
        let arrays: Vec<Range> = (sheet.cells.iter())
            .filter_map(|c| match c.formula.as_ref()?.kind {
                FormulaKind::Array { range } | FormulaKind::DataTable { range } => range,
                _ => None,
            })
            .filter(|r| r.area() > 1)
            .collect();
        let arrays = super::graft::Cells::new(&arrays);
        let mut taken: HashSet<String> = (self.book.tables.iter())
            .map(|t| t.name.to_lowercase())
            .chain(self.book.names.iter().map(|n| n.name.to_lowercase()))
            .collect();
        let mut ids = patch::Ids::default();
        for t in self.book.tables.clone() {
            let text = self.book.pkg.read_text(&t.part)?;
            let root =
                tops(&text).map_err(|e| format!("the part {} cannot be read: {e}", t.part))?;
            let own = attr(root.attrs, "id").and_then(|v| v.trim().parse::<u32>().ok());
            own.into_iter().for_each(|id| ids.keep(id));
        }
        let mut links = Vec::new();
        for (i, t) in ask.tables.iter().enumerate() {
            let at = format!("{path}/tables/{i}");
            let r = Range::parse(t.range.trim());
            let extra = u32::from(t.header) + u32::from(t.totals);
            let Some(r) =
                r.filter(|r| r.rows() > extra && r.rows() < MAX_ROWS && r.cols() < MAX_COLS)
            else {
                self.err(
                    &format!("{at}/range"),
                    format!(
                        "\"{}\" is not a range with {}a row of data{}",
                        t.range,
                        if t.header { "a header row and " } else { "" },
                        if t.totals { " above the totals" } else { "" }
                    ),
                    Some("write all cells of the table, such as \"A1:D20\"".into()),
                );
                continue;
            };
            let name = match &t.name {
                Some(n) => {
                    if let Err(why) = check_name(n) {
                        let message = format!("\"{n}\" cannot be the name of a table: {why}");
                        self.err(&format!("{at}/name"), message, None);
                        continue;
                    }
                    if !taken.insert(n.to_lowercase()) {
                        let message = format!("the workbook has the name \"{n}\" already");
                        self.err(&format!("{at}/name"), message, None);
                        continue;
                    }
                    n.clone()
                }
                None => {
                    let mut n = self.book.tables.len() + 1;
                    while !taken.insert(format!("table{n}")) {
                        n += 1;
                    }
                    format!("Table{n}")
                }
            };
            let style = match t.style.as_deref() {
                None => Some("TableStyleMedium2".to_owned()),
                Some(s) => match table_style(s) {
                    Some(s) => s,
                    None => {
                        self.err(&format!("{at}/style"), format!("\"{s}\" is not a look of a table"), Some("the looks are \"light1\" to \"light21\", \"medium1\" to \"medium28\", \"dark1\" to \"dark11\" and \"none\"".into()));
                        continue;
                    }
                },
            };
            let other = self
                .book
                .tables
                .iter()
                .find(|o| o.sheet == si && o.range.overlaps(&r));
            let clash = if let Some(o) = other {
                Some(format!(
                    "the cells belong to the table \"{}\" already",
                    o.name
                ))
            } else if !merged.near(&r)?.is_empty() {
                Some("the range holds merged cells, which a table cannot have".to_owned())
            } else if pivots.iter().any(|p| p.sheet == si && p.place.overlaps(&r)) {
                Some("a pivot table stands there".to_owned())
            } else if filter.is_some_and(|f| f.overlaps(&r)) {
                Some("the sheet has filter buttons there; take them away with \"filter\": false, the table brings its own".to_owned())
            } else if !arrays.near(&r)?.is_empty() {
                Some("an array formula stands there, which a table cannot hold".to_owned())
            } else {
                None
            };
            if let Some(message) = clash {
                self.err(&format!("{at}/range"), message, None);
                continue;
            }
            // Its columns are called what the header says.
            let mut columns: Vec<String> = Vec::new();
            let mut seen: HashSet<String> = HashSet::new();
            let header = sheet.rows_in(Range { r2: r.r1, ..r }).first();
            let cells = header.map_or(&[][..], |x| sheet.cells_in(x, r.c1, r.c2));
            if !t.header {
                if matches!(t.filter, TableFilter::Columns(_)) {
                    let message = "a table without a header has no buttons to filter with";
                    self.err(&format!("{at}/filter"), message, None);
                    continue;
                }
                columns.extend((1..=r.cols()).map(|n| format!("Column{n}")));
            }
            for col in (r.c1..=r.c2).filter(|_| t.header) {
                let cell = cells.iter().find(|c| c.col == col);
                let place = plain(Range::cell(crate::addr::CellRef::new(r.r1, col)));
                let text = match cell {
                    Some(c) if c.formula.is_some() => {
                        Err(format!("the header {place} is a formula"))
                    }
                    Some(c) => match self.cached(sheet, c) {
                        Value::Text(t) if !t.trim().is_empty() => Ok(t.to_string()),
                        Value::Empty | Value::Text(_) => {
                            Err(format!("the header {place} is empty"))
                        }
                        _ => Err(format!("the header {place} is not a text")),
                    },
                    None => Err(format!("the header {place} is empty")),
                };
                let text = text.and_then(|t| match t.encode_utf16().count() {
                    0..=255 if seen.insert(t.to_lowercase()) => Ok(t),
                    0..=255 => Err(format!("two headers say \"{}\"", ellipsis(&t, 60))),
                    _ => Err(format!("the header {place} has more than 255 characters")),
                });
                match text {
                    Ok(t) => columns.push(t),
                    Err(message) => {
                        let hint = "every column of a table has a text of its own in the header; set it under \"cells\" in the same change";
                        self.err(&format!("{at}/range"), message, Some(hint.into()));
                        break;
                    }
                }
            }
            if !self.problems.is_empty() {
                continue;
            }
            // What the totals row says has to stand in the table as well.
            let mut totals: Vec<String> = vec![String::new(); columns.len()];
            let last = sheet.rows_in(Range { r1: r.r2, ..r }).first();
            let last = last.filter(|_| t.totals);
            for c in last.map_or(&[][..], |x| sheet.cells_in(x, r.c1, r.c2)) {
                let place = plain(Range::cell(crate::addr::CellRef::new(c.row, c.col)));
                let said = match &c.formula {
                    Some(f) => match &f.kind {
                        FormulaKind::Normal => Some(format!(
                            " totalsRowFunction=\"custom\"><totalsRowFormula>{}</totalsRowFormula></tableColumn>",
                            escape_text(&f.text)
                        )),
                        _ => None,
                    },
                    None => match self.cached(sheet, c) {
                        Value::Empty => Some(String::new()),
                        Value::Text(s) if s.encode_utf16().count() <= 255 => {
                            let s = coded(&s).replace('\n', "_x000a_");
                            Some(format!(" totalsRowLabel=\"{}\"/>", escape_attr(&s)))
                        }
                        _ => None,
                    },
                };
                match said {
                    Some(s) => totals[(c.col - r.c1) as usize] = s,
                    None => {
                        let message = format!(
                            "{place} in the totals row holds neither a text nor a formula of its own"
                        );
                        let hint = "write a formula such as \"=SUBTOTAL(109,B2:B19)\" there, or leave \"totals\" out";
                        self.err(&format!("{at}/totals"), message, Some(hint.into()));
                        break;
                    }
                }
            }
            if !self.problems.is_empty() {
                continue;
            }
            let id = ids.next(i32::MAX as u32);
            let part = self.table_part(&name, id, r, t, style.as_deref(), &columns, &totals)?;
            links.push((format!("{RELATION}/table"), part.clone(), false));
            self.book.tables.push(crate::book::BookTable {
                name,
                sheet: si,
                range: r,
                header: t.header,
                totals: t.totals,
                columns,
                calculated: Vec::new(),
                filter: None,
                part,
            });
        }
        if links.is_empty() || !self.problems.is_empty() {
            return Ok(());
        }
        let ids = relate(&mut self.book.pkg, &part, &links)?;
        let entries: String = (ids.iter())
            .map(|id| format!("<tablePart xmlns=\"{MAIN}\" xmlns:r=\"{RELATION}\" r:id=\"{id}\"/>"))
            .collect();
        xml = join_list(&xml, "tableParts", &entries).map_err(bad)?;
        let count = {
            let t = tops(&xml).map_err(bad)?;
            let list = t.find("tableParts").map(|l| xml[l.all.clone()].to_owned());
            tops(&list.unwrap_or_default()).map_err(bad)?.all.len()
        };
        let count = [("count", count.to_string())];
        xml = attributes(&xml, "tableParts", &count, &[]).map_err(bad)?;
        self.book.pkg.write(&part, xml.into_bytes());
        // What kind the new parts are.
        let text = opened(self.book.pkg.read_text(TYPES)?).map_err(bad)?;
        let t = tops(&text).map_err(bad)?;
        let p = t.prefix;
        let more: String = (links.iter())
            .map(|l| format!("<{p}Override PartName=\"/{}\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.table+xml\"/>", escape_attr(&l.1)))
            .collect();
        let out = replace(&text, 0..text.len(), &[(t.end..t.end, more)]);
        self.book.pkg.write(TYPES, out.into_bytes());
        Ok(())
    }

    /// Writes the part of a new table and gives its name.
    fn table_part(
        &mut self,
        name: &str,
        id: u32,
        r: Range,
        t: &EditTableOver,
        style: Option<&str>,
        columns: &[String],
        totals: &[String],
    ) -> Result<String, String> {
        let mut n = id;
        let part = loop {
            let part = format!("xl/tables/table{n}.xml");
            let mut all = self.book.pkg.names();
            if !all.any(|p| p.eq_ignore_ascii_case(&part)) {
                break part;
            }
            n += 1;
        };
        let at = plain(r);
        let filter = match t.filter {
            _ if !t.header => String::new(),
            TableFilter::Off => String::new(),
            _ => {
                let data = Range {
                    r2: r.r2 - u32::from(t.totals),
                    ..r
                };
                format!("<autoFilter ref=\"{}\"/>", plain(data))
            }
        };
        let all: String = (columns.iter().zip(totals).enumerate())
            .map(|(i, (c, total))| {
                let c = coded(c).replace('\n', "_x000a_");
                format!(
                    "<tableColumn id=\"{}\" name=\"{}\"{}",
                    i + 1,
                    escape_attr(&c),
                    if total.is_empty() { "/>" } else { total }
                )
            })
            .collect();
        let look = style.map_or(String::new(), |s| format!(" name=\"{}\"", escape_attr(s)));
        let flag = |b: bool| u8::from(b);
        let head = if t.header {
            ""
        } else {
            " headerRowCount=\"0\""
        };
        let foot = if t.totals {
            "totalsRowCount=\"1\""
        } else {
            "totalsRowShown=\"0\""
        };
        let name = escape_attr(name);
        let xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<table xmlns=\"{MAIN}\" id=\"{id}\" name=\"{name}\" displayName=\"{name}\" ref=\"{at}\"{head} {foot}>{filter}<tableColumns count=\"{}\">{all}</tableColumns><tableStyleInfo{look} showFirstColumn=\"{}\" showLastColumn=\"{}\" showRowStripes=\"{}\" showColumnStripes=\"{}\"/></table>",
            columns.len(),
            flag(t.first_column),
            flag(t.last_column),
            flag(t.banded_rows),
            flag(t.banded_columns),
        );
        self.book.pkg.write(&part, xml.into_bytes());
        Ok(part)
    }
}
