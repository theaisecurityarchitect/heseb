//! Pivot tables and formulas that read each other.
//!
//! A pivot table sums up what formulas give, a formula may read or ask a
//! pivot table, and one pivot table may sum up the cells of another. So they
//! are worked out in rounds: whatever needs nothing unknown comes first, and
//! what reads it is calculated after it. Meanwhile the cells of the pivot
//! tables stand in the plan and in the engine; at the end they are taken out
//! again until it is checked that they have room.

use super::pivot::{Asked, pivot_info};
use super::pivot_fill::Label;
use super::*;
use crate::formula::functions::pivot::PivotInfo;
use crate::formula::value::AreaRef;

/// How many rounds there are at the most.
const ROUNDS: usize = 20;

/// A pivot table that is worked out.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Fill {
    /// Its cells.
    pub cells: Vec<((u32, u32), PlanCell)>,
    /// How many bytes of text it has.
    pub text: u64,
    /// The cells without the filters above it.
    pub body: Range,
    /// Its lines and labels.
    pub shape: Box<PivotShape>,
}

/// A pivot table whose cells stand in the plan.
pub(super) struct Filled {
    sheet: usize,
    fill: Fill,
    /// The cells that stood there before, which hold nothing but a look.
    under: Vec<((u32, u32), PlanCell)>,
}

/// A pivot table over cells of another one that is not worked out.
pub(super) struct Waiting {
    path: String,
    sheet: usize,
    at: CellRef,
    source: ChartRange,
    problems: (Vec<Problem>, usize),
}

impl Waiting {
    /// The cells it may come to fill, as far as anybody knows.
    const fn room(&self) -> (u32, Range) {
        (self.sheet as u32, from(self.at))
    }

    fn info(&self) -> PivotInfo {
        let area = |(sheet, range)| AreaRef { sheet, range };
        PivotInfo {
            room: area(self.room()),
            corner: self.at,
            source: area((self.source.sheet as u32, self.source.range)),
            fields: Vec::new(),
            grouped: Vec::new(),
            calcs: Vec::new(),
            rows: Vec::new(),
            columns: Vec::new(),
            above: Vec::new(),
            values: Vec::new(),
            chosen: Vec::new(),
            all_rows: false,
            all_columns: false,
            waits: true,
        }
    }
}

/// The labels the filters of all pivot tables let through.
type Choices = Vec<Vec<(usize, HashSet<Label>)>>;

/// Everything from a cell on.
const fn from(at: CellRef) -> Range {
    Range {
        r1: at.row,
        c1: at.col,
        r2: MAX_ROWS - 1,
        c2: MAX_COLS - 1,
    }
}

impl Builder<'_> {
    /// Checks all the pivot tables, after the calculation and before
    /// anything is decided by its results. It is done again whenever the
    /// results have changed.
    pub(super) fn plan_pivots(&mut self) {
        let wb = self.wb;
        self.pivots = 0;
        self.pivot_text = 0;
        self.pivot_waits.clear();
        let mut all: Vec<Vec<(usize, PlanPivot)>> = Vec::new();
        let mut asked = Asked::new();
        let mut lacking = Vec::new();
        for s in wb.sheets.iter().flat_map(|s| &s.slicers) {
            // A slicer with more names is refused later.
            for name in s.pivot.0.iter().take(self.limits.pivots) {
                let columns = asked.entry(pivot::name_key(name)).or_default();
                columns.insert((s.column.trim().to_lowercase(), false));
            }
        }
        for t in wb.sheets.iter().flat_map(|s| &s.timelines) {
            for name in t.pivot.0.iter().take(self.limits.pivots) {
                let columns = asked.entry(pivot::name_key(name)).or_default();
                columns.insert((t.column.trim().to_lowercase(), true));
            }
        }
        'sheets: for (si, s) in wb.sheets.iter().enumerate() {
            let mut here = Vec::new();
            for (i, p) in s.pivots.iter().enumerate() {
                let path = format!("/sheets/{si}/pivots/{i}");
                self.pivots += 1;
                if self.pivots > self.limits.pivots {
                    self.err(
                        &path,
                        format!("a workbook has up to {} pivot tables", self.limits.pivots),
                        None,
                    );
                    break 'sheets;
                }
                let number = self.pivots;
                let mark = self.cx.mark();
                if let Some((pivot, missing)) = self.pivot(si, p, &path, number, &asked) {
                    lacking.extend(missing);
                    here.push((i, pivot));
                } else if let Some((at, source)) = self.over_another(si, i) {
                    let problems = self.cx.take_back(mark);
                    self.pivot_waits.push(Waiting {
                        path,
                        sheet: si,
                        at,
                        source,
                        problems,
                    });
                }
            }
            all.push(here);
        }
        all.resize_with(wb.sheets.len(), Vec::new);
        let mut keys: HashSet<String> = HashSet::new();
        for (si, here) in all.iter().enumerate() {
            for (i, p) in here {
                if !keys.insert(pivot::name_key(&p.name)) {
                    self.err(
                        &format!("/sheets/{si}/pivots/{i}/name"),
                        format!("two pivot tables are named \"{}\"", p.name),
                        Some("those without a name are PivotTable1, PivotTable2 and so on".into()),
                    );
                }
            }
        }
        self.planned = Some(all);
        self.pivot_lacks = lacking;
    }

    /// Where a pivot table stands and what it sums up, if cells of another
    /// one that is not worked out yet may be among that.
    fn over_another(&mut self, si: usize, i: usize) -> Option<(CellRef, ChartRange)> {
        let wb = self.wb;
        let place = |p: &crate::model::Pivot| {
            let at = p.at.as_deref();
            at.map_or(Some(CellRef::new(0, 0)), |a| CellRef::parse(a.trim()))
        };
        let p = &wb.sheets[si].pivots[i];
        let at = place(p)?;
        let mark = self.cx.mark();
        let source = self.area(&p.source, si, "", true);
        self.cx.take_back(mark);
        let source = source?;
        let others = wb.sheets[source.sheet].pivots.iter().enumerate();
        let mut others = others.filter(|(k, _)| (source.sheet, *k) != (si, i));
        others
            .any(|(_, o)| place(o).is_some_and(|at| from(at).overlaps(&source.range)))
            .then_some((at, source))
    }

    /// Works out the pivot tables, and calculates what reads them.
    pub(super) fn settle_pivots(&mut self) {
        if self.wb.sheets.iter().all(|s| s.pivots.is_empty()) {
            self.planned = Some(self.wb.sheets.iter().map(|_| Vec::new()).collect());
            return;
        }
        let asks = self.eng.asks_pivots();
        let mut before: Option<Choices> = None;
        let mut first = true;
        for _ in 0..ROUNDS {
            self.pivot_work = 0;
            self.plan_pivots();
            if self.cx.count() > 0 {
                return;
            }
            let all = self.planned.take().unwrap_or_default();
            let changed = self.round(&all, asks, first);
            let choices: Choices = all.iter().flatten().map(|p| p.1.chosen.clone()).collect();
            self.planned = Some(all);
            first = false;
            if !changed && (!asks || before.as_ref() == Some(&choices)) {
                return;
            }
            before = Some(choices);
        }
        // They go round in a circle, or too deep.
        for name in self.pivot_fills.keys().cloned().collect::<Vec<_>>() {
            self.take_out(&name);
        }
        self.eng.pivots = None;
        self.pivot_work = 0;
        self.plan_pivots();
        if self.cx.count() == 0 {
            let rooms: Vec<(u32, Range)> = (self.planned.iter().flatten().enumerate())
                .flat_map(|(si, here)| here.iter().map(move |(_, p)| (si as u32, p.room)))
                .chain(self.pivot_waits.iter().map(Waiting::room))
                .collect();
            self.block(&rooms);
            self.eng.recalculate();
            self.plan_pivots();
        }
    }

    /// Makes unknown what reads these cells, and nothing else. Gives the
    /// formulas that are no longer unknown for that.
    fn block(&mut self, rooms: &[(u32, Range)]) -> Vec<u32> {
        let blocked = match rooms {
            [] => Vec::new(),
            _ => self.eng.readers_of(rooms),
        };
        self.eng.forget(&blocked, "it reads a pivot table");
        let mut freed: Vec<u32> = std::mem::take(&mut self.pivot_readers)
            .into_iter()
            .collect();
        freed.retain(|f| blocked.binary_search(f).is_err());
        freed.sort_unstable();
        self.pivot_readers = blocked.into_iter().collect();
        freed
    }

    /// Works out what can be, and calculates what reads it. Says whether
    /// anything has changed.
    fn round(&mut self, all: &[Vec<(usize, PlanPivot)>], asks: bool, first: bool) -> bool {
        let pivots = || {
            all.iter()
                .enumerate()
                .flat_map(|(si, here)| here.iter().map(move |(_, p)| (si, p)))
        };
        let names: HashSet<String> = pivots().map(|(_, p)| pivot::name_key(&p.name)).collect();
        for name in self.pivot_fills.keys().cloned().collect::<Vec<_>>() {
            if !names.contains(&name) {
                self.take_out(&name);
            }
        }
        // What reads those that are not worked out was calculated with empty
        // cells.
        let open: Vec<(u32, Range)> = pivots()
            .filter(|(_, p)| !self.pivot_fills.contains_key(&pivot::name_key(&p.name)))
            .map(|(si, p)| (si as u32, p.room))
            .chain(self.pivot_waits.iter().map(Waiting::room))
            .collect();
        let mut again = self.block(&open);
        let mut changed: Vec<(u32, Range)> = Vec::new();
        let mut still: Vec<(u32, Range)> = self.pivot_waits.iter().map(Waiting::room).collect();
        for (si, p) in pivots() {
            let name = pivot::name_key(&p.name);
            let old = self.pivot_fills.contains_key(&name);
            // Nothing can have changed for it.
            if old && !asks && !first {
                continue;
            }
            let own = (si as u32, p.room);
            let waits = open.iter().any(|(s, room)| {
                *s as usize == p.source.sheet
                    && (*s, *room) != own
                    && room.overlaps(&p.source.range)
            });
            let fill = match waits || (p.source.sheet == si && p.room.overlaps(&p.source.range)) {
                true => Err(String::new()),
                false => self.fill_pivot(si, p),
            };
            match (fill, old) {
                (Ok(fill), _) => {
                    if self.pivot_fills.get(&name).is_some_and(|f| f.fill == fill) {
                        continue;
                    }
                    self.take_out(&name);
                    if self.eng.is_free(si as u32, &p.room) {
                        self.put_in(si, name, fill);
                        changed.push(own);
                    } else {
                        // It has no room, which is told later.
                        still.push(own);
                    }
                }
                (Err(_), true) => {
                    self.take_out(&name);
                    changed.push(own);
                    still.push(own);
                }
                (Err(_), false) => still.push(own),
            }
        }
        // ----- what they can be asked -----
        let mut infos: Vec<PivotInfo> = Vec::new();
        for (si, p) in pivots() {
            let waits = still
                .iter()
                .any(|(s, room)| *s as usize == p.source.sheet && room.overlaps(&p.source.range));
            infos.push(pivot_info(si, p, waits));
        }
        infos.extend(self.pivot_waits.iter().map(Waiting::info));
        self.eng.pivots = Some(infos);
        if changed.is_empty() && !(asks && first) {
            // Whatever was freed has nothing new to read.
            if !again.is_empty() {
                self.eng.calculate_again(&again, false);
            }
            return false;
        }
        if !changed.is_empty() {
            again.extend(self.eng.readers_of(&changed));
        }
        again.extend(self.block(&still));
        again.sort_unstable();
        again.dedup();
        again.retain(|f| !self.pivot_readers.contains(f));
        self.eng.calculate_again(&again, asks);
        // A pivot table may count what asks it.
        self.report_circles();
        true
    }

    fn put_in(&mut self, si: usize, name: String, fill: Fill) {
        let mut under = Vec::new();
        for ((row, col), cell) in &fill.cells {
            let old = self.sheets[si].cells.insert((*row, *col), cell.clone());
            under.extend(old.map(|c| ((*row, *col), c)));
            if let Some(v) = self.plan_value(si, *row, *col) {
                self.eng.set_value(si as u32, CellRef::new(*row, *col), v);
            }
        }
        self.text = self.text.saturating_add(fill.text);
        let sheet = si;
        self.pivot_fills.insert(name, Filled { sheet, fill, under });
    }

    fn take_out(&mut self, name: &str) {
        if let Some(f) = self.pivot_fills.remove(name) {
            self.text -= f.fill.text;
            for ((row, col), _) in &f.fill.cells {
                self.sheets[f.sheet].cells.remove(&(*row, *col));
                (self.eng).clear_value(f.sheet as u32, CellRef::new(*row, *col));
            }
            for (at, cell) in f.under {
                self.sheets[f.sheet].cells.insert(at, cell);
            }
        }
    }

    /// Says what could not be worked out, and takes the cells of all pivot
    /// tables out of the plan until it is known that they have room.
    pub(super) fn end_pivots(&mut self) {
        for f in self.pivot_fills.values_mut() {
            let cells = &mut self.sheets[f.sheet].cells;
            for (at, _) in &f.fill.cells {
                cells.remove(at);
            }
            for (at, cell) in std::mem::take(&mut f.under) {
                cells.insert(at, cell);
            }
        }
        if self.cx.count() > 0 {
            return;
        }
        let mut readers: Vec<u32> = self.pivot_readers.iter().copied().collect();
        readers.sort_unstable();
        if let Some(first) = readers.first() {
            let p = &self.pending[*first as usize];
            let path = Arc::clone(&p.path);
            let place = format!("{}!{}", quote_sheet(&self.sheets[p.sheet].name), p.cell);
            self.warn(
                &path,
                format!(
                    "{} formula(s) read cells of a pivot table that is not worked out here, such as {place}; Excel calculates them when the file is opened",
                    readers.len()
                ),
                None,
            );
        }
        // No pivot table may sum up what is not known.
        let mut open: Vec<(usize, Range, String)> = Vec::new();
        let mut sources: Vec<(String, ChartRange)> = Vec::new();
        for (si, here) in self.planned.iter().flatten().enumerate() {
            for (i, p) in here {
                let path = format!("/sheets/{si}/pivots/{i}");
                if !self.pivot_fills.contains_key(&pivot::name_key(&p.name)) {
                    open.push((si, p.room, path.clone()));
                }
                sources.push((path, p.source));
            }
        }
        let waits = std::mem::take(&mut self.pivot_waits);
        sources.extend(waits.iter().map(|w| (w.path.clone(), w.source)));
        for (path, source) in sources {
            let hit = open.iter().find(|(s, room, p)| {
                *s == source.sheet && *p != path && room.overlaps(&source.range)
            });
            if let Some((.., other)) = hit {
                let name = other.strip_prefix('/').unwrap_or(other);
                self.err(
                    &format!("{path}/source"),
                    format!("the source takes in cells of the pivot table at {name}, whose numbers are not known here"),
                    Some("name the source of that one".into()),
                );
            }
        }
        // Their own problems come from the empty cells, if there are such.
        if self.cx.count() == 0 {
            for w in waits {
                self.cx.put_back(w.problems);
            }
        }
    }

    /// Puts the numbers of all pivot tables into their cells.
    pub(super) fn fill_pivots(&mut self) {
        if self.cx.count() > 0 {
            return;
        }
        self.pivot_work = 0;
        for si in 0..self.sheets.len() {
            for i in 0..self.sheets[si].pivots.len() {
                let mut p = self.sheets[si].pivots[i].clone();
                let filtered = !p.chosen.is_empty()
                    || !p.slicers.is_empty()
                    || !p.timed.is_empty()
                    || p.own_fields();
                let done = self.pivot_fills.remove(&pivot::name_key(&p.name));
                let fill = match done {
                    Some(f) => Ok(f.fill),
                    None => self.fill_pivot(si, &p).inspect(|fill| {
                        self.text = self.text.saturating_add(fill.text);
                    }),
                };
                match fill {
                    Ok(fill) => {
                        let s = &mut self.sheets[si];
                        s.used_rows = s.used_rows.max(fill.body.r2 + 1);
                        let right = (fill.body.c2 + 1).max(fill.body.c1 + 2);
                        s.used_cols = s.used_cols.max(right);
                        for (at, cell) in fill.cells {
                            if !self.count_cell("") {
                                return;
                            }
                            self.sheets[si].cells.insert(at, cell);
                        }
                        p.body = Some(fill.body);
                        p.shape = Some(fill.shape);
                        self.sheets[si].pivots[i] = p;
                    }
                    Err(why) if filtered => {
                        // The file has to say what the labels are.
                        self.err(
                            &format!("/sheets/{si}/pivots/{i}"),
                            format!("a pivot table with groups, calculated fields, a filter or a slicer has to be worked out here: {why}"),
                            None,
                        );
                        return;
                    }
                    Err(why) => self.warn(
                        &format!("/sheets/{si}/pivots/{i}"),
                        format!("the pivot table is empty until Excel opens the file: {why}"),
                        None,
                    ),
                }
            }
        }
    }
}
