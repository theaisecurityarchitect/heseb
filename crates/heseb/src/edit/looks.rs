//! New looks for cells, columns and rows of an existing workbook.
//!
//! The words are those of new workbooks. What is named is laid over the
//! look a cell has, and the rest of it stays. Looks are changed before
//! tables grow and rows are put in, so that new rows take them over.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use serde_json::{Value as Json, json};

use super::patch::{Write, copy_attrs, rewrite_sheet};
use super::styles::StyleBook;
use super::{
    Earlier, Edit, EditCell, EditCellSpec, Key, MAX_RANGE, MAX_WORK, Work, column_looks,
    default_look,
};
use crate::addr::{CellRef, MAX_COLS, Range, parse_col, parse_row};
use crate::book::{SheetData, SheetIndex};
use crate::build::{MAX_AUTO_WIDTH, text_width, value_text};
use crate::decode::{Cx, Decode, Defs, OneOrMany, segment as esc, suggest};
use crate::formula::Value;
use crate::model::Width;
use crate::numfmt;
use crate::object;
use crate::style::{FORMAT_NAMES, StyleProps, is_percent, percent_code, percent_places};
use crate::xml::{Attrs, Reader, Token, XmlError, attr, local};

object! {
    /// What to change in a column, as an object. Its other properties are the look of its cells.
    pub struct EditColumn {
        /// The width in characters, or "auto" to fit the content.
        pub width: Option<Width>,
        /// Whether the column is hidden.
        pub hidden: Option<bool>,
        /// A named style from "styles", or several.
        pub style: OneOrMany<String>,
    }
    flatten(props: StyleProps)
}

/// What to change in a column: its width, or an object.
#[derive(Debug, Clone, PartialEq)]
pub struct EditColumnSpec(pub EditColumn);

impl Decode for EditColumnSpec {
    fn decode(v: &Json, cx: &mut Cx) -> Option<Self> {
        match v {
            Json::Number(_) | Json::String(_) => Width::decode(v, cx).map(|w| {
                Self(EditColumn {
                    width: Some(w),
                    ..EditColumn::default()
                })
            }),
            _ => EditColumn::decode(v, cx).map(Self),
        }
    }

    fn schema(defs: &mut Defs) -> Json {
        json!({ "anyOf": [Width::schema(defs), EditColumn::schema(defs)] })
    }
}

impl EditCell {
    /// Whether it says nothing of the content, only of the look.
    pub(super) fn only_look(&self) -> bool {
        self.value.is_none()
            && self.formula.is_none()
            && self.date.is_none()
            && self.time.is_none()
            && self.datetime.is_none()
            && self.duration.is_none()
            && self.error.is_none()
            && (!(self.props.is_empty() && self.style.0.is_empty()) || self.marks())
    }
}

impl EditCellSpec {
    /// Whether it says nothing of the content, only of the look.
    pub(super) fn only_look(&self) -> bool {
        matches!(self, Self::Full(c) if c.only_look())
    }
}

/// What is asked of the columns of a sheet.
struct ColumnAsk {
    cols: (u32, u32),
    width: Option<f64>,
    hidden: Option<bool>,
    look: Option<Arc<StyleProps>>,
}

/// What is asked of one sheet.
#[derive(Default)]
struct Asks {
    /// By the number of cells, the most first.
    cells: Vec<(Range, Arc<StyleProps>)>,
    columns: Vec<ColumnAsk>,
    heights: BTreeMap<u32, f64>,
}

/// What was done.
#[derive(Default)]
pub(super) struct Dressed {
    /// The cells with another look.
    pub(super) cells: usize,
    /// Cells whose formulas may say something else now: those in rows that
    /// are hidden or shown, and those with another look if a formula asks
    /// for looks.
    pub(super) stirred: HashSet<Key>,
    /// The sheets with other looks.
    pub(super) sheets: HashSet<usize>,
    /// The columns to fit to their content, by sheet.
    pub(super) auto: BTreeMap<usize, HashSet<u32>>,
}

/// A width in characters as a file stores it, for the usual font.
fn stored_width(w: f64) -> f64 {
    let pixels = if w < 1.0 { w * 12.0 } else { w * 7.0 + 5.0 };
    (pixels.round() / 7.0 * 256.0).trunc() / 256.0
}

/// The list of columns of a sheet, column by column.
struct Cols {
    /// For every column the one of `kinds` it has, from 1; 0 for none.
    of: Vec<u32>,
    /// The attributes, without those that say which columns are meant.
    kinds: Vec<Vec<(String, String)>>,
    /// The bytes of the list in the text, or where it goes.
    place: (usize, usize),
    /// The width of columns that are not listed, as stored.
    usual: f64,
    prefix: String,
}

impl Cols {
    fn read(sheet: &SheetIndex) -> Result<Self, XmlError> {
        let mut out = Self {
            of: vec![0; MAX_COLS as usize],
            kinds: Vec::new(),
            place: (0, 0),
            usual: 9.140_625,
            prefix: sheet.prefix.clone(),
        };
        let mut room = 4 * out.of.len();
        let mut place = None;
        let mut r = Reader::new(&sheet.text);
        while let Some((t, span)) = r.next_token()? {
            match t {
                Token::Start { name, attrs, empty } => match local(name) {
                    "sheetData" => {
                        out.place = place.unwrap_or((span.start, span.start));
                        break;
                    }
                    "sheetFormatPr" => {
                        let usual = attr(attrs, "defaultColWidth");
                        let usual = usual.and_then(|v| v.trim().parse::<f64>().ok());
                        if let Some(w) = usual.filter(|w| (0.0..=255.0).contains(w)) {
                            out.usual = w;
                        }
                    }
                    "cols" if place.is_none() => place = Some((span.start, span.end)),
                    "col" => {
                        let num =
                            |n: &str| attr(attrs, n).and_then(|v| v.trim().parse::<usize>().ok());
                        let (Some(min), Some(max)) = (num("min"), num("max")) else {
                            continue;
                        };
                        let max = max.min(out.of.len());
                        if min < 1 || min > max || max - min >= room {
                            continue;
                        }
                        room -= max - min + 1;
                        let all = Attrs::new(attrs).flatten();
                        let all = all.filter(|a| !matches!(a.name, "min" | "max"));
                        let all = all.map(|a| (a.name.to_owned(), a.raw.replace('"', "&quot;")));
                        out.kinds.push(all.collect());
                        let kind = out.kinds.len() as u32;
                        for c in &mut out.of[min - 1..max] {
                            if *c == 0 {
                                *c = kind;
                            }
                        }
                        debug_assert!(empty || r.depth() > 0);
                    }
                    _ => {}
                },
                Token::End { name } if local(name) == "cols" => {
                    if let Some(p) = &mut place {
                        p.1 = span.end;
                    }
                }
                _ => {}
            }
        }
        Ok(out)
    }

    /// The look of a column.
    fn style(&self, col: u32) -> Option<u32> {
        let kind = self.of.get(col as usize)?.checked_sub(1)?;
        let mut kind = self.kinds[kind as usize].iter();
        kind.find(|a| a.0 == "style")?.1.trim().parse().ok()
    }

    /// Changes the attributes of columns.
    fn change(
        &mut self,
        (a, b): (u32, u32),
        mut how: impl FnMut(&mut Vec<(String, String)>) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut done: HashMap<u32, u32> = HashMap::new();
        for c in a..=b {
            let old = self.of[c as usize];
            let new = match done.get(&old) {
                Some(n) => *n,
                None => {
                    let mut kind = match old {
                        0 => vec![("width".to_owned(), self.usual.to_string())],
                        n => self.kinds[n as usize - 1].clone(),
                    };
                    how(&mut kind)?;
                    self.kinds.push(kind);
                    let new = self.kinds.len() as u32;
                    done.insert(old, new);
                    new
                }
            };
            self.of[c as usize] = new;
        }
        Ok(())
    }

    fn width(&mut self, cols: (u32, u32), w: f64) -> Result<(), String> {
        self.change(cols, |kind| {
            set(kind, "width", Some(stored_width(w).to_string()));
            set(kind, "customWidth", Some("1".into()));
            set(kind, "bestFit", None);
            Ok(())
        })
    }

    fn xml(&self) -> String {
        let p = &self.prefix;
        let mut out = String::new();
        let mut c = 0;
        while c < self.of.len() {
            let kind = self.of[c];
            let start = c;
            while c < self.of.len() && self.of[c] == kind {
                c += 1;
            }
            if kind == 0 {
                continue;
            }
            out.push_str(&format!("<{p}col min=\"{}\" max=\"{c}\"", start + 1));
            for (k, v) in &self.kinds[kind as usize - 1] {
                out.push_str(&format!(" {k}=\"{v}\""));
            }
            out.push_str("/>");
        }
        if out.is_empty() {
            return out;
        }
        format!("<{p}cols>{out}</{p}cols>")
    }
}

fn set(list: &mut Vec<(String, String)>, name: &str, value: Option<String>) {
    list.retain(|a| a.0 != name);
    if let Some(v) = value {
        list.push((name.to_owned(), v));
    }
}

/// How large the columns and rows of a sheet are.
pub(super) struct Sizes {
    cols: Cols,
    /// The height of rows that say none, if it is not the usual one.
    tall: Option<f64>,
}

pub(super) fn sizes(sheet: &SheetIndex) -> Result<Sizes, XmlError> {
    let mut tall = None;
    let mut r = Reader::new(&sheet.text);
    while let Some((t, _)) = r.next_token()? {
        if let Token::Start { name, attrs, .. } = t {
            match local(name) {
                "sheetData" => break,
                "sheetFormatPr" => {
                    let h = attr(attrs, "defaultRowHeight");
                    let h = h.and_then(|v| v.trim().parse::<f64>().ok());
                    tall = h.filter(|h| (1.0..=409.0).contains(h) && *h != 15.0);
                }
                _ => {}
            }
        }
    }
    let cols = Cols::read(sheet)?;
    Ok(Sizes { cols, tall })
}

impl Sizes {
    /// The width of a column as stored and whether it is hidden, if it is not
    /// as wide as usual.
    pub(super) fn column(&self, col: u32) -> Option<(f64, bool)> {
        let kind = *self.cols.of.get(col as usize)?;
        if kind == 0 {
            let usual = (self.cols.usual - 9.140_625).abs() < 0.001;
            return (!usual).then_some((self.cols.usual, false));
        }
        let kind = &self.cols.kinds[kind as usize - 1];
        let says = |name: &str| kind.iter().find(|a| a.0 == name).map(|a| a.1.as_str());
        let width = says("width").and_then(|v| v.trim().parse::<f64>().ok());
        let width = width.filter(|w| (0.0..=256.0).contains(w));
        let hidden = says("hidden").is_some_and(|v| matches!(v.trim(), "1" | "true"));
        Some((width.unwrap_or(self.cols.usual), hidden))
    }

    /// The same for the height of a row.
    pub(super) fn row(&self, sheet: &SheetIndex, row: u32) -> Option<(f64, bool)> {
        let found = sheet.rows.binary_search_by_key(&row, |r| r.row).ok();
        let Some(r) = found.map(|i| &sheet.rows[i]) else {
            return self.tall.map(|h| (h, false));
        };
        let own = attr(sheet.slice(r.attrs), "ht");
        let own = own.and_then(|v| v.trim().parse::<f64>().ok());
        let own = own.filter(|h| (0.0..=409.0).contains(h)).or(self.tall);
        (own.is_some() || r.hidden).then(|| (own.unwrap_or(15.0), r.hidden))
    }
}

/// The rows of a sheet with other heights: what stands in place of which
/// bytes.
fn heights(sheet: &SheetIndex, new: &BTreeMap<u32, f64>) -> Vec<((usize, usize), String)> {
    let p = &sheet.prefix;
    let says = |h: f64| {
        // A row without a height is a hidden one.
        if h == 0.0 {
            " ht=\"0\" customHeight=\"1\" hidden=\"1\"".to_owned()
        } else {
            format!(" ht=\"{h}\" customHeight=\"1\"")
        }
    };
    let row = |r: u32, h: f64| format!("<{p}row r=\"{}\"{}/>", r + 1, says(h));
    let mut out = Vec::new();
    let end = match sheet.data {
        SheetData::Open(_, b) => b as usize,
        SheetData::Empty(a, b) => {
            let rows: String = new.iter().map(|(r, h)| row(*r, *h)).collect();
            let all = format!("<{p}sheetData>{rows}</{p}sheetData>");
            return vec![((a as usize, b as usize), all)];
        }
    };
    let mut i = 0;
    for (&r, &h) in new {
        while sheet.rows.get(i).is_some_and(|x| x.row < r) {
            i += 1;
        }
        match sheet.rows.get(i) {
            Some(x) if x.row == r => {
                let mut tag = String::new();
                let drop = ["ht", "customHeight", "hidden", "r"];
                copy_attrs(&mut tag, sheet.slice(x.attrs), &drop);
                let tag = format!(" r=\"{}\"{tag}{}", r + 1, says(h));
                out.push(((x.attrs.0 as usize, x.attrs.1 as usize), tag));
            }
            next => {
                let at = next.map_or(end, |x| x.span.0 as usize);
                out.push(((at, at), row(r, h)));
            }
        }
    }
    out
}

/// The rows of a sheet that are hidden from now on, or shown, in rising
/// order: what stands in place of which bytes.
pub(super) fn hidden_rows(
    sheet: &SheetIndex,
    new: &[(u32, bool)],
) -> Vec<((usize, usize), String)> {
    let p = &sheet.prefix;
    let row = |r: u32| format!("<{p}row r=\"{}\" hidden=\"1\"/>", r + 1);
    let mut out = Vec::new();
    let end = match sheet.data {
        SheetData::Open(_, b) => b as usize,
        // Without rows there are none to hide.
        SheetData::Empty(..) => return out,
    };
    let mut i = 0;
    for &(r, hide) in new {
        while sheet.rows.get(i).is_some_and(|x| x.row < r) {
            i += 1;
        }
        match sheet.rows.get(i) {
            Some(x) if x.row == r => {
                let mut tag = String::new();
                copy_attrs(&mut tag, sheet.slice(x.attrs), &["hidden", "r"]);
                let says = if hide { " hidden=\"1\"" } else { "" };
                let tag = format!(" r=\"{}\"{tag}{says}", r + 1);
                out.push(((x.attrs.0 as usize, x.attrs.1 as usize), tag));
            }
            next if hide => {
                let at = next.map_or(end, |x| x.span.0 as usize);
                out.push(((at, at), row(r)));
            }
            _ => {}
        }
    }
    out
}

/// A text with pieces of it exchanged. They stand in rising order.
pub(super) fn spliced(text: &str, parts: &[((usize, usize), String)]) -> String {
    let more: usize = parts.iter().map(|p| p.1.len()).sum();
    let mut out = String::with_capacity(text.len() + more);
    let mut pos = 0;
    for ((a, b), new) in parts {
        out.push_str(&text[pos..*a]);
        out.push_str(new);
        pos = *b;
    }
    out.push_str(&text[pos..]);
    out
}

/// The text between two bounds, such as "A" or "C:E".
fn span<T: Copy + PartialOrd>(key: &str, read: fn(&str) -> Option<T>) -> Option<(T, T)> {
    let (a, b) = key.split_once(':').unwrap_or((key, key));
    let (a, b) = (read(a.trim())?, read(b.trim())?);
    (a <= b).then_some((a, b))
}

impl Work<'_, '_> {
    /// The look that names of styles and properties stand for, with its
    /// format as a code. `None` if they say nothing, or nothing right.
    pub(super) fn look_of(
        &mut self,
        names: &[String],
        props: &StyleProps,
        path: &str,
    ) -> Option<Arc<StyleProps>> {
        if names.is_empty() && props.is_empty() {
            return None;
        }
        let mut out = StyleProps::default();
        for (i, name) in names.iter().enumerate() {
            match self.named.get(name) {
                Some(p) => out = out.merged(p),
                None => {
                    let hint = suggest(name, &self.named.names())
                        .or_else(|| Some("describe it under \"styles\"".into()));
                    let at = match names.len() {
                        1 => format!("{path}/style"),
                        _ => format!("{path}/style/{i}"),
                    };
                    self.err(&at, format!("there is no style named \"{name}\""), hint);
                    return None;
                }
            }
        }
        out = out.merged(props);
        if out.format.as_deref().is_some_and(is_percent) {
            // Its decimals follow the values of the cells.
            out.format = Some("percent".into());
        } else if let Some(f) = &out.format {
            let code = self.fmt.resolve(f);
            if let Err(e) = numfmt::validate(&code) {
                let hint = format!(
                    "use a name ({}) or a format code such as \"#,##0.00\" or \"yyyy-mm-dd\"",
                    FORMAT_NAMES.join(", ")
                );
                let message = format!("\"{f}\" is not a number format: {e}");
                self.err(&format!("{path}/format"), message, Some(hint));
                return None;
            }
            out.format = Some(code);
        }
        (!out.is_empty()).then(|| Arc::new(out))
    }

    /// The cells a defined name stands for, if it stands for some.
    fn cells_of_name(&self, name: &str) -> Option<(usize, Range)> {
        let name = name.trim().to_lowercase();
        let all = self.book.names.iter();
        let hits: Vec<_> = all.filter(|n| n.name.to_lowercase() == name).collect();
        let pick = (hits.iter().find(|n| n.scope.is_none()))
            .or_else(|| hits.first().filter(|_| hits.len() == 1))?;
        super::cells_meant(&self.book, pick)
    }

    fn sheet_asked(&mut self, name: &str, path: &str) -> Option<usize> {
        let Some(si) = self.book.sheet_by_name(name) else {
            let names: Vec<&str> = self.book.sheets.iter().map(|s| s.name.as_str()).collect();
            let hint = suggest(name, &names)
                .or_else(|| Some(format!("the workbook has the sheets {}", names.join(", "))));
            self.err(path, format!("the workbook has no sheet \"{name}\""), hint);
            return None;
        };
        if self.sheets[si].is_none() {
            self.err(path, format!("\"{name}\" is not a sheet of cells"), None);
            return None;
        }
        Some(si)
    }

    /// Collects what is asked of the looks of sheets. Cells and names that
    /// are wrong are told of where their content is read.
    fn looks_asked(&mut self, edit: &Edit) -> BTreeMap<usize, Asks> {
        let mut out: BTreeMap<usize, Asks> = BTreeMap::new();
        let mut room = self.limits.cells;
        let mut asked: Vec<(usize, Range, Arc<StyleProps>, String)> = Vec::new();
        for (name, spec) in &edit.names {
            let EditCellSpec::Full(c) = spec else {
                continue;
            };
            let path = format!("/names/{}", esc(name));
            let Some(look) = self.look_of(&c.style.0, &c.props, &path) else {
                continue;
            };
            if let Some((si, r)) = self.cells_of_name(name) {
                asked.push((si, r, look, path));
            }
        }
        for (sheet, cells) in &edit.cells {
            let si = self.book.sheet_by_name(sheet);
            for (place, spec) in cells {
                let EditCellSpec::Full(c) = spec else {
                    continue;
                };
                let path = format!("/cells/{}/{}", esc(sheet), esc(place));
                let Some(look) = self.look_of(&c.style.0, &c.props, &path) else {
                    continue;
                };
                if let (Some(si), Some(r)) = (si, Range::parse(place.trim())) {
                    asked.push((si, r, look, path));
                }
            }
        }
        for (si, mut r, look, path) in asked {
            let Some(sheet) = self.sheets[si].as_ref() else {
                let name = self.book.sheets[si].name.clone();
                self.err(&path, format!("\"{name}\" is not a sheet of cells"), None);
                continue;
            };
            // Merged cells are one to the eye: their borders are those of
            // all of them.
            self.work = self.work.saturating_add(sheet.merges.len() as u64);
            if r.area() == 1 && self.work <= MAX_WORK {
                let merged = sheet.merges.iter().find(|m| m.first() == r.first());
                r = merged.copied().unwrap_or(r);
            }
            if r.area() > MAX_RANGE || r.area() > room {
                let message = match r.area() > MAX_RANGE {
                    true => format!("these are {} cells; up to {MAX_RANGE} at a time", r.area()),
                    false => format!("the changes name more than {} cells", self.limits.cells),
                };
                let hint = "for whole columns give the look under \"columns\"";
                self.err(&path, message, Some(hint.into()));
                continue;
            }
            room -= r.area();
            out.entry(si).or_default().cells.push((r, look));
        }
        for (name, columns) in &edit.columns {
            let path = format!("/columns/{}", esc(name));
            let Some(si) = self.sheet_asked(name, &path) else {
                continue;
            };
            let mut taken: HashSet<u32> = HashSet::new();
            for (key, EditColumnSpec(c)) in columns {
                let path = format!("{path}/{}", esc(key));
                let Some(cols) = span(key, parse_col) else {
                    let hint = "write a column such as \"B\", or several such as \"C:E\"";
                    self.err(
                        &path,
                        format!("\"{key}\" is not a column"),
                        Some(hint.into()),
                    );
                    continue;
                };
                if !(cols.0..=cols.1).all(|c| taken.insert(c)) {
                    let hint = "name every column once";
                    self.err(&path, "a column is named twice", Some(hint.into()));
                    continue;
                }
                let look = self.look_of(&c.style.0, &c.props, &path);
                out.entry(si).or_default().columns.push(ColumnAsk {
                    cols,
                    width: match c.width {
                        Some(Width::Chars(w)) => Some(w),
                        // Their place is kept for the width to come.
                        Some(Width::Auto) => Some(-1.0),
                        None => None,
                    },
                    hidden: c.hidden,
                    look,
                });
            }
        }
        for (name, rows) in &edit.row_heights {
            let path = format!("/row_heights/{}", esc(name));
            let Some(si) = self.sheet_asked(name, &path) else {
                continue;
            };
            for (key, h) in rows {
                let path = format!("{path}/{}", esc(key));
                let Some((a, b)) = span(key, parse_row) else {
                    let hint =
                        "write a row as its number, such as \"1\", or a span such as \"5:9\"";
                    self.err(&path, format!("\"{key}\" is not a row"), Some(hint.into()));
                    continue;
                };
                if !(0.0..=409.0).contains(h) {
                    self.err(&path, "a row is from 0 to 409 points high", None);
                    continue;
                }
                let many = u64::from(b - a) + 1;
                if many > MAX_RANGE || many > room {
                    let message = "heights are given for up to 100000 rows at a time";
                    self.err(&path, message, None);
                    continue;
                }
                room -= many;
                let heights = &mut out.entry(si).or_default().heights;
                if (a..=b).any(|r| heights.insert(r, *h).is_some()) {
                    let hint = "name every row once";
                    self.err(&path, "a row is named twice", Some(hint.into()));
                }
            }
        }
        out
    }

    /// Puts a changed sheet into the workbook and reads it again.
    pub(super) fn again(&mut self, si: usize, text: String) -> Result<(), String> {
        let cells = self.sheets[si].as_ref().map_or(0, |s| s.cells.len());
        let part = self.book.sheets[si].part.clone();
        self.book.pkg.write(&part, text.into_bytes());
        self.sheets[si] = Some(self.book.sheet_again(si, cells)?);
        Ok(())
    }

    /// Gives cells, columns and rows the looks the instructions ask for.
    pub(super) fn dress(
        &mut self,
        edit: &Edit,
        book: &mut StyleBook,
        earlier: &mut Option<Earlier>,
    ) -> Result<Dressed, String> {
        let mut out = Dressed::default();
        let asks = self.looks_asked(edit);
        if !self.problems.is_empty() {
            return Ok(out);
        }
        for (si, ask) in &asks {
            let Some(sheet) = self.sheets[*si].as_ref() else {
                continue;
            };
            let turned = sheet.rows.iter().filter(|r| {
                let new = ask.heights.get(&r.row);
                new.is_some_and(|h| (*h == 0.0) != r.hidden)
            });
            let cells = turned.flat_map(|r| &sheet.cells[r.cells.0 as usize..r.cells.1 as usize]);
            out.stirred.extend(cells.map(|c| (*si, c.row, c.col)));
        }
        // Sums of what is seen are compared with the file as it was.
        if !out.stirred.is_empty() && earlier.is_none() && self.has_formulas() {
            *earlier = Some(self.earlier(&[]));
        }
        let mut all = self.sheets.iter().flatten().flat_map(|s| &s.cells);
        let asks_looks = all.any(|c| {
            let text = c.formula.as_ref().map_or("", |f| f.text.as_str());
            text.to_ascii_uppercase().contains("CELL(")
        });
        let mut room = self.limits.cells;
        out.sheets = asks.keys().copied().collect();
        for (si, mut ask) in asks {
            let bad = |e: XmlError| format!("a sheet cannot be read: {e}");
            // The looks and sizes of columns, and the heights of rows.
            let mut parts: Vec<((usize, usize), String)> = Vec::new();
            if let Some(sheet) = self.sheets[si].as_ref() {
                if !ask.columns.is_empty() {
                    let mut cols = Cols::read(sheet).map_err(bad)?;
                    for c in &ask.columns {
                        match c.width {
                            Some(w) if w >= 0.0 => cols.width(c.cols, w)?,
                            Some(_) => {
                                let auto = out.auto.entry(si).or_default();
                                auto.extend(c.cols.0..=c.cols.1);
                            }
                            None => {}
                        }
                        if c.hidden.is_none() && c.look.is_none() {
                            continue;
                        }
                        let usual = cols.usual;
                        cols.change(c.cols, |kind| {
                            if let Some(h) = c.hidden {
                                set(kind, "hidden", h.then(|| "1".into()));
                                let width = kind.iter().find(|a| a.0 == "width");
                                let none = width.is_some_and(|w| w.1.parse() == Ok(0.0));
                                if !h && none {
                                    set(kind, "width", Some(usual.to_string()));
                                }
                            }
                            if let Some(look) = &c.look {
                                let old = kind.iter().find(|a| a.0 == "style");
                                let old = old.and_then(|a| a.1.trim().parse().ok());
                                let new = book.changed(&mut self.book, old, look)?;
                                set(kind, "style", Some(new.to_string()));
                            }
                            Ok(())
                        })?;
                    }
                    parts.push((cols.place, cols.xml()));
                }
                if !ask.heights.is_empty() {
                    parts.extend(heights(sheet, &ask.heights));
                }
                if !parts.is_empty() {
                    let text = spliced(&sheet.text, &parts);
                    self.again(si, text)?;
                }
            }
            // The cells. Wide ranges first, so that a cell in one of them
            // can be named for itself.
            let Some(sheet) = self.sheets[si].as_ref() else {
                continue;
            };
            let cols = column_looks(sheet);
            let mut looks: BTreeMap<(u32, u32), u32> = BTreeMap::new();
            let mut put = |book: &mut StyleBook,
                           file: &mut crate::book::Book<'_>,
                           done: &mut HashMap<u32, u32>,
                           at: (u32, u32),
                           look: &StyleProps|
             -> Result<(), String> {
                let old = match looks.get(&at) {
                    Some(l) => *l,
                    None => match sheet.cell(at.0, at.1) {
                        Some(c) => c.style.unwrap_or(0),
                        None => default_look(sheet, &cols, at.0, at.1).unwrap_or(0),
                    },
                };
                let new = match done.get(&old) {
                    Some(n) => *n,
                    None => {
                        let new = book.changed(file, Some(old), look)?;
                        done.insert(old, new);
                        new
                    }
                };
                looks.insert(at, new);
                if looks.len() as u64 > room {
                    return Err("the changes give a look to more cells than are allowed".into());
                }
                Ok(())
            };
            for c in &ask.columns {
                let Some(look) = &c.look else { continue };
                let mut done = HashMap::new();
                for row in &sheet.rows {
                    let attrs = sheet.slice(row.attrs);
                    let own = attr(attrs, "customFormat")
                        .is_some_and(|v| matches!(v.trim(), "1" | "true"));
                    if own {
                        // The look of a row covers that of a column.
                        for col in c.cols.0..=c.cols.1 {
                            put(book, &mut self.book, &mut done, (row.row, col), look)?;
                        }
                        continue;
                    }
                    for cell in sheet.cells_in(row, c.cols.0, c.cols.1) {
                        put(book, &mut self.book, &mut done, (row.row, cell.col), look)?;
                    }
                }
            }
            ask.cells.sort_by_key(|(r, _)| std::cmp::Reverse(r.area()));
            for (r, look) in &ask.cells {
                let mut done = HashMap::new();
                for row in r.r1..=r.r2 {
                    for col in r.c1..=r.c2 {
                        put(book, &mut self.book, &mut done, (row, col), look)?;
                    }
                }
            }
            if looks.is_empty() {
                continue;
            }
            room -= looks.len() as u64;
            out.cells += looks.len();
            if asks_looks {
                out.stirred.extend(looks.keys().map(|k| (si, k.0, k.1)));
            }
            let writes = looks.into_iter().map(|(k, l)| (k, Write::Look(l)));
            let text = rewrite_sheet(sheet, &writes.collect())?;
            self.again(si, text)?;
        }
        Ok(out)
    }

    /// Gives the cells of a sheet that were asked to show `percent` the
    /// decimals their values need, those of a column the same.
    pub(super) fn settle_percents(
        &mut self,
        si: usize,
        book: &mut StyleBook,
    ) -> Result<(), String> {
        if !book.has_percent() {
            return Ok(());
        }
        let Some(before) = self.sheets[si].take() else {
            return Ok(());
        };
        let now = self.book.sheet_again(si, before.cells.len());
        self.sheets[si] = Some(before);
        let now = now?;
        let mut places: HashMap<u32, usize> = HashMap::new();
        let mut meant: Vec<(u32, u32, u32)> = Vec::new();
        for c in &now.cells {
            let Some(style) = c.style.filter(|s| book.is_percent(*s)) else {
                continue;
            };
            meant.push((c.row, c.col, style));
            if let Value::Num(n) = self.cached(&now, c) {
                let most = places.entry(c.col).or_default();
                *most = percent_places(n, c.formula.is_some()).max(*most);
            }
        }
        places.retain(|_, n| *n > 0);
        if places.is_empty() {
            return Ok(());
        }
        let mut new: HashMap<(u32, usize), u32> = HashMap::new();
        let mut look =
            |book: &mut StyleBook, file: &mut crate::book::Book<'_>, old: u32, n: usize| {
                if let Some(id) = new.get(&(old, n)) {
                    return Ok::<u32, String>(*id);
                }
                let props = StyleProps {
                    format: Some(percent_code(n).into()),
                    ..StyleProps::default()
                };
                let id = book.changed(file, Some(old), &props)?;
                new.insert((old, n), id);
                Ok(id)
            };
        let mut writes: BTreeMap<(u32, u32), Write> = BTreeMap::new();
        for (row, col, style) in meant {
            if let Some(n) = places.get(&col) {
                writes.insert(
                    (row, col),
                    Write::Look(look(book, &mut self.book, style, *n)?),
                );
            }
        }
        // The columns come before the cells: their place stays as it is.
        let bad = |e: XmlError| format!("a sheet cannot be read: {e}");
        let mut cols = Cols::read(&now).map_err(bad)?;
        let mut columns: Vec<(u32, usize)> = places.into_iter().collect();
        columns.sort_unstable();
        let percents: HashSet<u32> = (columns.iter())
            .filter_map(|c| cols.style(c.0))
            .filter(|s| book.is_percent(*s))
            .collect();
        let mut turned = false;
        for (col, n) in columns {
            let Some(old) = cols.style(col).filter(|s| percents.contains(s)) else {
                continue;
            };
            let id = look(book, &mut self.book, old, n)?;
            cols.change((col, col), |kind| {
                set(kind, "style", Some(id.to_string()));
                Ok(())
            })?;
            turned = true;
        }
        let part = self.book.sheets[si].part.clone();
        let mut text = rewrite_sheet(&now, &writes)?;
        if turned {
            self.book.pkg.write(&part, text.into_bytes());
            let again = self.book.sheet_again(si, now.cells.len())?;
            let place = Cols::read(&again).map_err(bad)?.place;
            text = spliced(&again.text, &[(place, cols.xml())]);
        }
        self.book.pkg.write(&part, text.into_bytes());
        Ok(())
    }

    /// The cells with a rule for what may be typed into them.
    pub(super) fn inputs(&self) -> Vec<(usize, Range)> {
        let mut out = Vec::new();
        for (si, sheet) in self.sheets.iter().enumerate() {
            let Some(sheet) = sheet else { continue };
            // Rules stand behind the cells.
            let from = match sheet.data {
                SheetData::Open(_, b) => b as usize,
                SheetData::Empty(..) => 0,
            };
            let rest = sheet.text.get(from..).unwrap_or_default();
            // From the end tag of the cells on, inside an element of its own.
            let rest = rest.split_once('>').map_or("", |r| r.1);
            let text = format!("<x>{rest}");
            let mut r = Reader::new(&text);
            let (mut inside, mut place) = (false, false);
            // It ends where the sheet does, as that was not opened here.
            while let Ok(Some((t, span))) = r.next_token() {
                let mut add = |list: &str| {
                    let ranges = list.split_ascii_whitespace().filter_map(Range::parse);
                    out.extend(ranges.map(|r| (si, r)));
                };
                match t {
                    Token::Start { name, attrs, empty } => match local(name) {
                        "dataValidation" => {
                            inside = !empty;
                            if let Some(list) = attr(attrs, "sqref") {
                                add(&list);
                            }
                        }
                        "sqref" => place = inside && !empty,
                        _ => {}
                    },
                    Token::End { name } => match local(name) {
                        "dataValidation" => inside = false,
                        "sqref" => place = false,
                        _ => {}
                    },
                    _ if place => add(&text[span]),
                    _ => {}
                }
            }
        }
        out
    }

    /// Fits columns of a sheet to what they show now.
    pub(super) fn fit(
        &mut self,
        si: usize,
        auto: &HashSet<u32>,
        book: &mut StyleBook,
    ) -> Result<(), String> {
        let Some(sheet) = self.sheets[si].take() else {
            return Ok(());
        };
        let now = self.book.sheet_again(si, sheet.cells.len())?;
        self.sheets[si] = Some(sheet);
        let now = &now;
        let merged = |r: u32, c: u32| {
            let at = CellRef::new(r, c);
            now.merges.iter().any(|m| m.cols() > 1 && m.contains(at))
        };
        let filters: HashSet<(u32, u32)> = (self.book.tables.iter())
            .filter(|t| t.sheet == si && t.header)
            .flat_map(|t| (t.range.c1..=t.range.c2).map(move |c| (t.range.r1, c)))
            .collect();
        let many_merges = now.merges.len() > 10_000;
        let mut need: BTreeMap<u32, f64> = BTreeMap::new();
        for row in &now.rows {
            let cells = &now.cells[row.cells.0 as usize..row.cells.1 as usize];
            let alone = cells
                .iter()
                .filter(|c| c.value.is_some() || c.inline.is_some());
            let alone = alone.take(2).count() == 1;
            for c in cells.iter().filter(|c| auto.contains(&c.col)) {
                let value = self.cached(now, c);
                let look = book.shown(&mut self.book, c.style)?;
                let text = matches!(value, Value::Text(_));
                // A title runs over the empty cells beside it.
                if matches!(value, Value::Empty)
                    || (alone && text && !look.wrap)
                    || many_merges
                    || merged(c.row, c.col)
                {
                    continue;
                }
                let shown = value_text(&value, &look.code, &self.fmt.locale, self.book.date1904);
                let wide = shown.lines().map(text_width).fold(0.0, f64::max) * look.scale;
                let mut w = if look.turned { 3.0 } else { wide };
                if look.wrap {
                    w = w.min(40.0);
                }
                w += look.indent * 1.2;
                if filters.contains(&(c.row, c.col)) {
                    w += 2.6;
                }
                let most = need.entry(c.col).or_insert(0.0);
                *most = most.max(w);
            }
        }
        if need.is_empty() {
            return Ok(());
        }
        let mut cols = Cols::read(now).map_err(|e| format!("a sheet cannot be read: {e}"))?;
        for (c, w) in need {
            let w = ((w + 1.8).clamp(4.0, MAX_AUTO_WIDTH) * 100.0).round() / 100.0;
            cols.width((c, c), w)?;
        }
        let text = spliced(&now.text, &[(cols.place, cols.xml())]);
        let part = self.book.sheets[si].part.clone();
        self.book.pkg.write(&part, text.into_bytes());
        Ok(())
    }
}
