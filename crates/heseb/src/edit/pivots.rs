//! Pivot tables and slicers added to the sheets of an existing workbook.
//!
//! They come last, over the workbook as all other changes leave it. What the
//! pivot tables show is worked out as in a new workbook: one with the same
//! sheets and only the cells that are summed up. Its numbers go into the
//! cells of the existing workbook, and its parts beside those there are.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use super::graft::{Graft, MAIN, RELATION, join_list, opened, relate, rels, tops};
use super::patch::{self, Change};
use super::styles::StyleBook;
use super::{Body, DateKind, Edit, Key, SetOp, Work, cells_meant, esc};
use crate::addr::{CellRef, Range};
use crate::build::{Content, HostCell, Plan, PlanCell, PlanTable, PlanTableColumn, SlicerOf};
use crate::date::FROM_1904;
use crate::decode::Cx;
use crate::files::Files;
use crate::formula::Value;
use crate::formula::parse::parse;
use crate::model::{Pivot, PivotFunction, Sheet, Slicer, Timeline, Workbook};
use crate::numfmt;
use crate::package::{Package, PackageLimits};
use crate::style::StyleProps;
use crate::xml::{XmlError, attr, attr_local, escape_attr};

/// The pivot tables and slicers to add, by the sheet that gets them.
#[derive(Default, Clone)]
pub(super) struct Asked {
    sheets: BTreeMap<String, (Vec<Pivot>, Vec<Slicer>, Vec<Timeline>)>,
    lang: Option<String>,
    region: Option<String>,
    currency: Option<String>,
    now: Option<String>,
}

impl Asked {
    /// Takes them out of the instructions.
    pub(super) fn of(edit: &mut Edit) -> Self {
        let mut out = Self {
            lang: edit.lang.clone(),
            region: edit.region.clone(),
            currency: edit.currency.clone(),
            now: edit.now.clone(),
            ..Self::default()
        };
        edit.add.retain(|name, a| {
            if a.pivots.is_empty() && a.slicers.is_empty() && a.timelines.is_empty() {
                return true;
            }
            let pivots = std::mem::take(&mut a.pivots);
            let slicers = std::mem::take(&mut a.slicers);
            let timelines = std::mem::take(&mut a.timelines);
            out.sheets
                .insert(name.clone(), (pivots, slicers, timelines));
            *a != super::EditAdd::default()
        });
        out
    }

    /// The slicers of copied sheets, which are made anew for the copies.
    pub(super) fn copies(
        edit: &Edit,
        all: Vec<(String, Slicer)>,
        timed: Vec<(String, Timeline)>,
    ) -> Self {
        let mut out = Self::of(&mut Edit {
            lang: edit.lang.clone(),
            region: edit.region.clone(),
            currency: edit.currency.clone(),
            now: edit.now.clone(),
            ..Edit::default()
        });
        for (sheet, s) in all {
            let gone = edit.remove.get(&sheet).map(|r| &r.slicers);
            if gone != Some(&super::Which::All) {
                out.sheets.entry(sheet).or_default().1.push(s);
            }
        }
        for (sheet, t) in timed {
            let gone = edit.remove.get(&sheet).map(|r| &r.timelines);
            if gone != Some(&super::Which::All) {
                out.sheets.entry(sheet).or_default().2.push(t);
            }
        }
        out
    }

    /// Each of them by itself.
    pub(super) fn singly(&self) -> Vec<Self> {
        let mut out = Vec::new();
        for (name, (_, slicers, timelines)) in &self.sheets {
            for s in slicers {
                out.push(Self {
                    sheets: BTreeMap::from([(
                        name.clone(),
                        (Vec::new(), vec![s.clone()], Vec::new()),
                    )]),
                    ..self.clone()
                });
            }
            for t in timelines {
                out.push(Self {
                    sheets: BTreeMap::from([(
                        name.clone(),
                        (Vec::new(), Vec::new(), vec![t.clone()]),
                    )]),
                    ..self.clone()
                });
            }
        }
        out
    }

    /// What its slicers are for, for a message.
    pub(super) fn named(&self) -> String {
        let all = self.sheets.iter().flat_map(|(n, (_, l, t))| {
            (l.iter().map(|s| &s.column))
                .chain(t.iter().map(|t| &t.column))
                .map(move |c| (n, c))
        });
        let all = all.map(|(n, c)| format!("\"{c}\" on \"{n}\""));
        all.collect::<Vec<_>>().join(", ")
    }

    pub(super) fn is_empty(&self) -> bool {
        self.sheets.is_empty()
    }

    /// What is left to do once everything else is done.
    pub(super) fn rest(&self) -> Edit {
        Edit {
            heseb: crate::model::FORMAT_VERSION,
            lang: self.lang.clone(),
            region: self.region.clone(),
            currency: self.currency.clone(),
            now: self.now.clone(),
            ..Edit::default()
        }
    }
}

/// Pivot tables that are worked out, to be put into the workbook.
pub(super) struct Made {
    plan: Plan,
    /// The cells they may come to fill.
    pub(super) rooms: Vec<(usize, Range)>,
    pub(super) cells: usize,
}

/// What the slicers of a workbook remember.
pub(super) struct OldCache {
    pub(super) name: String,
    /// The number of the table and that of its column.
    pub(super) table: Option<(u32, u32)>,
    /// The header of the column, and the pivot tables.
    pub(super) column: String,
    pub(super) pivots: Vec<(u32, String)>,
}

/// The number of a table in the file, and those of its columns.
pub(super) struct TableIds {
    pub(super) id: u32,
    pub(super) columns: Vec<u32>,
    filter: bool,
}

pub(super) fn number(attrs: &str, name: &str) -> Option<u32> {
    attr(attrs, name)?.trim().parse().ok()
}

impl Work<'_, '_> {
    pub(super) fn table_ids(&mut self, part: &str) -> Result<TableIds, String> {
        let text = self.book.pkg.read_text(part)?;
        let mut out = TableIds {
            id: 0,
            columns: Vec::new(),
            filter: false,
        };
        patch::map_elements(&text, &mut |at| {
            match (at.depth, at.name) {
                (0, _) => out.id = number(at.attrs, "id").unwrap_or(0),
                (1, "autoFilter") => out.filter = true,
                (2, "tableColumn") => out.columns.extend(number(at.attrs, "id")),
                _ => {}
            }
            Change::default()
        })
        .map_err(|e| format!("the part {part} cannot be read: {e}"))?;
        Ok(out)
    }

    /// The numbers the file has for its sheets.
    pub(super) fn tabs(&mut self) -> Result<Vec<u32>, String> {
        let part = self.book.workbook_part.clone();
        let text = self.book.pkg.read_text(&part)?;
        let bad = |e: XmlError| format!("the part {part} cannot be read: {e}");
        if (tops(&text).map_err(bad)?.attrs).contains("purl.oclc.org/ooxml") {
            return Err(
                "no pivot table or slicer can be added: the workbook is kept in the strict form of the format; save it as an ordinary XLSX first"
                    .into(),
            );
        }
        let mut tabs: HashMap<String, u32> = HashMap::new();
        patch::map_elements(&text, &mut |at| {
            let name = attr(at.attrs, "name").filter(|_| at.name == "sheet");
            let id = number(at.attrs, "sheetId");
            tabs.extend(name.zip(id).map(|(n, id)| (n.into_owned(), id)));
            Change::default()
        })
        .map_err(bad)?;
        let id = |s: &crate::book::SheetEntry| tabs.get(&s.name).copied().unwrap_or(0);
        Ok(self.book.sheets.iter().map(id).collect())
    }

    /// What slicers of the workbook remember.
    pub(super) fn old_caches(&mut self) -> Result<Vec<OldCache>, String> {
        let book = self.book.workbook_part.clone();
        let mut out = Vec::new();
        for r in rels(&mut self.book.pkg, &book)? {
            if r.external || !r.kind.ends_with("/slicerCache") || !self.book.pkg.has(&r.target) {
                continue;
            }
            let text = self.book.pkg.read_text(&r.target)?;
            let mut one = OldCache {
                name: String::new(),
                table: None,
                column: String::new(),
                pivots: Vec::new(),
            };
            patch::map_elements(&text, &mut |at| {
                if at.depth == 0 {
                    one.name = attr(at.attrs, "name").unwrap_or_default().into_owned();
                    let column = attr(at.attrs, "sourceName").unwrap_or_default();
                    one.column = crate::book::unescape_x(&column);
                } else if at.name == "pivotTable" {
                    let name = attr(at.attrs, "name").unwrap_or_default().into_owned();
                    one.pivots
                        .push((number(at.attrs, "tabId").unwrap_or(0), name));
                } else if at.name == "tableSlicerCache" {
                    one.table = number(at.attrs, "tableId").zip(number(at.attrs, "column"));
                }
                Change::default()
            })
            .map_err(|e| format!("the part {} cannot be read: {e}", r.target))?;
            out.push(one);
        }
        Ok(out)
    }

    /// The names of the slicers and timelines, in small letters.
    fn old_names(&mut self) -> Result<HashSet<String>, String> {
        let mut out = HashSet::new();
        let parts: Vec<String> = self.book.sheets.iter().map(|s| s.part.clone()).collect();
        for part in parts {
            for kind in ["/slicer", "/timeline"] {
                for (_, name, _) in listed(&mut self.book.pkg, &part, kind)? {
                    out.insert(name.to_lowercase());
                }
            }
        }
        Ok(out)
    }

    /// The cells a source means, if that can be told. What is wrong with it
    /// is said later.
    fn source_cells(&self, text: &str, si: usize) -> Option<(usize, Range)> {
        use crate::formula::ast::{AreaKind, Expr, SheetRef};
        let body = text.trim();
        let body = body.strip_prefix('=').unwrap_or(body);
        let expr = parse(body).ok()?;
        let table = |name: &str| {
            let name = name.to_lowercase();
            let t = self
                .book
                .tables
                .iter()
                .find(|t| t.name.to_lowercase() == name)?;
            Some((t.sheet, t.range))
        };
        let (sheet, range, kind) = match expr.unparen() {
            Expr::Name(n) => {
                if let Some(t) = table(n) {
                    return Some(t);
                }
                let n = n.to_lowercase();
                let all = || {
                    self.book
                        .names
                        .iter()
                        .filter(|d| d.name.to_lowercase() == n)
                };
                let def = all().find(|d| d.scope == Some(si));
                let def = def.or_else(|| all().find(|d| d.scope.is_none()))?;
                let (s, r) = cells_meant(&self.book, def)?;
                (s, r, None)
            }
            Expr::Table(t) => return table(&t.table),
            Expr::Ref(r) => {
                let sheet = match &r.sheet {
                    None => si,
                    Some(SheetRef::One(name)) => self.book.sheet_by_name(name)?,
                    Some(SheetRef::Span(..)) => return None,
                };
                (sheet, r.area.range, Some(r.area.kind))
            }
            _ => return None,
        };
        let mut range = range;
        match kind {
            Some(AreaKind::Cols) => range.r1 = 0,
            Some(AreaKind::Rows) => range.c1 = 0,
            _ => {}
        }
        Some((sheet, range))
    }

    /// Works out the pivot tables that are asked for, and puts their numbers
    /// among the new content of the cells.
    pub(super) fn pivot_tables(
        &mut self,
        asked: &Asked,
        files: &Files,
        looks: &mut StyleBook,
    ) -> Result<Option<Made>, String> {
        let mut wb = Workbook {
            heseb: crate::model::FORMAT_VERSION,
            lang: asked.lang.clone(),
            region: asked.region.clone(),
            currency: asked.currency.clone(),
            now: asked.now.clone(),
            ..Workbook::default()
        };
        let names: Vec<String> = self.book.sheets.iter().map(|s| s.name.clone()).collect();
        wb.sheets = (names.iter())
            .map(|name| Sheet {
                name: name.clone(),
                ..Sheet::default()
            })
            .collect();
        let mut near = Vec::new();
        for (name, (pivots, slicers, timelines)) in &asked.sheets {
            let path = format!("/add/{}", esc(name));
            let Some(si) = self.sheet_named(name, &path) else {
                continue;
            };
            let s = &mut wb.sheets[si];
            s.pivots.extend(pivots.iter().cloned());
            s.slicers.extend(slicers.iter().cloned());
            s.timelines.extend(timelines.iter().cloned());
            let places = slicers
                .iter()
                .map(|l| &l.at)
                .chain(timelines.iter().map(|t| &t.at));
            for at in places {
                let at = at.as_deref().and_then(|a| CellRef::parse(a.trim()));
                let at = at.unwrap_or(CellRef::new(0, 0));
                near.push((si, at.row, at.col));
            }
        }
        if !self.problems.is_empty() {
            return Ok(None);
        }
        let mut host = self.host(&near, &HashSet::new())?;
        host.slicers = self.old_names()?;
        host.remembered = (self.old_caches()?.into_iter().map(|c| c.name))
            .chain(self.old_timed()?.into_iter().map(|t| t.name))
            .map(|n| n.to_lowercase())
            .collect();
        let shifted = self.sources(&wb, &mut host.sheets, looks)?;
        if !self.problems.is_empty() {
            return Ok(None);
        }
        let old = self.old_caches()?;
        let tabs = self.tabs()?;
        let pivots = self.old_pivots()?;
        let names_of = pivots
            .iter()
            .map(|p| (p.name.trim().to_lowercase(), p.name.clone()));
        host.pivots = names_of.collect();
        host.ready = self.old_slicers(&wb, &pivots, &tabs, looks)?;
        let timed = self.old_timelines(&wb, &pivots, &tabs, looks)?;
        host.ready_timed = timed.ready;
        host.caches.extend(timed.together);
        if !self.problems.is_empty() {
            return Ok(None);
        }
        // Another slicer for the same remembers with those there are.
        for of in host.ready.values().map(|r| &r.0) {
            let SlicerOf::Old { pivots, field, .. } = of else {
                continue;
            };
            let mine: BTreeSet<&(u32, String)> = pivots.iter().collect();
            for o in old.iter().filter(|o| o.column == *field) {
                let theirs: BTreeSet<&(u32, String)> = o.pivots.iter().collect();
                if mine == theirs {
                    host.caches.push(((0, of.clone()), o.name.clone()));
                } else if let Some(p) = mine.intersection(&theirs).next() {
                    let message = format!(
                        "the pivot table \"{}\" has a slicer for \"{field}\" already that filters other pivot tables with it",
                        p.1
                    );
                    let hint = "let the new one name the same pivot tables";
                    self.problems.push(crate::Problem {
                        path: "/add".into(),
                        message,
                        hint: Some(hint.into()),
                    });
                }
            }
        }
        if !self.problems.is_empty() {
            return Ok(None);
        }
        // The tables slicers may filter.
        for (si, s) in wb.sheets.iter().enumerate() {
            if s.slicers.iter().all(|l| l.table.is_none()) {
                continue;
            }
            let here: Vec<_> = (self.book.tables.iter())
                .filter(|t| t.sheet == si)
                .cloned()
                .collect();
            for (i, t) in here.iter().enumerate() {
                let ids = self.table_ids(&t.part)?;
                for (c, id) in ids.columns.iter().enumerate() {
                    let cache = old.iter().find(|o| o.table == Some((ids.id, *id)));
                    if let Some(cache) = cache {
                        let of = SlicerOf::Table {
                            table: i,
                            column: c,
                        };
                        host.caches.push(((si, of), cache.name.clone()));
                    }
                }
                let columns = t.columns.iter().map(|name| PlanTableColumn {
                    name: name.clone(),
                    formula: None,
                    total: None,
                    total_label: None,
                    total_formula: None,
                });
                host.sheets[si].tables.push(PlanTable {
                    name: t.name.clone(),
                    range: t.range,
                    header: t.header,
                    totals: t.totals,
                    columns: columns.collect(),
                    style: None,
                    banded_rows: false,
                    banded_columns: false,
                    first_column: false,
                    last_column: false,
                    filter: ids.filter,
                    rules: Vec::new(),
                    sort: Vec::new(),
                });
            }
        }
        let mut cx = Cx::new(64);
        let plan = crate::build::build_on(&wb, self.limits, files, &mut cx, Some(host));
        // Said where the instructions say it.
        let place = |path: &str| -> String {
            let rest = path
                .strip_prefix("/sheets/")
                .and_then(|r| r.split_once('/'));
            match rest.and_then(|(i, r)| Some((names.get(i.parse::<usize>().ok()?)?, r))) {
                Some((name, rest)) => format!("/add/{}/{rest}", esc(name)),
                None => path.to_owned(),
            }
        };
        for p in cx.finish() {
            self.err(&place(&p.path), p.message, p.hint);
        }
        let Some(mut plan) = plan.filter(|_| self.problems.is_empty()) else {
            return Ok(None);
        };
        for p in std::mem::take(&mut plan.warnings) {
            self.warn(
                &place(&p.path),
                p.message,
                p.hint.as_deref().map(Into::into),
            );
        }
        self.rooms_free(&plan)?;
        if !self.problems.is_empty() {
            return Ok(None);
        }
        let mut made = Made {
            rooms: Vec::new(),
            cells: 0,
            plan,
        };
        self.pivot_cells(&mut made, &shifted);
        Ok(Some(made))
    }

    /// Reads the cells that are summed up. Gives whether days among their
    /// labels are counted as from 1900.
    fn sources(
        &mut self,
        wb: &Workbook,
        sheets: &mut [crate::build::HostSheet],
        looks: &mut StyleBook,
    ) -> Result<bool, String> {
        let from_1904 = self.book.date1904;
        let mut wanted: BTreeMap<usize, Vec<Range>> = BTreeMap::new();
        // The columns whose days stand among the labels, by sheet, and where
        // they do.
        let mut labels: HashSet<(usize, u32, u32)> = HashSet::new();
        let pivots = (wb.sheets.iter().enumerate())
            .flat_map(|(si, s)| s.pivots.iter().enumerate().map(move |(i, p)| (si, i, p)))
            .take(self.limits.pivots);
        for (si, i, p) in pivots {
            let Some((sheet, r)) = self.source_cells(&p.source, si) else {
                continue;
            };
            let all = wanted.entry(sheet).or_default();
            if !all.contains(&r) {
                all.push(r);
            }
            if !from_1904 {
                continue;
            }
            let key = |s: &str| s.trim().to_lowercase();
            let fields = p.rows.iter().chain(&p.columns).chain(&p.filters);
            let fields = fields.map(|f| &f.0.field);
            let fields: HashSet<String> = fields.chain(p.filter.keys()).map(|f| key(f)).collect();
            let summed: HashSet<String> = (p.values.iter())
                .filter(|v| {
                    !matches!(
                        v.0.function,
                        PivotFunction::Count | PivotFunction::CountNumbers
                    )
                })
                .map(|v| key(&v.0.field))
                .collect();
            let Some(index) = &self.sheets[sheet] else {
                continue;
            };
            let head = Range { r2: r.r1, ..r };
            for c in index
                .rows_in(head)
                .iter()
                .flat_map(|x| index.cells_in(x, r.c1, r.c2))
            {
                let Value::Text(t) = self.cached(index, c) else {
                    continue;
                };
                let name = key(&t);
                if fields.contains(&name) {
                    labels.insert((sheet, r.r1, c.col));
                    if summed.contains(&name) {
                        let path = format!("/add/{}/pivots/{i}/values", esc(&wb.sheets[si].name));
                        let message = format!(
                            "\"{t}\" is both a field and summed up; in a workbook that counts its days from 1904 Heseb does one of the two"
                        );
                        self.problems.push(crate::Problem {
                            path,
                            message,
                            hint: Some("count it, or leave it out of the values".into()),
                        });
                    }
                }
            }
        }
        // Slicers and timelines may name columns that stand nowhere in the
        // table.
        if from_1904 {
            let named = (wb.sheets.iter().flat_map(|s| &s.slicers).map(|l| &l.column)).chain(
                wb.sheets
                    .iter()
                    .flat_map(|s| &s.timelines)
                    .map(|t| &t.column),
            );
            let named: HashSet<String> = named.map(|c| c.trim().to_lowercase()).collect();
            for (&sheet, ranges) in &wanted {
                let Some(index) = &self.sheets[sheet] else {
                    continue;
                };
                for r in ranges {
                    let head = Range { r2: r.r1, ..*r };
                    for c in index
                        .rows_in(head)
                        .iter()
                        .flat_map(|x| index.cells_in(x, r.c1, r.c2))
                    {
                        if let Value::Text(t) = self.cached(index, c)
                            && named.contains(&t.trim().to_lowercase())
                        {
                            labels.insert((sheet, r.r1, c.col));
                        }
                    }
                }
            }
        }
        // A format that follows the language of the reader is written in the
        // one of the instructions.
        let date = |id: u32| match id {
            14 => Some(self.fmt.resolve("date")),
            22 => Some(self.fmt.resolve("datetime")),
            _ => None,
        };
        let local = [date(14), date(22)];
        let mut read = 0u64;
        for (sheet, ranges) in wanted {
            let Some(index) = self.sheets[sheet].take() else {
                continue;
            };
            let mut out: BTreeMap<(u32, u32), HostCell> = BTreeMap::new();
            for r in ranges {
                for x in index.rows_in(r) {
                    for c in index.cells_in(x, r.c1, r.c2) {
                        read += 1;
                        if read > self.limits.cells.saturating_mul(4) {
                            self.sheets[sheet] = Some(index);
                            return Err("the pivot tables sum up too many cells".into());
                        }
                        if out.contains_key(&(c.row, c.col)) {
                            continue;
                        }
                        let open = c.formula.is_some() && c.value.is_none() && c.inline.is_none();
                        let mut value = (!open).then(|| self.cached(&index, c));
                        let look = looks.shown(&mut self.book, c.style)?;
                        let code = match look.code.as_str() {
                            "m/d/yyyy" if !look.sure => local[0].clone(),
                            "m/d/yyyy h:mm" if !look.sure => local[1].clone(),
                            "General" => None,
                            code => Some(code.to_owned()),
                        };
                        let label = || labels.contains(&(sheet, r.r1, c.col)) && c.row > r.r1;
                        if let Some(Value::Num(n)) = &mut value
                            && from_1904
                            && code.as_deref().is_some_and(numfmt::is_date_format)
                            && label()
                        {
                            *n += FROM_1904;
                        }
                        let cell = HostCell {
                            row: c.row,
                            col: c.col,
                            value,
                            format: code,
                        };
                        out.insert((c.row, c.col), cell);
                    }
                }
            }
            self.sheets[sheet] = Some(index);
            sheets[sheet].cells = out.into_values().collect();
        }
        Ok(from_1904)
    }

    /// Whether the pivot tables have the room they may come to need.
    fn rooms_free(&mut self, plan: &Plan) -> Result<(), String> {
        for (si, s) in plan.sheets.iter().enumerate() {
            if s.pivots.is_empty() {
                continue;
            }
            let path = format!("/add/{}/pivots", esc(&s.name));
            let part = self.book.sheets[si].part.clone();
            let old: Vec<(String, Range)> = listed(&mut self.book.pkg, &part, "/pivotTable")?
                .into_iter()
                .filter_map(|(_, name, at)| Some((name, Range::parse(&at?)?)))
                .collect();
            let text = self.book.pkg.read_text(&part)?;
            let mut protected = false;
            patch::map_elements(&text, &mut |at| {
                if at.name == "sheetData" {
                    return Change::skip();
                }
                if at.name == "sheetProtection" {
                    protected = attr(at.attrs, "sheet").is_some_and(|v| v == "1" || v == "true");
                }
                Change::default()
            })
            .map_err(|e| format!("the part {part} cannot be read: {e}"))?;
            drop(text);
            if protected {
                self.warn(
                    &path,
                    "Excel cannot fill a pivot table on a protected sheet; it keeps the numbers of this file",
                    Some("leave the sheet with the pivot table unprotected".into()),
                );
            }
            for p in &s.pivots {
                let room = p.room;
                let Some(sheet) = &self.sheets[si] else {
                    continue;
                };
                let range = |r: &Range| format!("{}:{}", r.first(), r.last());
                let table = || {
                    let mut all = self.book.tables.iter().filter(|t| t.sheet == si);
                    let t = all.find(|t| t.range.overlaps(&room))?;
                    Some(format!("the table \"{}\"", t.name))
                };
                let other = || {
                    let o = old.iter().find(|o| o.1.overlaps(&room))?;
                    Some(format!("the pivot table \"{}\"", o.0))
                };
                let merged = || {
                    let m = sheet.merges.iter().find(|m| m.overlaps(&room))?;
                    Some(format!("the merged cells {}", range(m)))
                };
                let cell = || {
                    let mut all = (sheet.rows_in(room).iter())
                        .flat_map(|x| sheet.cells_in(x, room.c1, room.c2));
                    let c = all.find(|c| c.formula.is_some() || super::grow::filled(c))?;
                    Some(format!("the cell {}", CellRef::new(c.row, c.col)))
                };
                let array = || {
                    let mut all = self.wide.iter().filter(|w| w.0 == si);
                    let w = all.find(|w| w.1.overlaps(&room))?;
                    Some(format!("the array formula in {}", w.1.first()))
                };
                let hit = table()
                    .or_else(other)
                    .or_else(merged)
                    .or_else(cell)
                    .or_else(array);
                if let Some(what) = hit {
                    let message = format!(
                        "the pivot table \"{}\" may grow as far as {} and would run into {what}; Excel does not fill a pivot table over other content",
                        p.name,
                        room.last()
                    );
                    let hint = "move it with \"at\", or give it a sheet of its own";
                    self.err(&path, message, Some(hint.into()));
                    continue;
                }
                // One that stands above grows downwards.
                let above = old.iter().find(|o| {
                    let down = Range {
                        r2: crate::addr::MAX_ROWS - 1,
                        ..o.1
                    };
                    down.overlaps(&room)
                });
                if let Some((name, _)) = above {
                    let message = format!(
                        "the pivot table \"{}\" stands below \"{name}\", which can grow no further than to it",
                        p.name
                    );
                    self.warn(&path, message, Some("set it beside the other one".into()));
                }
            }
        }
        Ok(())
    }

    /// Puts what the pivot tables show among the new content.
    fn pivot_cells(&mut self, made: &mut Made, from_1904: &bool) {
        let local = [self.fmt.resolve("date"), self.fmt.resolve("datetime")];
        let path: Arc<str> = Arc::from("/add");
        let mut new: Vec<(Key, SetOp)> = Vec::new();
        for (si, s) in made.plan.sheets.iter_mut().enumerate() {
            let cells = std::mem::take(&mut s.cells);
            for p in &mut s.pivots {
                made.rooms.push((si, p.room));
                let Some(body) = p.body else {
                    continue;
                };
                let first = p.first_number();
                let room = p.room;
                let last = Range {
                    r2: body.r2,
                    c2: body.c2.max(room.c1 + 1),
                    ..room
                };
                for ((row, col), cell) in cells.range((last.r1, 0)..=(last.r2, u32::MAX)) {
                    if !(last.c1..=last.c2).contains(col) {
                        continue;
                    }
                    let mut value = match &cell.content {
                        Content::Blank | Content::Formula(_) => continue,
                        Content::Number(n) => Value::Num(*n),
                        Content::Text(t) => Value::text(t),
                        Content::Bool(b) => Value::Bool(*b),
                        Content::Error(e) => Value::Err(*e),
                        Content::Spilled(v) => v.clone(),
                        Content::Rich(_) => continue,
                    };
                    let mut look = made.plan.styles[cell.style as usize].clone();
                    let counted = first.is_some_and(|f| *row >= f.row && *col >= f.col);
                    let days = look.format.as_deref().is_some_and(numfmt::is_date_format);
                    let mut date = None;
                    if let (false, true, Value::Num(n)) = (counted, days, &mut value) {
                        if *from_1904 {
                            *n -= FROM_1904;
                        }
                        date = match &look.format {
                            f if f.as_ref() == Some(&local[0]) => Some(DateKind::Date),
                            f if f.as_ref() == Some(&local[1]) => Some(DateKind::DateTime),
                            _ => None,
                        };
                        if date.is_some() {
                            look.format = None;
                        }
                    }
                    let op = SetOp {
                        body: Body::Value(value),
                        date,
                        path: Arc::clone(&path),
                        look: None,
                        props: (look != StyleProps::default()).then(|| Arc::new(look)),
                        from: None,
                    };
                    new.push(((si, *row, *col), op));
                }
            }
        }
        // The writer looks for the headers of what is summed up.
        let mut heads: Vec<(Key, String)> = Vec::new();
        for p in made.plan.sheets.iter().flat_map(|s| &s.pivots) {
            let (sheet, r) = (p.source.sheet, p.source.range);
            let names = (r.c1..=r.c2).zip(&p.fields);
            heads.extend(names.map(|(col, f)| ((sheet, r.r1, col), f.clone())));
        }
        for ((sheet, row, col), name) in heads {
            let cell = PlanCell {
                content: Content::Text(name),
                style: 0,
                extra: None,
            };
            made.plan.sheets[sheet].cells.insert((row, col), cell);
        }
        made.cells = new.len();
        for (key, op) in new {
            self.set(key, op);
        }
    }

    /// Puts the parts of the new pivot tables and slicers into the file.
    pub(super) fn put_pivots(&mut self, made: &Made, looks: &mut StyleBook) -> Result<(), String> {
        let mut formats: Vec<Vec<Option<u32>>> = Vec::new();
        for p in made.plan.sheets.iter().flat_map(|s| &s.pivots) {
            let ids = p.values.iter().map(|v| match &v.format {
                Some(code) => looks.format_id(&mut self.book, code),
                None => Ok(None),
            });
            formats.push(ids.collect::<Result<_, _>>()?);
        }
        // The numbers the file has for its sheets, tables and columns.
        let tabs = self.tabs()?;
        let mut numbers = Numbers {
            formats,
            tabs,
            tables: Vec::new(),
            done: (made.plan.sheets.iter().flat_map(|s| &s.slicers))
                .filter(|l| {
                    matches!(
                        l.of,
                        SlicerOf::Old { .. } | SlicerOf::Timeline { old: Some(_), .. }
                    )
                })
                .map(|l| l.cache.clone())
                .collect(),
            old: (self.old_caches()?.into_iter().map(|c| c.name))
                .chain(self.old_timed()?.into_iter().map(|t| t.name))
                .collect(),
        };
        for s in &made.plan.sheets {
            for t in &s.tables {
                let found = self.book.tables.iter().find(|b| b.name == t.name);
                let found = found.map(|b| b.part.clone());
                let found = found.ok_or("a table with a slicer is gone")?;
                numbers.tables.push(self.table_ids(&found)?);
            }
        }
        let bytes = crate::write::write(&made.plan)?;
        let limits = PackageLimits {
            file_bytes: usize::MAX,
            parts: usize::MAX,
            part_bytes: u64::from(u32::MAX),
            total_bytes: u64::MAX,
        };
        let touched: Vec<usize> = (made.plan.sheets.iter().enumerate())
            .filter(|(_, s)| !s.pivots.is_empty() || !s.slicers.is_empty())
            .map(|(i, _)| i)
            .collect();
        let mut graft = Graft::new(self, Some(Package::open(&bytes, &limits)?))?;
        for &si in &touched {
            if !made.plan.sheets[si].slicers.is_empty() {
                graft.join(si)?;
            }
        }
        graft.join_pivots(&touched, &numbers)?;
        graft.finish()?;
        Ok(())
    }
}

/// How an existing workbook counts what new parts refer to.
pub(super) struct Numbers {
    /// The formats of the numbers of each pivot table.
    formats: Vec<Vec<Option<u32>>>,
    tabs: Vec<u32>,
    tables: Vec<TableIds>,
    /// The names of what new slicers remember of pivot tables that were
    /// there; that counts as the file does.
    done: HashSet<String>,
    /// The names of what slicers remember already.
    old: HashSet<String>,
}

/// The pivot tables or slicers a sheet leads to: the part, the name, and for
/// a pivot table its cells.
pub(super) fn listed(
    pkg: &mut Package<'_>,
    sheet: &str,
    kind: &str,
) -> Result<Vec<(String, String, Option<String>)>, String> {
    let mut out: Vec<(String, String, Option<String>)> = Vec::new();
    for r in rels(pkg, sheet)? {
        if r.external || !r.kind.ends_with(kind) || !pkg.has(&r.target) {
            continue;
        }
        let text = pkg.read_text(&r.target)?;
        patch::map_elements(&text, &mut |at| {
            match at.name {
                "pivotTableDefinition" | "slicer" | "timeline" => {
                    let name = attr(at.attrs, "name").unwrap_or_default();
                    out.push((r.target.clone(), name.into_owned(), None));
                }
                "location" if at.depth == 1 => {
                    if let Some(l) = out.last_mut() {
                        l.2 = attr(at.attrs, "ref").map(|v| v.into_owned());
                    }
                }
                _ => {}
            }
            Change::default()
        })
        .map_err(|e| format!("the part {} cannot be read: {e}", r.target))?;
    }
    Ok(out)
}

impl Graft<'_, '_, '_, '_> {
    /// Puts in the pivot tables of some sheets, what they sum up, and what
    /// slicers remember.
    fn join_pivots(&mut self, sheets: &[usize], n: &Numbers) -> Result<(), String> {
        const BOOK: &str = "xl/workbook.xml";
        let own = self.w.book.workbook_part.clone();
        let mini = self.from()?.read_text(BOOK)?;
        let links = rels(self.from()?, BOOK)?;
        let bad = |e: XmlError| format!("the workbook cannot be changed: {e}");
        for &si in sheets {
            let from = format!("xl/worksheets/sheet{}.xml", si + 1);
            let to = self.w.book.sheets[si].part.clone();
            let mut add = Vec::new();
            for l in rels(self.from()?, &from)? {
                if l.kind.ends_with("/pivotTable") {
                    add.push((l.kind.clone(), self.bring(&l.target)?, false));
                }
            }
            relate(&mut self.w.book.pkg, &to, &add)?;
        }

        // ----- the sources, each with a number of its own -----
        let mut used = source_numbers(&mut self.w.book.pkg, &own)?;
        let mut fresh = 1u32;
        let mut numbers: HashMap<u32, u32> = HashMap::new();
        let mut entries = String::new();
        let mut caches: Vec<(u32, String)> = Vec::new();
        patch::map_elements(&mini, &mut |at| {
            if at.name == "pivotCache"
                && let (Some(id), Some(r)) =
                    (number(at.attrs, "cacheId"), attr_local(at.attrs, "id"))
                && let Some(l) = links.iter().find(|l| l.id == *r)
            {
                caches.push((id, l.target.clone()));
            }
            Change::default()
        })
        .map_err(bad)?;
        for (old, from) in caches {
            let Some(to) = self.made.get(&from).cloned() else {
                continue;
            };
            while !used.insert(fresh) {
                fresh += 1;
            }
            numbers.insert(old, fresh);
            let kind = format!("{RELATION}/pivotCacheDefinition");
            let ids = relate(&mut self.w.book.pkg, &own, &[(kind, to, false)])?;
            entries.push_str(&format!(
                "<pivotCache xmlns=\"{MAIN}\" xmlns:r=\"{RELATION}\" cacheId=\"{fresh}\" r:id=\"{}\"/>",
                ids[0]
            ));
        }
        let renumbered = |at: &str, key: &str| {
            let id = number(at, key).and_then(|id| numbers.get(&id));
            id.map(ToString::to_string)
        };

        // ----- what slicers remember -----
        let mut names = String::new();
        let mut lists: Vec<String> = Vec::new();
        {
            let t = tops(&mini).map_err(bad)?;
            if let Some(list) = t.find("extLst") {
                let inner = &mini[list.all.clone()];
                for e in tops(inner).map_err(bad)?.all {
                    let piece = &inner[e.all.clone()];
                    if piece.contains("slicerCache ") || piece.contains("timelineCacheRef ") {
                        lists.push(piece.to_owned());
                    }
                }
            }
        }
        let mut brought: Vec<String> = Vec::new();
        for list in &mut lists {
            let mut ids: HashMap<String, Option<String>> = HashMap::new();
            patch::map_elements(list, &mut |at| {
                let cache = matches!(at.name, "slicerCache" | "timelineCacheRef");
                if let Some(id) = attr(at.attrs, "r:id").filter(|_| cache) {
                    ids.insert(id.into_owned(), None);
                }
                Change::default()
            })
            .map_err(bad)?;
            for l in &links {
                if !ids.contains_key(&l.id) {
                    continue;
                }
                let text = self.from()?.read_text(&l.target)?;
                let root = tops(&text).map_err(bad)?;
                let name = attr(root.attrs, "name").unwrap_or_default().into_owned();
                // One more slicer for the same column remembers with those
                // there are.
                if n.old.contains(&name) {
                    continue;
                }
                let to = self.bring(&l.target)?;
                let new = relate(
                    &mut self.w.book.pkg,
                    &own,
                    &[(l.kind.clone(), to.clone(), false)],
                )?;
                ids.insert(l.id.clone(), new.into_iter().next());
                names.push_str(&format!(
                    "<definedName xmlns=\"{MAIN}\" name=\"{}\">#N/A</definedName>",
                    escape_attr(&name)
                ));
                if !n.done.contains(&name) {
                    brought.push(to);
                }
            }
            let moved = patch::map_elements(list, &mut |at| {
                let cache = matches!(at.name, "slicerCache" | "timelineCacheRef");
                let id = attr(at.attrs, "r:id").filter(|_| cache);
                match id.map(|id| ids.get(&*id).cloned().flatten()) {
                    Some(Some(new)) => Change::attr("r:id", new),
                    Some(None) => Change::gone(),
                    None => Change::default(),
                }
            });
            if let Some(new) = moved.map_err(bad)? {
                *list = new;
            }
            if !ids.values().any(Option::is_some) {
                list.clear();
            }
        }
        for part in &brought {
            let text = self.w.book.pkg.read_text(part)?;
            let mut lost = false;
            let new = patch::map_elements(&text, &mut |at| match at.name {
                "pivotTable" => {
                    let tab = number(at.attrs, "tabId").and_then(|t| n.tabs.get(t as usize - 1));
                    tab.map_or_else(Change::default, |t| Change::attr("tabId", t.to_string()))
                }
                "tabular" | "state" => match renumbered(at.attrs, "pivotCacheId") {
                    Some(id) => Change::attr("pivotCacheId", id),
                    None => Change::default(),
                },
                "tableSlicerCache" => {
                    let table =
                        number(at.attrs, "tableId").and_then(|t| n.tables.get(t as usize - 1));
                    let column = number(at.attrs, "column");
                    let found = table.zip(column).and_then(|(t, c)| {
                        Some((t.id, *t.columns.get((c as usize).checked_sub(1)?)?))
                    });
                    match found {
                        Some((t, c)) => Change {
                            attrs: vec![("tableId", t.to_string()), ("column", c.to_string())],
                            ..Change::default()
                        },
                        None => {
                            lost = true;
                            Change::default()
                        }
                    }
                }
                _ => Change::default(),
            });
            if lost {
                return Err("a table does not say how its columns are counted".into());
            }
            if let Some(new) = new.map_err(bad)? {
                self.w.book.pkg.write(part, new.into_bytes());
            }
        }

        // ----- the pivot tables and their sources -----
        let made: Vec<(String, String)> = self
            .made
            .iter()
            .map(|(a, b)| (a.clone(), b.clone()))
            .collect();
        for (from, part) in made {
            let table = from.strip_prefix("xl/pivotTables/pivotTable");
            let table = table.and_then(|r| r.strip_suffix(".xml"));
            let table = table.and_then(|r| r.parse::<usize>().ok());
            if table.is_none() && !from.starts_with("xl/pivotCache/pivotCacheDefinition") {
                continue;
            }
            let formats = table.and_then(|t| n.formats.get(t.checked_sub(1)?));
            let text = self.w.book.pkg.read_text(&part)?;
            let mut field = 0;
            let new = patch::map_elements(&text, &mut |at| {
                let id = match (at.depth, at.name) {
                    (0, "pivotTableDefinition") => ("cacheId", renumbered(at.attrs, "cacheId")),
                    (_, "pivotCacheDefinition") if at.depth > 0 => {
                        ("pivotCacheId", renumbered(at.attrs, "pivotCacheId"))
                    }
                    (_, "dataField") => {
                        let id = formats.and_then(|f| f.get(field).copied().flatten());
                        field += 1;
                        ("numFmtId", id.map(|id| id.to_string()))
                    }
                    _ => return Change::default(),
                };
                match id.1 {
                    Some(v) => Change::attr(id.0, v),
                    None => Change::default(),
                }
            });
            if let Some(new) = new.map_err(bad)? {
                self.w.book.pkg.write(&part, new.into_bytes());
            }
        }

        // ----- the workbook -----
        let mut text = opened(self.w.book.pkg.read_text(&own)?).map_err(bad)?;
        if !entries.is_empty() {
            let after = [
                "smartTagPr",
                "smartTagTypes",
                "webPublishing",
                "fileRecoveryPr",
                "webPublishObjects",
                "extLst",
            ];
            text = into_list(&text, "pivotCaches", &entries, &after).map_err(bad)?;
        }
        if !names.is_empty() {
            let after = [
                "calcPr",
                "oleSize",
                "customWorkbookViews",
                "pivotCaches",
                "smartTagPr",
                "smartTagTypes",
                "webPublishing",
                "fileRecoveryPr",
                "webPublishObjects",
                "extLst",
            ];
            text = into_list(&text, "definedNames", &names, &after).map_err(bad)?;
        }
        for list in lists.iter().filter(|l| !l.is_empty()) {
            text = super::graft::join_ext(&text, list).map_err(bad)?;
        }
        self.w.book.pkg.write(&own, text.into_bytes());
        Ok(())
    }
}

/// The numbers the sources of pivot tables have already.
pub(super) fn source_numbers(pkg: &mut Package<'_>, book: &str) -> Result<BTreeSet<u32>, String> {
    let mut used = BTreeSet::from([0]);
    let mut parts = vec![book.to_owned()];
    for r in rels(pkg, book)? {
        let wanted = ["/pivotCacheDefinition", "/slicerCache", "/timelineCache"];
        if !r.external && wanted.iter().any(|k| r.kind.ends_with(k)) && pkg.has(&r.target) {
            parts.push(r.target);
        }
    }
    for part in parts {
        let text = pkg.read_text(&part)?;
        patch::map_elements(&text, &mut |at| {
            used.extend(number(at.attrs, "cacheId").filter(|_| at.name == "pivotCache"));
            used.extend(number(at.attrs, "pivotCacheId"));
            Change::default()
        })
        .map_err(|e| format!("the part {part} cannot be read: {e}"))?;
    }
    Ok(used)
}

/// Puts entries into a list of the workbook, or makes the list in front of
/// what comes after it.
fn into_list(xml: &str, name: &str, entries: &str, after: &[&str]) -> Result<String, XmlError> {
    let t = tops(xml)?;
    if t.find(name).is_some() {
        return join_list(xml, name, entries);
    }
    let next = t.all.iter().find(|x| after.contains(&x.name));
    let at = next.map_or(t.end, |n| n.all.start);
    let new = format!("<{name} xmlns=\"{MAIN}\">{entries}</{name}>");
    Ok(format!("{}{new}{}", &xml[..at], &xml[at..]))
}
