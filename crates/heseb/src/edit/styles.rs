//! The looks of an existing workbook.
//!
//! A cell names its look by an index into a list of the workbook, and looks
//! name their fonts, fills and borders by indexes into others. New entries
//! are added at the ends of these lists, so every index that is already in
//! use keeps its meaning.

use std::collections::HashMap;

use super::DateKind;
use super::patch::set_attributes;
use crate::book::Book;
use crate::color::Color;
use crate::numfmt::{as_stored, is_date_format, is_time_format};
use crate::style::{
    Border, BorderStyle, Borders, Fill, HAlign, Pattern, Rotation, Script, StyleProps, Underline,
    VAlign, is_percent, percent_code,
};
use crate::xml::{Attrs, Reader, Token, attr, escape_attr, local};

/// The most looks a workbook holds, as Excel counts.
const MAX_XFS: usize = 65_430;
/// The most bytes all new entries may have.
const MAX_ADDED: usize = 64 << 20;
/// The most bytes that are read to make new looks of others.
const MAX_WORK: usize = 1 << 30;

/// The lists, in the order the file has them.
const LISTS: [&str; 5] = ["numFmts", "fonts", "fills", "borders", "cellXfs"];
const FORMATS: usize = 0;
const FONTS: usize = 1;
const FILLS: usize = 2;
const BORDERS: usize = 3;
const LOOKS: usize = 4;

/// One of the lists of a workbook.
#[derive(Default)]
struct List {
    /// The bytes of its start tag, and where new entries go.
    place: Option<((usize, usize), usize)>,
    /// The bytes of its entries.
    entries: Vec<(usize, usize)>,
    added: Vec<String>,
    /// Where an entry that was added stands.
    known: HashMap<String, u32>,
}

impl List {
    const fn len(&self) -> usize {
        self.entries.len() + self.added.len()
    }
}

/// The lists of a workbook, read once.
struct Read {
    text: String,
    lists: [List; 5],
    /// The format codes the workbook defines itself.
    codes: HashMap<u32, String>,
    /// The prefix of the elements, usually none.
    prefix: String,
    /// Where the first element stands: a list of formats goes there.
    inside: usize,
    bytes: usize,
    /// The bytes read to make looks of others.
    work: usize,
    /// The number of the format `percent`, if a change asked for it.
    percent: Option<u32>,
}

/// The looks of a workbook with those added.
pub(crate) struct StyleBook {
    read: Option<Option<Read>>,
    dates: HashMap<(Option<u32>, DateKind), u32>,
    /// The fonts of the theme: that of titles and that of the rest.
    fonts: Option<[String; 2]>,
    shown: HashMap<u32, Shown>,
    /// Whether a date found no list of looks to join.
    pub(crate) plain: bool,
}

/// The format Excel has built in for a kind of date. These follow the
/// language of the reader's Excel.
const fn built_in(kind: DateKind) -> u32 {
    match kind {
        DateKind::Date => 14,
        DateKind::Time => 20,
        DateKind::TimeSeconds => 21,
        DateKind::DateTime => 22,
        DateKind::Duration => 46,
    }
}

/// Whether a built-in format shows dates or times.
const fn built_in_is_date(id: u32) -> bool {
    matches!(id, 14..=22 | 27..=36 | 45..=47 | 50..=58)
}

/// Whether a built-in format shows times without a date.
const fn built_in_is_time(id: u32) -> bool {
    matches!(id, 18..=21 | 32..=35 | 45..=47)
}

/// The built-in formats that are the same in every language.
const fn built_in_code(id: u32) -> Option<&'static str> {
    Some(match id {
        0 => "General",
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        4 => "#,##0.00",
        9 => "0%",
        10 => "0.00%",
        11 => "0.00E+00",
        12 => "# ?/?",
        13 => "# ??/??",
        14 => "m/d/yyyy",
        15 => "d-mmm-yy",
        16 => "d-mmm",
        17 => "mmm-yy",
        18 => "h:mm AM/PM",
        19 => "h:mm:ss AM/PM",
        20 => "h:mm",
        21 => "h:mm:ss",
        22 => "m/d/yyyy h:mm",
        45 => "mm:ss",
        46 => "[h]:mm:ss",
        49 => "@",
        _ => return None,
    })
}

/// What decides how wide the content of a cell is.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Shown {
    /// The code of the format.
    pub(crate) code: String,
    /// Whether it is the same in every language.
    pub(crate) sure: bool,
    /// How much larger than the usual text it is.
    pub(crate) scale: f64,
    pub(crate) wrap: bool,
    pub(crate) turned: bool,
    pub(crate) indent: f64,
}

impl Default for Shown {
    fn default() -> Self {
        Self {
            code: "General".into(),
            sure: true,
            scale: 1.0,
            wrap: false,
            turned: false,
            indent: 0.0,
        }
    }
}

/// What a look shows numbers as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shows {
    /// Numbers, or whatever else.
    Numbers,
    /// Dates, with or without a time.
    Dates,
    /// Times without a date.
    Times,
}

/// The part with its empty lists, such as `<numFmts count="0"/>`, written
/// open, so that what is added goes into them and not into a second one.
fn with_open_lists(text: String) -> Result<String, crate::xml::XmlError> {
    let mut cut: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    {
        let mut r = Reader::new(&text);
        while let Some((t, span)) = r.next_token()? {
            if let Token::Start {
                name, empty: true, ..
            } = t
                && r.depth() == 1
                && LISTS.contains(&local(name))
            {
                let head = text[span.start..span.end].trim_end_matches('>');
                let head = head.trim_end_matches('/').trim_end();
                cut.push((span, format!("{head}></{name}>")));
            }
        }
    }
    let mut out = text;
    for (span, new) in cut.into_iter().rev() {
        out.replace_range(span, &new);
    }
    Ok(out)
}

fn read(book: &mut Book<'_>) -> Result<Option<Read>, String> {
    let Some(part) = book.styles_part.clone() else {
        return Ok(None);
    };
    let bad = |e: crate::xml::XmlError| format!("the part {part} cannot be read: {e}");
    let text = with_open_lists(book.pkg.read_text(&part)?).map_err(bad)?;
    let mut lists: [List; 5] = Default::default();
    let mut codes = HashMap::new();
    let mut prefix = String::new();
    let mut inside = None;
    let mut open: Option<(usize, (usize, usize))> = None;
    {
        let mut r = Reader::new(&text);
        while let Some((t, span)) = r.next_token().map_err(bad)? {
            match t {
                Token::Start { name, attrs, empty } => {
                    let depth = r.depth() - usize::from(!empty);
                    if depth == 0 {
                        inside = (!empty).then_some(span.end);
                        prefix = name
                            .rsplit_once(':')
                            .map_or_else(String::new, |(p, _)| format!("{p}:"));
                        continue;
                    }
                    if depth == 1 {
                        let list = LISTS.iter().position(|l| *l == local(name));
                        match list.filter(|l| !empty && lists[*l].place.is_none()) {
                            Some(l) => open = Some((l, (span.start, span.end))),
                            None if !empty => {
                                r.skip_element().map_err(bad)?;
                            }
                            None => {}
                        }
                        continue;
                    }
                    let end = if empty {
                        span.end
                    } else {
                        r.skip_element().map_err(bad)?.1
                    };
                    let Some((l, _)) = open else { continue };
                    if l == FORMATS {
                        let id = attr(attrs, "numFmtId").and_then(|v| v.trim().parse().ok());
                        if let (Some(id), Some(code)) = (id, attr(attrs, "formatCode")) {
                            if codes.len() < 100_000 {
                                codes.insert(id, code.into_owned());
                            }
                        }
                    }
                    if lists[l].entries.len() >= MAX_XFS {
                        return Err(format!("the part {part} lists too many looks"));
                    }
                    lists[l].entries.push((span.start, end));
                }
                Token::End { .. } => {
                    if r.depth() == 1 {
                        if let Some((l, tag)) = open.take() {
                            lists[l].place = Some((tag, span.start));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let Some(inside) = inside.filter(|_| lists[LOOKS].place.is_some()) else {
        return Ok(None);
    };
    Ok(Some(Read {
        text,
        lists,
        codes,
        prefix,
        inside,
        bytes: 0,
        work: 0,
        percent: None,
    }))
}

/// The attributes of the start tag of a piece of XML, as written.
fn attributes(xml: &str) -> Vec<(String, String)> {
    let mut r = Reader::new(xml);
    let Ok(Some((Token::Start { attrs, .. }, _))) = r.next_token() else {
        return Vec::new();
    };
    Attrs::new(attrs)
        .flatten()
        .map(|a| (a.name.to_owned(), a.raw.replace('"', "&quot;")))
        .collect()
}

/// What stands right inside a piece of XML: the names and the whole
/// elements.
fn children(xml: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut r = Reader::new(xml);
    while let Ok(Some((t, span))) = r.next_token() {
        if let Token::Start { name, empty, .. } = t {
            if r.depth() - usize::from(!empty) != 1 {
                continue;
            }
            let end = if empty {
                span.end
            } else {
                match r.skip_element() {
                    Ok(e) => e.1,
                    Err(_) => break,
                }
            };
            out.push((local(name).to_owned(), xml[span.start..end].to_owned()));
        }
    }
    out
}

fn put(list: &mut Vec<(String, String)>, name: &str, value: Option<String>) {
    list.retain(|(n, _)| n != name);
    if let Some(v) = value {
        list.push((name.to_owned(), v));
    }
}

fn written(p: &str, name: &str, attrs: &[(String, String)], inside: &str) -> String {
    let mut out = format!("<{p}{name}");
    for (k, v) in attrs {
        out.push_str(&format!(" {k}=\"{v}\""));
    }
    if inside.is_empty() {
        out.push_str("/>");
    } else {
        out.push_str(&format!(">{inside}</{p}{name}>"));
    }
    out
}

/// A colour as an element with a name.
fn coloured(p: &str, name: &str, c: Color) -> String {
    match c {
        Color::Rgb(r, g, b) => format!("<{p}{name} rgb=\"FF{r:02X}{g:02X}{b:02X}\"/>"),
        Color::Tint(t, share) => {
            let (of, tint) = (t.column(), f64::from(share) / 100_000.0);
            format!("<{p}{name} theme=\"{of}\" tint=\"{tint}\"/>")
        }
        Color::Theme(t, shade) => {
            let of = t.column();
            match shade {
                0 => format!("<{p}{name} theme=\"{of}\"/>"),
                s => {
                    let tint = f64::from(t.steps()[usize::from(s) - 1]) / 100.0;
                    format!("<{p}{name} theme=\"{of}\" tint=\"{tint}\"/>")
                }
            }
        }
    }
}

/// A font with changes, in the order Excel writes what is in one.
fn font(p: &str, old: &str, s: &StyleProps, theme: &[String; 2]) -> String {
    const ORDER: [&str; 15] = [
        "b",
        "i",
        "strike",
        "condense",
        "extend",
        "outline",
        "shadow",
        "u",
        "vertAlign",
        "sz",
        "color",
        "name",
        "family",
        "charset",
        "scheme",
    ];
    let mut all = children(old);
    let flag = |on: bool, name: &str| on.then(|| format!("<{p}{name}/>"));
    let value = |name: &str, v: &str| Some(format!("<{p}{name} val=\"{}\"/>", escape_attr(v)));
    if s.bold.is_some() || s.weight.is_some() {
        put(&mut all, "b", flag(s.is_bold(), "b"));
    }
    if let Some(on) = s.italic {
        put(&mut all, "i", flag(on, "i"));
    }
    if let Some(on) = s.strike {
        put(&mut all, "strike", flag(on, "strike"));
    }
    if let Some(u) = s.underline {
        let u = match u.0 {
            Underline::None => None,
            Underline::Single => flag(true, "u"),
            Underline::Double => value("u", "double"),
            Underline::Accounting => value("u", "singleAccounting"),
            Underline::DoubleAccounting => value("u", "doubleAccounting"),
        };
        put(&mut all, "u", u);
    }
    if let Some(x) = s.script {
        let x = match x {
            Script::None => None,
            Script::Sub => value("vertAlign", "subscript"),
            Script::Super => value("vertAlign", "superscript"),
        };
        put(&mut all, "vertAlign", x);
    }
    if let Some(n) = s.size {
        put(&mut all, "sz", value("sz", &n.0.to_string()));
    }
    if let Some(c) = s.color {
        put(&mut all, "color", Some(coloured(p, "color", c)));
    }
    if let Some(n) = &s.font {
        let (name, scheme) = match n.as_str() {
            "heading" => (theme[0].as_str(), Some("major")),
            "body" => (theme[1].as_str(), Some("minor")),
            n => (n, None),
        };
        // What was said of the other font does not hold for this one.
        for gone in ["family", "charset"] {
            put(&mut all, gone, None);
        }
        put(&mut all, "name", value("name", name));
        put(&mut all, "scheme", scheme.and_then(|s| value("scheme", s)));
    }
    let rank = |n: &str| ORDER.iter().position(|o| *o == n).unwrap_or(ORDER.len());
    all.sort_by_key(|(n, _)| rank(n));
    let inside: String = all.into_iter().map(|c| c.1).collect();
    written(p, "font", &[], &inside)
}

const fn pattern(p: Pattern) -> &'static str {
    match p {
        Pattern::Solid => "solid",
        Pattern::Gray50 => "mediumGray",
        Pattern::Gray75 => "darkGray",
        Pattern::Gray25 => "lightGray",
        Pattern::Gray125 => "gray125",
        Pattern::Gray0625 => "gray0625",
        Pattern::HorizontalStripe => "darkHorizontal",
        Pattern::VerticalStripe => "darkVertical",
        Pattern::DiagonalStripe => "darkUp",
        Pattern::ReverseDiagonalStripe => "darkDown",
        Pattern::Crosshatch => "darkGrid",
        Pattern::DiagonalCrosshatch => "darkTrellis",
        Pattern::ThinHorizontal => "lightHorizontal",
        Pattern::ThinVertical => "lightVertical",
        Pattern::ThinDiagonal => "lightUp",
        Pattern::ThinReverseDiagonal => "lightDown",
        Pattern::ThinCrosshatch => "lightGrid",
        Pattern::ThinDiagonalCrosshatch => "lightTrellis",
    }
}

fn fill(p: &str, f: Fill) -> String {
    let (kind, inside) = match f {
        Fill::None => ("none", String::new()),
        Fill::Pattern {
            pattern: kind,
            color,
            background,
        } => {
            let back = match background {
                Some(b) if kind != Pattern::Solid => coloured(p, "bgColor", b),
                _ => format!("<{p}bgColor indexed=\"64\"/>"),
            };
            (pattern(kind), coloured(p, "fgColor", color) + &back)
        }
    };
    let kind = [("patternType".to_owned(), kind.to_owned())];
    let inside = written(p, "patternFill", &kind, &inside);
    written(p, "fill", &[], &inside)
}

const fn line(s: BorderStyle) -> &'static str {
    match s {
        BorderStyle::None => "none",
        BorderStyle::Thin => "thin",
        BorderStyle::Hair => "hair",
        BorderStyle::Medium => "medium",
        BorderStyle::Thick => "thick",
        BorderStyle::Dashed => "dashed",
        BorderStyle::Dotted => "dotted",
        BorderStyle::Double => "double",
        BorderStyle::MediumDashed => "mediumDashed",
        BorderStyle::DashDot => "dashDot",
        BorderStyle::MediumDashDot => "mediumDashDot",
        BorderStyle::DashDotDot => "dashDotDot",
        BorderStyle::MediumDashDotDot => "mediumDashDotDot",
        BorderStyle::SlantDashDot => "slantDashDot",
    }
}

/// Borders with the sides changed that are named.
fn borders(p: &str, old: &str, b: &Borders) -> String {
    const SIDES: [(&str, &str); 5] = [
        ("left", "start"),
        ("right", "end"),
        ("top", "top"),
        ("bottom", "bottom"),
        ("diagonal", "diagonal"),
    ];
    let mut attrs = attributes(old);
    let old = children(old);
    let side = |name: &str, b: Border| {
        if b.style == BorderStyle::None {
            return format!("<{p}{name}/>");
        }
        let color = b.color.map_or_else(
            || format!("<{p}color auto=\"1\"/>"),
            |c| coloured(p, "color", c),
        );
        let style = [("style".to_owned(), line(b.style).to_owned())];
        written(p, name, &style, &color)
    };
    for (name, b) in [
        ("diagonalUp", b.diagonal_up),
        ("diagonalDown", b.diagonal_down),
    ] {
        if let Some(b) = b {
            let on = (b.style != BorderStyle::None).then(|| "1".to_owned());
            put(&mut attrs, name, on);
        }
    }
    // Both diagonals are the same line.
    let some = |b: Option<Border>| b.filter(|b| b.style != BorderStyle::None);
    let crossed = some(b.diagonal_up).or(some(b.diagonal_down)).or_else(|| {
        let left = attrs.iter().any(|a| a.0.starts_with("diagonal"));
        (b.diagonal_up.or(b.diagonal_down)).filter(|_| !left)
    });
    let new = [b.left, b.right, b.top, b.bottom, crossed];
    let mut inside = String::new();
    for ((name, other), new) in SIDES.into_iter().zip(new) {
        let there = old.iter().find(|c| c.0 == name || c.0 == other);
        match (new, there) {
            (Some(b), there) => inside.push_str(&side(there.map_or(name, |t| &t.0), b)),
            (None, Some(t)) => inside.push_str(&t.1),
            (None, None) => {}
        }
    }
    for (_, xml) in old
        .iter()
        .filter(|c| matches!(&*c.0, "vertical" | "horizontal"))
    {
        inside.push_str(xml);
    }
    written(p, "border", &attrs, &inside)
}

/// How a text sits in its cell, with changes. `None` if nothing is said.
fn alignment(p: &str, old: Option<&str>, s: &StyleProps) -> Option<String> {
    let mut all = old.map(attributes).unwrap_or_default();
    if let Some(h) = s.halign() {
        let h = match h {
            HAlign::General => None,
            HAlign::Left => Some("left"),
            HAlign::Center => Some("center"),
            HAlign::Right => Some("right"),
            HAlign::Justify => Some("justify"),
            HAlign::Fill => Some("fill"),
            HAlign::Distributed => Some("distributed"),
            HAlign::CenterAcross => Some("centerContinuous"),
        };
        put(&mut all, "horizontal", h.map(str::to_owned));
    }
    if let Some(v) = s.v_align() {
        let v = match v {
            VAlign::Bottom => None,
            VAlign::Middle => Some("center"),
            VAlign::Top => Some("top"),
            VAlign::Justify => Some("justify"),
            VAlign::Distributed => Some("distributed"),
        };
        put(&mut all, "vertical", v.map(str::to_owned));
    }
    if let Some(r) = s.rotate {
        let r = match r {
            Rotation::Degrees(0) => None,
            Rotation::Degrees(d @ 1..) => Some(d),
            Rotation::Degrees(d) => Some(90 - d),
            Rotation::Stacked => Some(255),
        };
        put(&mut all, "textRotation", r.map(|r| r.to_string()));
    }
    for (name, on) in [("wrapText", s.wrap), ("shrinkToFit", s.shrink)] {
        if let Some(on) = on {
            put(&mut all, name, on.then(|| "1".to_owned()));
        }
    }
    if let Some(i) = s.indent {
        put(&mut all, "indent", (i > 0).then(|| i.to_string()));
        // It counts from an edge.
        if i > 0 && !all.iter().any(|a| a.0 == "horizontal") {
            put(&mut all, "horizontal", Some("left".into()));
        }
    }
    (!all.is_empty()).then(|| written(p, "alignment", &all, ""))
}

impl Read {
    /// An entry of a list, if it has one there.
    fn entry(&self, list: usize, index: u32) -> Option<&str> {
        let l = &self.lists[list];
        let i = index as usize;
        match l.entries.get(i) {
            Some((a, b)) => Some(&self.text[*a..*b]),
            None => l.added.get(i - l.entries.len()).map(String::as_str),
        }
    }

    fn add(&mut self, list: usize, xml: String) -> Result<u32, String> {
        // What the workbook has already is not added again.
        if self.lists[list].known.is_empty() && list != FORMATS {
            let l = &mut self.lists[list];
            for (i, (a, b)) in l.entries.iter().enumerate() {
                let own = self.text[*a..*b].to_owned();
                l.known.entry(own).or_insert(i as u32);
            }
        }
        if let Some(i) = self.lists[list].known.get(&xml) {
            return Ok(*i);
        }
        let index = self.lists[list].len();
        self.bytes += xml.len();
        if index >= MAX_XFS || self.bytes > MAX_ADDED {
            return Err("the workbook has no room for another look".into());
        }
        self.lists[list].known.insert(xml.clone(), index as u32);
        self.lists[list].added.push(xml);
        Ok(index as u32)
    }

    fn code(&self, id: u32) -> Option<&str> {
        let own = self.codes.get(&id).map(String::as_str);
        own.or_else(|| built_in_code(id))
    }

    /// The number of a format, which is added if need be.
    fn format(&mut self, code: &str) -> Result<u32, String> {
        let code = as_stored(code);
        if code.eq_ignore_ascii_case("General") {
            return Ok(0);
        }
        // Those for dates follow the language of the reader.
        let found = (0..50).filter(|i| !built_in_is_date(*i));
        if let Some(i) = found.into_iter().find(|i| built_in_code(*i) == Some(&code)) {
            if !self.codes.contains_key(&i) {
                return Ok(i);
            }
        }
        if let Some((i, _)) = self
            .codes
            .iter()
            .find(|c| *c.1 == code && Some(*c.0) != self.percent)
        {
            return Ok(*i);
        }
        self.add_format(code)
    }

    /// The format of looks that show `percent` until it is settled how many
    /// decimals their values need. It has a number of its own, by which they
    /// are known.
    fn percent(&mut self) -> Result<u32, String> {
        if let Some(id) = self.percent {
            return Ok(id);
        }
        let id = self.add_format(percent_code(0).into())?;
        self.percent = Some(id);
        Ok(id)
    }

    fn add_format(&mut self, code: String) -> Result<u32, String> {
        let id = self.codes.keys().copied().max().unwrap_or(0).max(163);
        let id = id
            .checked_add(1)
            .ok_or("the workbook has no room for another format")?;
        let xml = format!(
            "<{}numFmt numFmtId=\"{id}\" formatCode=\"{}\"/>",
            self.prefix,
            escape_attr(&code)
        );
        self.add(FORMATS, xml)?;
        self.codes.insert(id, code);
        Ok(id)
    }

    /// What the look with an index shows numbers as.
    fn shows(&self, look: u32) -> Shows {
        let Some(id) = self.number(look, "numFmtId") else {
            return Shows::Numbers;
        };
        let (time, date) = match self.codes.get(&id) {
            Some(code) => (is_time_format(code), is_date_format(code)),
            None => (built_in_is_time(id), built_in_is_date(id)),
        };
        match (time, date) {
            (true, _) => Shows::Times,
            (_, true) => Shows::Dates,
            _ => Shows::Numbers,
        }
    }

    /// The size of a font, and whether it is bold.
    fn font(&self, index: u32) -> (f64, bool) {
        let all = self.entry(FONTS, index).map(children).unwrap_or_default();
        let val = |name: &str| {
            let of = all.iter().find(|c| c.0 == name)?;
            let val = attributes(&of.1).into_iter().find(|a| a.0 == "val");
            Some(val.map_or_else(String::new, |a| a.1))
        };
        let size = val("sz").and_then(|v| v.trim().parse().ok());
        let size = size.filter(|s| (1.0..=409.0).contains(s)).unwrap_or(11.0);
        let bold = val("b").is_some_and(|v| !matches!(v.trim(), "0" | "false"));
        (size, bold)
    }

    fn shown(&self, look: u32) -> Shown {
        let id = self.number(look, "numFmtId").unwrap_or(0);
        let code = self.code(id);
        let own = self.codes.contains_key(&id);
        let (size, bold) = self.font(self.number(look, "fontId").unwrap_or(0));
        let inside = self.entry(LOOKS, look).map(children).unwrap_or_default();
        let sits = inside.iter().find(|c| c.0 == "alignment");
        let sits = sits.map(|c| attributes(&c.1)).unwrap_or_default();
        let says = |name: &str| {
            let a = sits.iter().find(|a| a.0 == name);
            a.map(|a| a.1.trim().to_owned()).unwrap_or_default()
        };
        Shown {
            code: code.unwrap_or("General").to_owned(),
            sure: own || matches!(id, 0..=4 | 9..=13 | 45..=46 | 49),
            scale: size / self.font(0).0 * if bold { 1.07 } else { 1.0 },
            wrap: matches!(&*says("wrapText"), "1" | "true"),
            turned: !matches!(&*says("textRotation"), "" | "0"),
            indent: says("indent").parse::<u8>().map_or(0.0, f64::from),
        }
    }

    /// A number a look has as an attribute.
    fn number(&self, look: u32, name: &str) -> Option<u32> {
        let xf = self.entry(LOOKS, look)?;
        let mut r = Reader::new(xf);
        let Ok(Some((Token::Start { attrs, .. }, _))) = r.next_token() else {
            return None;
        };
        attr(attrs, name).map_or(Some(0), |v| v.trim().parse().ok())
    }

    /// A look with changes.
    fn changed(
        &mut self,
        old: Option<u32>,
        s: &StyleProps,
        theme: &[String; 2],
    ) -> Result<u32, String> {
        let p = self.prefix.clone();
        let base = match self.entry(LOOKS, old.unwrap_or(0)) {
            Some(b) => b.to_owned(),
            None => format!(
                "<{p}xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/>"
            ),
        };
        let mut attrs = attributes(&base);
        let font_size = self.number(old.unwrap_or(0), "fontId");
        let border_size = self.number(old.unwrap_or(0), "borderId");
        let size =
            |list: usize, i: Option<u32>| i.and_then(|i| self.entry(list, i)).map_or(0, str::len);
        let read = base.len() + size(FONTS, font_size) + size(BORDERS, border_size) + 1000;
        self.work = self.work.saturating_add(read);
        if self.work > MAX_WORK {
            return Err("the changes ask for too many different looks".into());
        }
        let of = |attrs: &[(String, String)], name: &str| {
            let v = attrs.iter().find(|a| a.0 == name);
            v.and_then(|a| a.1.trim().parse::<u32>().ok()).unwrap_or(0)
        };
        let set = |attrs: &mut Vec<(String, String)>, name: &str, says: &str, v: u32| {
            let v = v.to_string();
            match attrs.iter_mut().find(|a| a.0 == name) {
                Some(a) => a.1 = v,
                None => attrs.push((name.to_owned(), v)),
            }
            put(attrs, says, Some("1".into()));
        };
        let of_font = StyleProps {
            font: s.font.clone(),
            size: s.size,
            weight: s.weight,
            bold: s.bold,
            italic: s.italic,
            underline: s.underline,
            strike: s.strike,
            script: s.script,
            color: s.color,
            ..StyleProps::default()
        };
        if !of_font.is_empty() {
            let old = self.entry(FONTS, of(&attrs, "fontId"));
            let xml = font(&p, old.unwrap_or("<font/>"), &of_font, theme);
            let id = self.add(FONTS, xml)?;
            set(&mut attrs, "fontId", "applyFont", id);
        }
        if let Some(f) = s.fill {
            let id = match f {
                Fill::None => 0,
                f => self.add(FILLS, fill(&p, f))?,
            };
            set(&mut attrs, "fillId", "applyFill", id);
        }
        if let Some(b) = &s.border {
            let old = self.entry(BORDERS, of(&attrs, "borderId"));
            let xml = borders(&p, old.unwrap_or("<border/>"), b);
            let id = self.add(BORDERS, xml)?;
            set(&mut attrs, "borderId", "applyBorder", id);
        }
        if let Some(code) = &s.format {
            let id = match is_percent(code) {
                true => self.percent()?,
                false => self.format(code)?,
            };
            set(&mut attrs, "numFmtId", "applyNumberFormat", id);
        }
        let inside = children(&base);
        let there = |name: &str| inside.iter().find(|c| c.0 == name).map(|c| c.1.as_str());
        let sits = StyleProps {
            align: s.align,
            valign: s.valign,
            wrap: s.wrap,
            shrink: s.shrink,
            rotate: s.rotate,
            indent: s.indent,
            ..StyleProps::default()
        };
        let mut body = String::new();
        if sits.is_empty() {
            body.push_str(there("alignment").unwrap_or_default());
        } else {
            body.push_str(&alignment(&p, there("alignment"), &sits).unwrap_or_default());
            put(&mut attrs, "applyAlignment", Some("1".into()));
        }
        if s.locked.is_none() && s.hide_formula.is_none() {
            body.push_str(there("protection").unwrap_or_default());
        } else {
            let mut all = there("protection").map(attributes).unwrap_or_default();
            for (name, v) in [("locked", s.locked), ("hidden", s.hide_formula)] {
                if let Some(v) = v {
                    put(&mut all, name, Some(u8::from(v).to_string()));
                }
            }
            body.push_str(&written(&p, "protection", &all, ""));
            put(&mut attrs, "applyProtection", Some("1".into()));
        }
        for (_, xml) in inside
            .iter()
            .filter(|c| !matches!(&*c.0, "alignment" | "protection"))
        {
            body.push_str(xml);
        }
        self.add(LOOKS, written(&p, "xf", &attrs, &body))
    }
}

impl StyleBook {
    pub(crate) fn new() -> Self {
        Self {
            read: None,
            dates: HashMap::new(),
            fonts: None,
            shown: HashMap::new(),
            plain: false,
        }
    }

    fn open(&mut self, book: &mut Book<'_>) -> Result<Option<&mut Read>, String> {
        if self.read.is_none() {
            self.read = Some(read(book)?);
        }
        Ok(self.read.as_mut().and_then(Option::as_mut))
    }

    fn there(&self) -> Option<&Read> {
        self.read.as_ref().and_then(Option::as_ref)
    }

    /// Whether a change asked for the format `percent`.
    pub(crate) fn has_percent(&self) -> bool {
        self.there().is_some_and(|s| s.percent.is_some())
    }

    /// Whether a look has it.
    pub(crate) fn is_percent(&self, look: u32) -> bool {
        self.there()
            .is_some_and(|s| s.percent.is_some() && s.number(look, "numFmtId") == s.percent)
    }

    /// Whether a look leaves a cell open where the sheet is protected.
    pub(crate) fn is_unlocked(&mut self, book: &mut Book<'_>, look: Option<u32>) -> bool {
        let Ok(Some(s)) = self.open(book) else {
            return false;
        };
        let parts = s.entry(LOOKS, look.unwrap_or(0)).map(children);
        parts.is_some_and(|parts| {
            let of = parts.iter().find(|c| c.0 == "protection");
            let said = of.map(|c| attributes(&c.1)).unwrap_or_default();
            (said.iter()).any(|a| a.0 == "locked" && matches!(a.1.trim(), "0" | "false"))
        })
    }

    /// The number of the format a look has.
    pub(super) fn format_of(
        &mut self,
        book: &mut Book<'_>,
        look: u32,
    ) -> Result<Option<u32>, String> {
        let styles = self.open(book)?;
        Ok(styles.and_then(|s| s.number(look, "numFmtId")))
    }

    /// The code of a format, if the file has it or it is the same for all.
    pub(super) fn code_of(
        &mut self,
        book: &mut Book<'_>,
        id: u32,
    ) -> Result<Option<String>, String> {
        let styles = self.open(book)?;
        Ok(styles.and_then(|s| s.code(id).map(str::to_owned)))
    }

    /// What a look shows numbers as.
    pub(crate) fn shows(
        &mut self,
        book: &mut Book<'_>,
        look: Option<u32>,
    ) -> Result<Shows, String> {
        let styles = self.open(book)?;
        Ok(styles.map_or(Shows::Numbers, |s| s.shows(look.unwrap_or(0))))
    }

    /// What decides how wide the content of a cell is.
    pub(crate) fn shown(
        &mut self,
        book: &mut Book<'_>,
        look: Option<u32>,
    ) -> Result<Shown, String> {
        let look = look.unwrap_or(0);
        if let Some(s) = self.shown.get(&look) {
            return Ok(s.clone());
        }
        let out = match self.open(book)? {
            Some(s) => s.shown(look),
            None => Shown::default(),
        };
        self.shown.insert(look, out.clone());
        Ok(out)
    }

    /// The number of a format; `None` if the workbook has no list of looks.
    pub(crate) fn format_id(
        &mut self,
        book: &mut Book<'_>,
        code: &str,
    ) -> Result<Option<u32>, String> {
        self.open(book)?.map(|s| s.format(code)).transpose()
    }

    /// The index of a look with changes.
    pub(crate) fn changed(
        &mut self,
        book: &mut Book<'_>,
        old: Option<u32>,
        props: &StyleProps,
    ) -> Result<u32, String> {
        if self.fonts.is_none() {
            self.fonts = Some(theme_fonts(book)?);
        }
        let fonts = self.fonts.clone().unwrap_or_default();
        match self.open(book)? {
            Some(s) => s.changed(old, props, &fonts),
            None => Err("the workbook has no list of looks to add to".into()),
        }
    }

    /// The look for a cell that gets a date: `None` if the look it has
    /// already shows dates, else the index of a look that does.
    pub(crate) fn date_style(
        &mut self,
        book: &mut Book<'_>,
        old: Option<u32>,
        kind: DateKind,
    ) -> Result<Option<u32>, String> {
        if let Some(i) = self.dates.get(&(old, kind)) {
            return Ok(Some(*i));
        }
        let Some(styles) = self.open(book)? else {
            self.plain = true;
            return Ok(None);
        };
        if styles.shows(old.unwrap_or(0)) != Shows::Numbers {
            return Ok(None);
        }
        let id = built_in(kind).to_string();
        let set = [("numFmtId", id.as_str()), ("applyNumberFormat", "1")];
        let made = styles
            .entry(LOOKS, old.unwrap_or(0))
            .and_then(|base| set_attributes(base, 0, "xf", &set).ok().flatten());
        let xml = made.unwrap_or_else(|| {
            format!(
                "<{p}xf numFmtId=\"{id}\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\"/>",
                p = styles.prefix
            )
        });
        let index = styles.add(LOOKS, xml)?;
        self.dates.insert((old, kind), index);
        Ok(Some(index))
    }

    /// Writes the added looks into the workbook.
    pub(crate) fn finish(self, book: &mut Book<'_>) -> Result<(), String> {
        let (Some(Some(styles)), Some(part)) = (self.read, book.styles_part.clone()) else {
            return Ok(());
        };
        if styles.lists.iter().all(|l| l.added.is_empty()) {
            return Ok(());
        }
        let text = styles.text.as_str();
        let mut out = String::with_capacity(text.len() + styles.bytes + 256);
        let mut pos = 0;
        let mut order: Vec<usize> = (0..LISTS.len()).collect();
        let places = |l: usize| styles.lists[l].place.map_or(styles.inside, |p| p.0.0);
        order.sort_by_key(|l| places(*l));
        for l in order {
            let list = &styles.lists[l];
            if list.added.is_empty() {
                continue;
            }
            let count = list.len().to_string();
            let Some((tag, insert)) = list.place else {
                // Only formats may be missing: every workbook has a font, a
                // fill and a border.
                if l != FORMATS {
                    return Err(format!("the part {part} has no list of {}", LISTS[l]));
                }
                out.push_str(&text[pos..styles.inside]);
                pos = styles.inside;
                let count = [("count".to_owned(), count)];
                out.push_str(&written(
                    &styles.prefix,
                    LISTS[l],
                    &count,
                    &list.added.concat(),
                ));
                continue;
            };
            out.push_str(&text[pos..tag.0]);
            let old = &text[tag.0..tag.1];
            let new = set_attributes(old, 0, LISTS[l], &[("count", count.as_str())]);
            out.push_str(new.ok().flatten().as_deref().unwrap_or(old));
            out.push_str(&text[tag.1..insert]);
            for xml in &list.added {
                out.push_str(xml);
            }
            pos = insert;
        }
        out.push_str(&text[pos..]);
        book.pkg.write(&part, out.into_bytes());
        Ok(())
    }
}

/// The fonts of the theme of a workbook: that of titles and that of the
/// rest.
fn theme_fonts(book: &mut Book<'_>) -> Result<[String; 2], String> {
    let mut out = ["Cambria".to_owned(), "Calibri".to_owned()];
    let home = book.workbook_part.clone();
    let links = crate::book::relationships(&mut book.pkg, &home)?;
    let Some((_, _, part)) = links.into_iter().find(|l| l.1.ends_with("/theme")) else {
        return Ok(out);
    };
    if !book.pkg.has(&part) {
        return Ok(out);
    }
    let text = book.pkg.read_text(&part)?;
    let mut r = Reader::new(&text);
    let mut of: Option<usize> = None;
    while let Ok(Some((t, _))) = r.next_token() {
        if let Token::Start { name, attrs, .. } = t {
            match local(name) {
                "majorFont" => of = Some(0),
                "minorFont" => of = Some(1),
                "latin" => {
                    let font = attr(attrs, "typeface").filter(|f| !f.trim().is_empty());
                    if let (Some(i), Some(font)) = (of.take(), font) {
                        out[i] = font.into_owned();
                    }
                }
                _ => {}
            }
        }
    }
    Ok(out)
}
