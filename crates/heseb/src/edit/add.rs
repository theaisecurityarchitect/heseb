//! Charts, pictures, shapes, rules, notes and links added to the sheets of an
//! existing workbook, and taken out of them.
//!
//! What is added is described as in a new workbook, so a new workbook is made
//! of it: one with the sheets, names and tables of the existing one, but with
//! none of their cells. Its parts are then put into the existing workbook.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use serde_json::{Value as Json, json};

use super::graft::{Cut, Graft};
use super::styles::StyleBook;
use super::{Edit, EditCell, EditCellSpec, Key, Work, cells_meant, esc, fixed};
use crate::addr::{CellRef, MAX_COLS, MAX_ROWS, Range};
use crate::build::{Content, Host, HostSheet, PlanCell, PlanColumn, PlanRow, SeriesName};
use crate::color::Color;
use crate::decode::{Cx, Decode, Defs, suggest};
use crate::files::Files;
use crate::formula::engine::TableInfo;
use crate::formula::parse::parse_stored;
use crate::model::{
    Cell, CellSpec, Chart, Conditional, Image, Pivot, Shape, Sheet, Slicer, Sparkline, TextBox,
    Timeline, Validation, Workbook,
};
use crate::object;
use crate::package::{Package, PackageLimits};
use crate::style::{StyleProps, Underline, UnderlineSpec};

/// The most notes, comments and links that are added at a time.
const MAX_MARKS: usize = 20_000;

object! {
    /// What to add to a sheet, in the words of new workbooks. The places are those of the finished sheet.
    pub struct EditAdd {
        /// Charts.
        pub charts: Vec<Chart>,
        /// Pictures.
        pub images: Vec<Image>,
        /// Boxes with text that float above the cells.
        pub text_boxes: Vec<TextBox>,
        /// Shapes and lines that float above the cells.
        pub shapes: Vec<Shape>,
        /// Rules for what people may type into cells. They take the place of those the cells have.
        pub validations: Vec<Validation>,
        /// Looks that depend on the values of cells. They count before those the sheet has.
        pub conditional: Vec<Conditional>,
        /// Small charts inside cells.
        pub sparklines: Vec<Sparkline>,
        /// Pivot tables over tables and ranges of the workbook. They see the workbook as all other changes leave it.
        pub pivots: Vec<Pivot>,
        /// Buttons that filter a table of the sheet, or pivot tables that are added with them.
        pub slicers: Vec<Slicer>,
        /// Bars of dates that filter pivot tables that are added with them.
        pub timelines: Vec<Timeline>,
    }
}

object! {
    /// What to take out of a sheet: true for all of a kind, or which ones. The places are those of the finished sheet.
    pub struct EditRemove {
        /// Charts, by their title or the name "inspect" gives.
        pub charts: Which,
        /// Pictures, by their description or the name "inspect" gives.
        pub images: Which,
        /// Boxes with text, by the name "inspect" gives.
        pub text_boxes: Which,
        /// Shapes and lines, by the name "inspect" gives.
        pub shapes: Which,
        /// Notes and comments, by their cells, such as "B2:B9".
        pub notes: Which,
        /// Links, by their cells. The texts stay.
        pub links: Which,
        /// Rules for what people may type, by their cells.
        pub validations: Which,
        /// Looks that depend on values, by their cells.
        pub conditional: Which,
        /// Small charts, by their cells.
        pub sparklines: Which,
        /// Pivot tables, by their names, with the cells they fill. Slicers that filter nothing else go with them.
        pub pivots: Which,
        /// Slicers, by the names "inspect" gives. What they let through stays as it is.
        pub slicers: Which,
        /// Timelines, by the names "inspect" gives. What they let through stays as it is.
        pub timelines: Which,
    }
}

/// Which of several things are meant.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Which {
    /// None.
    #[default]
    None,
    /// All of them.
    All,
    /// Those with these names or places.
    These(Vec<String>),
}

impl Decode for Which {
    fn decode(v: &Json, cx: &mut Cx) -> Option<Self> {
        match v {
            Json::Bool(true) => Some(Self::All),
            Json::Bool(false) => Some(Self::None),
            Json::String(s) => Some(Self::These(vec![s.clone()])),
            Json::Array(_) => Vec::<String>::decode(v, cx).map(Self::These),
            _ => {
                cx.expected("true, a text or a list of texts", v);
                None
            }
        }
    }

    fn schema(_: &mut Defs) -> Json {
        json!({
            "description": "true for all of them, or which ones: \"B2:B9\", [\"Sales\", \"Costs\"].",
            "anyOf": [{ "type": "boolean" }, { "type": "string" }, { "type": "array", "items": { "type": "string" } }]
        })
    }
}

impl EditCell {
    /// Whether a note, a comment or a link goes with it.
    pub(super) fn marks(&self) -> bool {
        self.link.is_some() || self.note.is_some() || self.comment.is_some()
    }
}

/// A cell that gets a note, a comment or a link.
pub(super) struct Mark {
    key: Key,
    cell: Cell,
    path: String,
}

/// The look of a link, as Excel gives it.
fn link_look() -> StyleProps {
    StyleProps {
        color: Some(Color::Rgb(0x05, 0x63, 0xC1)),
        underline: Some(UnderlineSpec(Underline::Single)),
        ..StyleProps::default()
    }
}

/// The width of a column in characters, from that stored in a file.
fn characters(stored: f64) -> f64 {
    let pixels = (stored * 7.0).round();
    if pixels >= 12.0 {
        (pixels - 5.0) / 7.0
    } else {
        pixels / 12.0
    }
}

impl Work<'_, '_> {
    /// The sheet an instruction names.
    pub(super) fn sheet_named(&mut self, name: &str, path: &str) -> Option<usize> {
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

    /// Makes the cells look like links that get one, and gives the empty ones
    /// its address as their text.
    pub(super) fn dress_links(&mut self, edit: &mut Edit) {
        let mut todo: Vec<(String, Option<(usize, Range)>, &mut EditCell)> = Vec::new();
        for (name, cells) in &mut edit.cells {
            let si = self.book.sheet_by_name(name);
            for (place, spec) in cells {
                if let EditCellSpec::Full(c) = spec {
                    let path = format!("/cells/{}/{}", esc(name), esc(place));
                    let at = si.zip(Range::parse(place.trim()));
                    todo.push((path, at, c));
                }
            }
        }
        for (name, spec) in &mut edit.names {
            if let EditCellSpec::Full(c) = spec {
                let def = self.book.names.iter();
                let def = def.filter(|n| crate::formula::value::same_name(&n.name, name.trim()));
                let at = def.min_by_key(|n| n.scope.is_some());
                let at = at.and_then(|d| cells_meant(&self.book, d));
                todo.push((format!("/names/{}", esc(name)), at, c));
            }
        }
        for (path, at, c) in todo {
            let Some(link) = &c.link else {
                continue;
            };
            let text = link.to.trim().trim_start_matches('#').to_owned();
            let own = self.look_of(&c.style.0, &c.props, &path);
            c.props = link_look().merged(&own.map(Arc::unwrap_or_clone).unwrap_or_default());
            c.style.0.clear();
            let empty = at.is_some_and(|(si, r)| {
                let sheet = self.sheets.get(si).and_then(Option::as_ref);
                sheet.is_some_and(|s| {
                    let mut cells = (s.rows_in(r).iter()).flat_map(|x| s.cells_in(x, r.c1, r.c2));
                    !cells.any(|c| c.formula.is_some() || super::grow::filled(c))
                })
            });
            if c.only_look() && empty {
                c.value = Some(Json::String(text));
            }
        }
    }

    /// The notes, comments and links the instructions give cells, and whether
    /// the sheets are there that get something or lose it.
    pub(super) fn marks_asked(&mut self, edit: &Edit) -> Vec<Mark> {
        let mut out: Vec<Mark> = Vec::new();
        let mut put = |w: &mut Self, si: usize, range: Range, c: &EditCell, path: &str| {
            if out.len() as u64 + range.area() > MAX_MARKS as u64 {
                let message =
                    format!("up to {MAX_MARKS} cells at a time get notes, comments and links");
                w.err(path, message, None);
                return;
            }
            if c.note.is_some() && c.comment.is_some() {
                w.err(
                    path,
                    "a note and a comment for the same cell; Excel shows one of them",
                    Some("write the note as a comment, or the other way round".into()),
                );
                return;
            }
            for row in range.r1..=range.r2 {
                let now = w.inserted.as_ref().map_or(row, |i| i.row(si, row));
                for col in range.c1..=range.c2 {
                    out.push(Mark {
                        key: (si, now, col),
                        cell: Cell {
                            link: c.link.clone(),
                            note: c.note.clone(),
                            comment: c.comment.clone(),
                            ..Cell::default()
                        },
                        path: path.to_owned(),
                    });
                }
            }
        };
        for (name, cells) in &edit.cells {
            let Some(si) = self.book.sheet_by_name(name) else {
                continue;
            };
            for (place, spec) in cells {
                if let (EditCellSpec::Full(c), Some(r)) = (spec, Range::parse(place.trim())) {
                    if c.marks() && self.sheets[si].is_some() {
                        let path = format!("/cells/{}/{}", esc(name), esc(place));
                        put(self, si, r, c, &path);
                    }
                }
            }
        }
        for (name, spec) in &edit.names {
            let EditCellSpec::Full(c) = spec else {
                continue;
            };
            let def = self.book.names.iter();
            let def = def.filter(|n| crate::formula::value::same_name(&n.name, name.trim()));
            let at = def.min_by_key(|n| n.scope.is_some());
            if let Some((si, r)) = at.and_then(|d| cells_meant(&self.book, d)) {
                // Names have moved with their cells.
                if c.marks() && self.sheets[si].is_some() {
                    let moved = self.inserted.take();
                    put(self, si, r, c, &format!("/names/{}", esc(name)));
                    self.inserted = moved;
                }
            }
        }
        let mut seen: HashMap<Key, usize> = HashMap::new();
        for i in 0..out.len() {
            if let Some(first) = seen.insert(out[i].key, i) {
                let message = format!("{} says more of the same cell", out[first].path);
                let path = out[i].path.clone();
                self.err(&path, message, Some("say it once".into()));
                break;
            }
        }
        for name in edit.add.keys() {
            self.sheet_named(name, &format!("/add/{}", esc(name)));
        }
        for name in edit.remove.keys() {
            self.sheet_named(name, &format!("/remove/{}", esc(name)));
        }
        out
    }

    /// What is to be taken out of each sheet.
    fn cuts(&mut self, edit: &Edit, marks: &[Mark]) -> BTreeMap<usize, Cut> {
        let mut out: BTreeMap<usize, Cut> = BTreeMap::new();
        for (name, ask) in &edit.remove {
            let path = format!("/remove/{}", esc(name));
            let Some(si) = self.sheet_named(name, &path) else {
                continue;
            };
            let mut places = |which: &Which, key: &str| match which {
                Which::None => Vec::new(),
                Which::All => vec![Range {
                    r1: 0,
                    c1: 0,
                    r2: MAX_ROWS - 1,
                    c2: MAX_COLS - 1,
                }],
                Which::These(list) => {
                    let mut all = Vec::new();
                    for (i, p) in list.iter().enumerate() {
                        match Range::parse(p.trim()) {
                            Some(r) => all.push(r),
                            None => self.err(
                                &format!("{path}/{key}/{i}"),
                                format!("\"{p}\" is not a cell or a range"),
                                Some(
                                    "write true for all of them, or cells such as \"B2:B9\"".into(),
                                ),
                            ),
                        }
                    }
                    all
                }
            };
            let cut = out.entry(si).or_default();
            cut.notes = places(&ask.notes, "notes");
            cut.links = places(&ask.links, "links");
            cut.validations = places(&ask.validations, "validations");
            cut.conditional = places(&ask.conditional, "conditional");
            cut.sparklines = places(&ask.sparklines, "sparklines");
            let drawn = [
                ("charts", &ask.charts),
                ("images", &ask.images),
                ("text_boxes", &ask.text_boxes),
                ("shapes", &ask.shapes),
            ];
            cut.drawn = (drawn.into_iter())
                .filter(|(_, w)| **w != Which::None)
                .map(|(k, w)| (k, w.clone()))
                .collect();
            cut.path = path;
        }
        for m in marks {
            let cut = out.entry(m.key.0).or_default();
            let at = Range::cell(CellRef::new(m.key.1, m.key.2));
            if m.cell.link.is_some() {
                cut.links.push(at);
            }
            if m.cell.note.is_some() || m.cell.comment.is_some() {
                cut.notes.push(at);
            }
        }
        out
    }

    /// What the new workbook sees of this one.
    pub(super) fn host(
        &mut self,
        near: &[(usize, u32, u32)],
        written: &HashSet<usize>,
    ) -> Result<Host, String> {
        let mut sheets: Vec<HostSheet> = Vec::new();
        for si in 0..self.sheets.len() {
            let mut out = HostSheet::default();
            let cells = self.sheets[si].as_ref().map(|s| s.cells.len());
            let Some(cells) = cells else {
                sheets.push(out);
                continue;
            };
            let again;
            let sheet = match &self.sheets[si] {
                Some(s) if !written.contains(&si) => s,
                _ => {
                    again = self.book.sheet_again(si, cells)?;
                    &again
                }
            };
            for c in sheet
                .cells
                .iter()
                .filter(|c| c.formula.is_some() || super::grow::filled(c))
            {
                out.used.0 = out.used.0.max(c.row + 1);
                out.used.1 = out.used.1.max(c.col + 1);
            }
            let mut places: Vec<(u32, u32)> = (near.iter())
                .filter(|n| n.0 == si)
                .map(|n| (n.1, n.2))
                .collect();
            if places.is_empty() {
                sheets.push(out);
                continue;
            }
            places.push((0, out.used.1 + 1));
            places.sort_unstable();
            places.dedup();
            let sizes = super::looks::sizes(sheet).map_err(|e| e.to_string())?;
            for &(row, col) in &places {
                // As far as the largest chart can reach over small cells.
                for c in col..(col + 400).min(MAX_COLS) {
                    if out.columns.contains_key(&c) {
                        continue;
                    }
                    if let Some((width, hidden)) = sizes.column(c) {
                        let one = PlanColumn {
                            width: Some(characters(width)),
                            hidden,
                            ..PlanColumn::default()
                        };
                        out.columns.insert(c, one);
                    }
                }
                for r in row..(row + 400).min(MAX_ROWS) {
                    if let Some((height, hidden)) = sizes.row(sheet, r) {
                        let one = PlanRow {
                            height: Some(height),
                            hidden,
                            ..PlanRow::default()
                        };
                        out.rows.insert(r, one);
                    }
                }
            }
            sheets.push(out);
        }
        let tables = self.book.tables.iter().map(|t| TableInfo {
            name: t.name.clone(),
            sheet: t.sheet as u32,
            range: t.range,
            header: t.header,
            totals: t.totals,
            columns: t.columns.clone(),
        });
        let names = self.book.names.iter().map(|n| {
            let body = n.refers.trim();
            let body = body.strip_prefix('=').unwrap_or(body);
            let body = (body.len() <= crate::formula::parse::MAX_FORMULA_LEN)
                .then(|| parse_stored(body).ok())
                .flatten()
                .filter(fixed);
            (
                n.name.clone(),
                n.scope.map(|s| s as u32),
                body.map(Arc::new),
            )
        });
        Ok(Host {
            tables: tables.collect(),
            names: names.collect(),
            sheets,
            from_1904: self.book.date1904,
            money: self.money.clone(),
            asked: self.fmt.asked.clone(),
            ..Host::default()
        })
    }

    /// Puts into the workbook what the instructions add, and takes out what
    /// they remove. Gives the looks of rules that join the others.
    pub(super) fn add(
        &mut self,
        edit: &Edit,
        marks: &[Mark],
        files: &Files,
        written: &HashSet<usize>,
        looks: &mut StyleBook,
    ) -> Result<String, String> {
        let mut cuts = self.cuts(edit, marks);
        let wanted = !marks.is_empty() || edit.add.values().any(|a| *a != EditAdd::default());
        if !self.problems.is_empty() || !wanted && cuts.is_empty() {
            return Ok(String::new());
        }
        if !wanted {
            let mut graft = Graft::new(self, None)?;
            for (si, cut) in &cuts {
                graft.sheet(*si, cut)?;
                graft.without_empty(*si, cut)?;
            }
            return graft.finish();
        }
        let mut wb = Workbook {
            heseb: crate::model::FORMAT_VERSION,
            lang: edit.lang.clone(),
            region: edit.region.clone(),
            currency: edit.currency.clone(),
            styles: edit.styles.clone(),
            ..Workbook::default()
        };
        let names: Vec<String> = self.book.sheets.iter().map(|s| s.name.clone()).collect();
        wb.sheets = (names.iter())
            .map(|name| Sheet {
                name: name.clone(),
                ..Sheet::default()
            })
            .collect();
        let mut near: Vec<(usize, u32, u32)> = Vec::new();
        for (name, a) in &edit.add {
            let Some(si) = self.book.sheet_by_name(name) else {
                continue;
            };
            let s = &mut wb.sheets[si];
            s.charts.extend(a.charts.iter().cloned());
            s.images.extend(a.images.iter().cloned());
            s.text_boxes.extend(a.text_boxes.iter().cloned());
            s.shapes.extend(a.shapes.iter().cloned());
            s.validations.extend(a.validations.iter().cloned());
            s.conditional.extend(a.conditional.iter().cloned());
            s.sparklines.extend(a.sparklines.iter().cloned());
            let places = (a.charts.iter().map(|c| c.at.as_deref()))
                .chain(a.images.iter().map(|c| c.at.as_deref()))
                .chain(a.text_boxes.iter().map(|c| c.at.as_deref()))
                .chain(a.shapes.iter().map(|c| c.at.as_deref()));
            for at in places {
                let at = at.and_then(|a| CellRef::parse(a.trim()));
                let at = at.unwrap_or(CellRef::new(0, 0));
                near.push((si, at.row, at.col));
            }
        }
        let mut from: HashMap<String, &str> = HashMap::new();
        for m in marks {
            let at = CellRef::new(m.key.1, m.key.2).to_string();
            near.push(m.key);
            from.insert(format!("/sheets/{}/cells/{at}", m.key.0), &m.path);
            let cell = CellSpec::Full(Box::new(m.cell.clone()));
            wb.sheets[m.key.0].cells.insert(at, cell);
        }
        let host = self.host(&near, written)?;
        let mut cx = Cx::new(64);
        let plan = crate::build::build_on(&wb, self.limits, files, &mut cx, Some(host));
        // Said where the instructions say it.
        let place = |path: &str| -> String {
            let hit = from.iter().find_map(|(k, v)| {
                let rest = path.strip_prefix(k.as_str())?;
                (rest.is_empty() || rest.starts_with('/')).then(|| format!("{v}{rest}"))
            });
            hit.unwrap_or_else(|| {
                let rest = path.strip_prefix("/sheets/");
                let rest = rest.and_then(|r| r.split_once('/'));
                match rest.and_then(|(i, r)| Some((names.get(i.parse::<usize>().ok()?)?, r))) {
                    Some((name, rest)) => format!("/add/{}/{rest}", esc(name)),
                    None => path.to_owned(),
                }
            })
        };
        for p in cx.finish() {
            self.err(&place(&p.path), p.message, p.hint);
        }
        let Some(mut plan) = plan.filter(|_| self.problems.is_empty()) else {
            return Ok(String::new());
        };
        for p in std::mem::take(&mut plan.warnings) {
            self.warn(
                &place(&p.path),
                p.message,
                p.hint.as_deref().map(Into::into),
            );
        }
        // The axes of charts say how the numbers of their cells look.
        let mut firsts: Vec<Key> = Vec::new();
        for c in plan.sheets.iter().flat_map(|s| &s.charts) {
            for s in &c.series {
                let names = match &s.name {
                    Some(SeriesName::Cell(r)) => Some(*r),
                    _ => None,
                };
                for r in [Some(s.values), s.categories, names].into_iter().flatten() {
                    firsts.push((r.sheet, r.range.r1, r.range.c1));
                }
            }
        }
        firsts.sort_unstable();
        firsts.dedup();
        let codes = self.formats_of(&firsts, written, looks)?;
        for (key, code) in firsts.into_iter().zip(codes) {
            let at = (key.1, key.2);
            if plan.sheets[key.0].cells.contains_key(&at) {
                continue;
            }
            let style = match code.filter(|c| c != "General") {
                Some(code) => {
                    plan.styles.push(StyleProps {
                        format: Some(code),
                        ..StyleProps::default()
                    });
                    plan.styles.len() as u32 - 1
                }
                None => 0,
            };
            let cell = PlanCell {
                content: Content::Blank,
                style,
                extra: None,
            };
            plan.sheets[key.0].cells.insert(at, cell);
        }
        self.newer_charts(&mut plan, written, looks)?;
        for p in crate::build::newer::find_totals(&mut plan) {
            self.err(&place(&p.path), p.message, p.hint);
        }
        if !self.problems.is_empty() {
            return Ok(String::new());
        }
        for (si, s) in plan.sheets.iter().enumerate() {
            let cut = cuts.entry(si).or_default();
            let rules = s.validations.iter().flat_map(|v| &v.ranges);
            cut.validations.extend(rules);
            cut.sparklines.extend(s.sparklines.iter().map(|x| x.at));
        }
        let touched: HashSet<usize> = (edit.add.keys())
            .filter_map(|n| self.book.sheet_by_name(n))
            .chain(marks.iter().map(|m| m.key.0))
            .collect();
        let bytes = crate::write::write(&plan)?;
        let limits = PackageLimits {
            file_bytes: usize::MAX,
            parts: usize::MAX,
            part_bytes: u64::from(u32::MAX),
            total_bytes: u64::MAX,
        };
        let mut graft = Graft::new(self, Some(Package::open(&bytes, &limits)?))?;
        for (si, cut) in &cuts {
            graft.sheet(*si, cut)?;
            if touched.contains(si) {
                graft.join(*si)?;
            }
            graft.without_empty(*si, cut)?;
        }
        let charts = std::mem::take(&mut graft.charts);
        let out = graft.finish()?;
        self.copy_into(&charts, written, looks)?;
        Ok(out)
    }

    /// Puts into the plan what the cells of charts of the newer kinds say,
    /// where names, colours and totals depend on it.
    fn newer_charts(
        &mut self,
        plan: &mut crate::build::Plan,
        written: &HashSet<usize>,
        looks: &mut StyleBook,
    ) -> Result<(), String> {
        use crate::build::newer::MAX_NAMED;
        use crate::formula::Value;
        let mut keys: Vec<Key> = Vec::new();
        let mut take = |r: &crate::build::ChartRange| {
            let cells = (r.range.r1..=r.range.r2)
                .flat_map(|row| (r.range.c1..=r.range.c2).map(move |col| (r.sheet, row, col)));
            if keys.len() < 4_000_000 {
                keys.extend(cells.take(MAX_NAMED as usize * 8));
            }
        };
        for c in plan.sheets.iter().flat_map(|s| &s.new_charts) {
            for s in &c.series {
                if let Some(SeriesName::Cell(r)) = &s.name {
                    take(r);
                }
                if c.colors.is_empty() && c.named.is_empty() {
                    continue;
                }
                take(&s.values);
                s.categories.iter().for_each(&mut take);
            }
        }
        keys.sort_unstable();
        keys.dedup();
        let all = self.shown_at(&keys, written, looks)?;
        let mut styles: HashMap<String, u32> = HashMap::new();
        for (key, now) in keys.into_iter().zip(all) {
            let content = match now.value {
                None | Some(Value::Empty) => continue,
                Some(Value::Num(n)) => Content::Number(n),
                Some(v) => Content::Spilled(v),
            };
            let code = now.code.filter(|c| c != "General").unwrap_or_default();
            let next = plan.styles.len() as u32;
            let style = match code.is_empty() {
                true => 0,
                false => *styles.entry(code.clone()).or_insert(next),
            };
            if style == next {
                plan.styles.push(StyleProps {
                    format: Some(code),
                    ..StyleProps::default()
                });
            }
            let cells = &mut plan.sheets[key.0].cells;
            let at = (key.1, key.2);
            let mut cell = cells.get(&at).cloned().unwrap_or(PlanCell {
                content: Content::Blank,
                style,
                extra: None,
            });
            if cell.content == Content::Blank {
                cell.content = content;
                cells.insert(at, cell);
            }
        }
        Ok(())
    }
}
