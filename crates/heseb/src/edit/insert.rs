//! Rows put into a sheet, so that a table above them has room to grow, and
//! rows taken out of it.
//!
//! What stands below the table moves down, as when a person inserts whole
//! rows in Excel: rows with their height and looks, merged cells, rules,
//! notes, charts, other tables. Every reference to a moved cell follows, and
//! a range around the new rows takes them in.
//! Where rows are taken out, what stands below them moves up.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};

use super::grow::{Follow, Growth, later_lists, range_text};
use super::patch::{self, Change, Element, cell_again, copy_attrs};
use super::{Body, Key, MAX_NEW_BYTES, MAX_NODES, MAX_WORK, SetOp, Work, shared_formulas};
use crate::addr::{CellRef, MAX_ROWS, Range};
use crate::book::{CellIx, FormulaKind, SheetData, SheetIndex, relationships};
use crate::formula::ast::{Area, AreaKind, ErrKind, Expr, SheetRef};
use crate::formula::parse::parse_stored;
use crate::xml::{attr, local, unescape};

/// The rows put in, for each sheet.
#[derive(Debug, Default)]
pub(super) struct Inserts {
    /// Before which row, and how many, in rising order.
    by_sheet: HashMap<usize, Vec<(u32, u32)>>,
    /// The same with how many in all up to there, for looking up.
    sums: HashMap<usize, Vec<(u32, u32)>>,
    /// The rows taken out, from the first to the last, in rising order and
    /// with others in between.
    gone: HashMap<usize, Vec<(u32, u32)>>,
    /// How many rows these are up to each of them.
    gone_sums: HashMap<usize, Vec<u32>>,
    /// The rows of data of tables that get rows in front of their first one,
    /// by sheet and that row, with the number of new ones. What names all of
    /// them takes in the new ones.
    whole: HashMap<(usize, u32), Vec<(Range, u32)>>,
    /// The new rows of each sheet that take the looks of another one: the
    /// row they stand above, how many, and that other one.
    new: HashMap<usize, Vec<(u32, u32, u32)>>,
    /// Cells that are emptied, because a table keeps a last row.
    blank: HashMap<usize, Vec<Range>>,
    /// The sheets by name in small letters.
    pub sheets: HashMap<String, usize>,
    /// How many formulas have lost all the cells one of their references
    /// named.
    lost: Cell<usize>,
    /// The cells, where they stand now, whose formulas have.
    pub broken: RefCell<Vec<Key>>,
}

/// What is told of references that cannot follow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Lost {
    /// One that means other cells for every cell.
    Loose,
    /// One over several sheets.
    Wide,
}

impl Inserts {
    /// Whether a sheet gets or loses rows.
    pub(super) fn on(&self, sheet: usize) -> bool {
        self.by_sheet.contains_key(&sheet)
            || self.gone.contains_key(&sheet)
            || self.blank.contains_key(&sheet)
    }

    /// Whether nothing is put in or taken out.
    fn is_empty(&self) -> bool {
        self.by_sheet.is_empty() && self.gone.is_empty() && self.blank.is_empty()
    }

    /// The rows put in before a row and those between it and the one above.
    fn put_in(&self, sheet: usize, row: u32) -> u32 {
        let list = self.sums.get(&sheet).map_or(&[][..], Vec::as_slice);
        match list.partition_point(|(at, _)| *at <= row) {
            0 => 0,
            n => list[n - 1].1,
        }
    }

    /// The rows taken out above a row.
    fn taken(&self, sheet: usize, row: u32) -> u32 {
        let list = self.gone.get(&sheet).map_or(&[][..], Vec::as_slice);
        match list.partition_point(|g| g.0 < row) {
            0 => 0,
            n => self.gone_sums[&sheet][n - 1] - (list[n - 1].1 + 1).saturating_sub(row),
        }
    }

    /// The first of some new rows, where it stands afterwards.
    pub(super) fn first_new(&self, n: &super::rows::NewRows) -> u32 {
        self.start_of(n.sheet, n.at, n.by)
    }

    fn start_of(&self, sheet: usize, at: u32, by: u32) -> u32 {
        at.saturating_add(self.put_in(sheet, at)) - self.taken(sheet, at) - by
    }

    /// Whether a cell is emptied.
    fn is_blank(&self, sheet: usize, row: u32, col: u32) -> bool {
        let at = CellRef::new(row, col);
        let list = self.blank.get(&sheet);
        list.is_some_and(|l| l.iter().any(|r| r.contains(at)))
    }

    /// The rows that are taken out together with this one.
    pub(super) fn gone(&self, sheet: usize, row: u32) -> Option<(u32, u32)> {
        let list = self.gone.get(&sheet)?;
        let i = list.partition_point(|g| g.1 < row);
        list.get(i).copied().filter(|g| g.0 <= row)
    }

    /// Where a row of a sheet stands afterwards; for one that is taken out,
    /// where the next one does that stays.
    pub(super) fn row(&self, sheet: usize, row: u32) -> u32 {
        let new = row.saturating_add(self.put_in(sheet, row));
        if self.gone.is_empty() {
            return new;
        }
        match self.gone(sheet, row) {
            Some((_, last)) => {
                let next = last + 1;
                next.saturating_add(self.put_in(sheet, next)) - self.taken(sheet, next)
            }
            None => new - self.taken(sheet, row),
        }
    }

    /// Makes it ready for looking up, once all rows are known.
    fn add_up(&mut self) {
        self.sums.clone_from(&self.by_sheet);
        for list in self.sums.values_mut() {
            let mut all = 0u32;
            for (_, by) in list {
                all = all.saturating_add(*by);
                *by = all;
            }
        }
        for (si, list) in &self.gone {
            let mut all = 0u32;
            let sums = list.iter().map(|(a, b)| {
                all += b - a + 1;
                all
            });
            self.gone_sums.insert(*si, sums.collect());
        }
        for list in self.new.values_mut() {
            list.sort_unstable();
        }
    }

    /// The row that stands in this one afterwards, or the last one above it.
    pub(super) fn before(&self, sheet: usize, row: u32) -> u32 {
        let (mut low, mut high) = (0, row);
        while low < high {
            let mid = low + (high - low).div_ceil(2);
            if self.row(sheet, mid) <= row {
                low = mid;
            } else {
                high = mid - 1;
            }
        }
        low
    }

    /// Where a cell stands afterwards.
    pub(super) fn key(&self, k: Key) -> Key {
        (k.0, self.row(k.0, k.1), k.2)
    }

    /// A range afterwards. `None` if nothing of it is left.
    fn range(&self, sheet: usize, r: Range) -> Option<Range> {
        let first = self.gone(sheet, r.r1).map_or(r.r1, |g| g.1 + 1);
        let last = match self.gone(sheet, r.r2) {
            Some(g) => g.0.checked_sub(1)?,
            None => r.r2,
        };
        if first > last {
            return None;
        }
        let mut r1 = self.row(sheet, first);
        let whole = self.whole.get(&(sheet, r.r1));
        let whole = whole.and_then(|l| {
            l.iter()
                .find(|(w, _)| w.r2 <= r.r2 && w.c1 <= r.c2 && w.c2 >= r.c1)
        });
        if let Some((_, by)) = whole {
            r1 = self.start_of(sheet, r.r1, *by);
        }
        Some(Range {
            r1: r1.min(MAX_ROWS - 1),
            r2: self.row(sheet, last).min(MAX_ROWS - 1),
            ..r
        })
    }

    /// Whether rows are put in between the first and the last of these.
    fn within(&self, sheet: usize, r1: u32, r2: u32) -> bool {
        self.put_in(sheet, r2) != self.put_in(sheet, r1)
            || !self.gone.is_empty()
                && self.taken(sheet, r2.saturating_add(1)) != self.taken(sheet, r1)
    }

    /// A cell or a range to look at, if it changes. One that is gone gives
    /// way to the next one that stays.
    fn near(&self, sheet: usize, list: &str) -> Option<String> {
        let new = self.list(sheet, list)?;
        if !new.is_empty() {
            return Some(new);
        }
        let r = list.split_ascii_whitespace().find_map(Range::parse)?;
        let row = self.row(sheet, r.r1).min(MAX_ROWS - 1);
        Some(CellRef::new(row, r.c1).to_string())
    }

    /// Whether a list of ranges names something, and nothing of it is left.
    fn all_gone(&self, sheet: usize, list: &str) -> bool {
        !list.trim().is_empty() && self.list(sheet, list).is_some_and(|l| l.is_empty())
    }

    /// Where a link goes afterwards. One to rows that are taken out goes to
    /// the next one that stays.
    fn place(&self, text: &str, home: usize, follow: &Follow<'_>) -> Option<String> {
        let before = self.lost.get();
        let new = follow.target(text, Some(home));
        if self.lost.replace(before) == before {
            return new;
        }
        let mut e = parse_stored(text).ok()?;
        e.walk_mut(&mut |e| {
            if let Expr::Ref(r) = e {
                if let Some(s) = self.sheet_of(r.sheet.as_ref(), Some(home)) {
                    let a = &mut r.area.range;
                    a.r1 = self.row(s, a.r1).min(MAX_ROWS - 1);
                    a.r2 = self.row(s, a.r2).clamp(a.r1, MAX_ROWS - 1);
                }
            }
        });
        Some(super::grow::printed(&e))
    }

    /// How many references have lost their cells since this was asked last.
    pub(super) fn take_lost(&self) -> usize {
        self.lost.take()
    }

    /// A list of ranges, if it changes. It is empty if nothing of it is left.
    fn list(&self, sheet: usize, list: &str) -> Option<String> {
        let new: Vec<String> = list
            .split_ascii_whitespace()
            .filter_map(|w| match Range::parse(w) {
                Some(r) => match self.range(sheet, r)? {
                    to if to != r => Some(range_text(to)),
                    _ => Some(w.to_owned()),
                },
                None => Some(w.to_owned()),
            })
            .collect();
        let new = new.join(" ");
        (new != list.trim()).then_some(new)
    }

    fn sheet_of(&self, sheet: Option<&SheetRef>, home: Option<usize>) -> Option<usize> {
        match sheet {
            None => home,
            Some(SheetRef::One(s)) => self.sheets.get(&s.to_lowercase()).copied(),
            Some(SheetRef::Span(..)) => None,
        }
    }

    /// Whether a reference from a row to another one means other cells in
    /// some of the rows it is used in, though all of them move. `first` and
    /// `last` are those rows, `at` is what the first one names.
    fn breaks(&self, sheet: usize, first: u32, last: u32, at: u32) -> bool {
        let far = (i64::from(at) + i64::from(last) - i64::from(first)).max(0);
        let far = far.min(i64::from(MAX_ROWS) - 1) as u32;
        // What names its own row goes along with it.
        at != first && (self.within(sheet, first, last) || self.within(sheet, at, far))
    }

    /// A formula afterwards. `None` if it stays the same. `height` is over
    /// how many rows it is used, from the one it is written for; that one is
    /// `first`, if it is known.
    pub(super) fn expr(
        &self,
        e: &Expr,
        home: Option<usize>,
        height: u32,
        first: Option<u32>,
        lost: &dyn Fn(Lost),
    ) -> Option<Expr> {
        let new = |sheet: Option<&SheetRef>, a: &Area| -> Option<Option<Range>> {
            if a.kind == AreaKind::Cols {
                return None;
            }
            if let Some(SheetRef::Span(x, y)) = sheet {
                let by_name = |s: &String| self.sheets.get(&s.to_lowercase()).copied();
                let (x, y) = (by_name(x)?, by_name(y)?);
                if (x.min(y)..=x.max(y)).any(|s| self.range(s, a.range) != Some(a.range)) {
                    lost(Lost::Wide);
                }
                return None;
            }
            let sheet = self.sheet_of(sheet, home)?;
            let r = a.range;
            let end = |row: u32, fixed: bool| {
                let over = |s: usize, from: u32| {
                    let far = from.saturating_add(height - 1).min(MAX_ROWS - 1);
                    self.within(s, from, far)
                };
                if fixed || height == 1 {
                    return false;
                }
                match (first, home) {
                    (Some(first), Some(home)) if home == sheet => {
                        let last = first.saturating_add(height - 1).min(MAX_ROWS - 1);
                        self.breaks(sheet, first, last, row)
                    }
                    (Some(first), Some(home)) => over(sheet, row) || over(home, first),
                    _ => over(sheet, row),
                }
            };
            if end(r.r1, a.abs[1]) || (a.kind != AreaKind::Cell && end(r.r2, a.abs[3])) {
                lost(Lost::Loose);
            }
            let to = self.range(sheet, r);
            (to != Some(r)).then_some(to)
        };
        let mut any = false;
        e.walk(|e| {
            if let Expr::Ref(r) = e {
                any |= new(r.sheet.as_ref(), &r.area).is_some();
            }
        });
        if !any {
            return None;
        }
        let silent = |sheet: Option<&SheetRef>, a: &Area| {
            let sheet = self.sheet_of(sheet, home)?;
            (a.kind != AreaKind::Cols).then(|| self.range(sheet, a.range))
        };
        let mut out = e.clone();
        out.walk_mut(&mut |e| {
            if let Expr::Ref(r) = e {
                match silent(r.sheet.as_ref(), &r.area) {
                    Some(Some(to)) => r.area.range = to,
                    // In a rule for several rows it means another cell in
                    // each of them. It stays as far from its row as it was.
                    Some(None) if height > 1 && r.area.kind == AreaKind::Cell && !r.area.abs[1] => {
                        if let (Some(f), Some(s)) = (first, home) {
                            let a = &mut r.area.range;
                            let row = i64::from(self.row(s, f)) + i64::from(a.r1) - i64::from(f);
                            a.r1 = row.clamp(0, i64::from(MAX_ROWS) - 1) as u32;
                            a.r2 = a.r1;
                        }
                    }
                    Some(None) => {
                        self.lost.set(self.lost.get() + 1);
                        *e = Expr::Error(ErrKind::Ref);
                    }
                    None => {}
                }
            }
        });
        Some(out)
    }

    /// Whether a formula may give something else though all the cells it
    /// names hold what they held: it names more of them, or it asks where
    /// they stand.
    fn stirs(&self, e: &Expr, home: Option<usize>, names: bool) -> bool {
        let mut out = false;
        e.walk(|e| match e {
            Expr::Ref(r) => {
                if let Some(s) = self.sheet_of(r.sheet.as_ref(), home) {
                    // In whole columns everything has another place.
                    let a = r.area.range;
                    out |= match r.area.kind {
                        AreaKind::Cols => self.on(s),
                        _ => {
                            self.within(s, a.r1, a.r2)
                                || self.range(s, a).is_none_or(|n| n.rows() != a.rows())
                                || (self.blank.get(&s))
                                    .is_some_and(|l| l.iter().any(|b| b.overlaps(&a)))
                        }
                    };
                }
            }
            Expr::Name(_) => out |= names,
            // Its rows are fewer, or one of them is empty now.
            Expr::Table(_) => out |= !self.gone.is_empty() || !self.blank.is_empty(),
            Expr::Call(name, _) => {
                out |= matches!(
                    name.to_ascii_uppercase().as_str(),
                    "ROW" | "CELL" | "INDIRECT" | "OFFSET" | "ADDRESS" | "FORMULATEXT"
                );
            }
            _ => {}
        });
        out
    }

    /// An instruction, whose places are those of the file as it was handed
    /// in.
    pub(super) fn adopt(&self, mut op: SetOp, home: usize) -> SetOp {
        if let Body::Formula(e) = &op.body {
            if let Some(new) = self.expr(e, Some(home), 1, None, &|_| {}) {
                op.body = Body::Formula(std::sync::Arc::new(new));
            }
        }
        op
    }
}

/// How the thing that is read goes along with the cells under it.
#[derive(Default)]
struct Anchor {
    /// It stays where it is.
    stays: bool,
    /// It keeps its size.
    keeps: bool,
    /// Its first row as it was, and as it is.
    first: (u32, u32),
    /// For each thing whether it ends at the upper edge of its last row.
    edges: std::vec::IntoIter<bool>,
}

impl Anchor {
    fn new(xml: &str) -> Result<Self, crate::xml::XmlError> {
        let mut edges = Vec::new();
        if xml.contains("rowOff>") {
            patch::map_elements(xml, &mut |at| {
                if at.name == "sheetData" {
                    return Change::skip();
                }
                if at.name == "rowOff" && at.parent == "to" {
                    edges.push(at.text.is_none_or(|t| t.trim() == "0"));
                }
                Change::default()
            })?;
        }
        Ok(Self {
            edges: edges.into_iter(),
            ..Self::default()
        })
    }

    fn element(&mut self, at: &Element<'_>, ins: &Inserts, sheet: usize) -> Change {
        let on = |k: &str| attr(at.attrs, k).is_some_and(|v| v == "1" || v == "true");
        match at.name {
            "twoCellAnchor" | "oneCellAnchor" | "absoluteAnchor" => {
                let kind = attr(at.attrs, "editAs");
                self.stays = kind.as_deref() == Some("absolute");
                self.keeps = kind.as_deref() == Some("oneCell");
            }
            "anchor" => {
                self.stays = !on("moveWithCells") && !on("sizeWithCells");
                self.keeps = !on("sizeWithCells");
            }
            "row" if matches!(at.parent, "from" | "to") => {
                let to = at.parent == "to";
                let edge = to && self.edges.next().unwrap_or(false);
                let old = at.text.and_then(|t| t.trim().parse::<u32>().ok());
                let Some(old) = old.filter(|o| *o < MAX_ROWS && !self.stays) else {
                    return Change::default();
                };
                let new = match (to, old) {
                    (false, _) => {
                        let new = ins.row(sheet, old);
                        self.first = (old, new);
                        new
                    }
                    // What stood in rows that are gone keeps its size.
                    (true, _)
                        if self.keeps
                            || ins
                                .gone(sheet, old)
                                .is_some_and(|g| g.0 <= self.first.0 && old > self.first.0) =>
                    {
                        self.first.1 + old.saturating_sub(self.first.0)
                    }
                    (true, 1..) if edge && ins.gone(sheet, old - 1).is_none() => {
                        ins.row(sheet, old - 1) + 1
                    }
                    (true, _) => ins.row(sheet, old),
                };
                let new = new.min(MAX_ROWS - 1);
                return Change::text((new != old).then(|| new.to_string()));
            }
            _ => {}
        }
        Change::default()
    }
}

/// The boxes of notes and fields on a sheet, in the old form.
fn moved_boxes(
    xml: &str,
    ins: &Inserts,
    sheet: usize,
) -> Result<Option<String>, crate::xml::XmlError> {
    // The cell a note belongs to is named after its box.
    let mut rows: Vec<Option<u32>> = Vec::new();
    let mut shapes: Vec<(usize, usize)> = Vec::new();
    patch::map_elements(xml, &mut |at| {
        if at.name == "shape" {
            shapes.push((rows.len(), 0));
        } else if at.name == "ClientData" {
            rows.push(None);
            if let Some(s) = shapes.last_mut().filter(|_| at.path.contains(&"shape")) {
                s.1 += 1;
            }
        } else if at.name == "Row" && at.parent == "ClientData" {
            if let Some(r) = rows.last_mut() {
                *r = at.text.and_then(|t| t.trim().parse().ok());
            }
        }
        Change::default()
    })?;
    let gone: Vec<(bool, usize)> = shapes
        .into_iter()
        .map(|(i, n)| {
            let mut mine = rows[i..i + n].iter().flatten();
            (mine.any(|r| ins.gone(sheet, *r).is_some()), n)
        })
        .collect();
    let mut gone = gone.into_iter();
    let mut rows = rows.into_iter();
    let mut row = None;
    patch::map_elements(xml, &mut |at| match at.name {
        "shape" => match gone.next() {
            Some((true, n)) => {
                rows.by_ref().take(n).for_each(drop);
                Change::gone()
            }
            _ => Change::default(),
        },
        "ClientData" => {
            row = rows.next().flatten();
            Change::default()
        }
        "Row" if at.parent == "ClientData" => Change::text(
            row.filter(|r| ins.row(sheet, *r) != *r)
                .map(|r| ins.row(sheet, r).to_string()),
        ),
        "Anchor" if at.parent == "ClientData" => Change::text(at.text.and_then(|t| {
            let mut n: Vec<i64> = t
                .split(',')
                .map(|w| {
                    w.trim()
                        .parse()
                        .ok()
                        .filter(|n: &i64| n.unsigned_abs() < 1 << 40)
                })
                .collect::<Option<_>>()?;
            let first = u32::try_from(*n.get(2)?).ok()?;
            let of = row.unwrap_or(first);
            let by = i64::from(ins.row(sheet, of)) - i64::from(of);
            let by = by.max(-i64::from(first));
            *n.get_mut(2)? += by;
            *n.get_mut(6)? += by;
            let n: Vec<String> = n.iter().map(i64::to_string).collect();
            (by != 0).then(|| n.join(", "))
        })),
        _ => Change::default(),
    })
}

/// A sheet and what moved on it.
struct Moved {
    /// Its new text. `None` if it stays the same.
    text: Option<String>,
    /// The cells, where they stand now, whose formulas may give something
    /// else.
    stirred: Vec<(u32, u32)>,
}

/// The rows and cells of a sheet afterwards.
fn moved_cells(
    follow: &Follow<'_>,
    ins: &Inserts,
    sheet: &SheetIndex,
    si: usize,
    names: bool,
) -> Result<Moved, String> {
    let on = ins.on(si);
    let masters = shared_formulas(sheet);
    let lost = |l: Lost| follow.lost(l);
    let group = |c: &CellIx| match c.formula.as_ref().map(|f| &f.kind) {
        Some(FormulaKind::SharedMaster { group, .. } | FormulaKind::SharedUse { group }) => {
            Some(*group)
        }
        _ => None,
    };
    // Only formulas that name another sheet change elsewhere.
    let mut near: HashSet<u32> = HashSet::new();
    if !on {
        for c in &sheet.cells {
            if let Some(f) = &c.formula {
                if let FormulaKind::SharedMaster { group, .. } = f.kind {
                    if !f.text.contains('!') {
                        near.insert(group);
                    }
                }
            }
        }
    }
    let read = |c: &CellIx| -> Result<Option<Expr>, String> {
        let e = super::grow::formula_of(c, &masters);
        let mut n = 1u64;
        if let Some(e) = &e {
            e.walk(|_| n += 1);
        }
        follow.nodes.set(follow.nodes.get() + n);
        if follow.nodes.get() > 4 * MAX_NODES || !follow.spend(n) {
            return Err("its formulas are too long to put rows in".into());
        }
        Ok(e)
    };
    let mut stirred = Vec::new();
    let mut new: BTreeMap<(u32, u32), Expr> = BTreeMap::new();
    // Cells share a formula only as long as it is the same for all.
    let mut apart: HashSet<u32> = HashSet::new();
    for c in sheet.cells.iter().filter(|c| c.formula.is_some()) {
        let group = group(c);
        let Some(f) = &c.formula else { continue };
        if ins.gone(si, c.row).is_some() {
            apart.extend(group);
            continue;
        }
        let to = ins.row(si, c.row);
        let own = !matches!(f.kind, FormulaKind::DataTable { .. });
        let same = !on
            && match group {
                Some(g) => near.contains(&g),
                None => !f.text.contains('!'),
            };
        if !own || (same && !names) {
            continue;
        }
        let Some(e) = read(c)? else {
            if group.is_some() && on {
                return Err("cells share a formula Heseb cannot read".into());
            }
            follow.unread();
            continue;
        };
        if ins.stirs(&e, Some(si), names) {
            stirred.push((to, c.col));
        }
        let before = ins.lost.get();
        let moved = ins.expr(&e, Some(si), 1, None, &lost);
        if ins.lost.replace(before) > before {
            ins.broken.borrow_mut().push((si, to, c.col));
        }
        if let Some(g) = group {
            if moved.is_some() || to != c.row {
                apart.insert(g);
            }
        }
        if let Some(e) = moved {
            new.insert((c.row, c.col), e);
        }
    }
    let SheetData::Open(start, end) = sheet.data else {
        return Ok(Moved {
            text: None,
            stirred,
        });
    };
    let text = sheet.text.as_str();
    let mut out = String::with_capacity(text.len() + 64);
    let mut pos = start as usize;
    let mut changed = false;
    // The head, with the size of the sheet.
    match sheet.dimension.filter(|d| d.1 <= start) {
        Some((a, b)) => {
            let old = unescape(&text[a as usize..b as usize]).into_owned();
            out.push_str(&text[..a as usize]);
            out.push_str(&ins.near(si, &old).unwrap_or(old));
            out.push_str(&text[b as usize..pos]);
        }
        None => out.push_str(&text[..pos]),
    }
    let mut bytes = 0usize;
    let mut fresh = ins.new.get(&si).map_or(&[][..], Vec::as_slice);
    for row in &sheet.rows {
        let to = ins.row(si, row.row);
        out.push_str(&text[pos..row.span.0 as usize]);
        pos = row.span.1 as usize;
        while let Some((n, rest)) = fresh.split_first().filter(|f| f.0.0 <= row.row) {
            fresh = rest;
            new_rows(ins, sheet, si, *n, &mut out)?;
        }
        if ins.gone(si, row.row).is_some() {
            continue;
        }
        let cells = &sheet.cells[row.cells.0 as usize..row.cells.1 as usize];
        let mut made: Vec<(&CellIx, String)> = Vec::new();
        for c in cells {
            let data_table = matches!(
                c.formula.as_ref().map(|f| &f.kind),
                Some(FormulaKind::DataTable { .. })
            );
            let e = match group(c) {
                Some(g) if apart.contains(&g) => match new.remove(&(c.row, c.col)) {
                    Some(e) => Some(e),
                    None => Some(read(c)?.ok_or("cells share a formula Heseb cannot read")?),
                },
                _ => new.remove(&(c.row, c.col)),
            };
            let blank = on && c.formula.is_none() && ins.is_blank(si, c.row, c.col);
            if to == row.row && e.is_none() && !(on && data_table) && !blank {
                continue;
            }
            let at = CellRef::new(to.min(MAX_ROWS - 1), c.col);
            if blank {
                let look = c.style.map_or_else(String::new, |s| format!(" s=\"{s}\""));
                made.push((c, format!("<{}c r=\"{at}\"{look}/>", sheet.prefix)));
                continue;
            }
            let e = e.map(|e| super::grow::printed(&e));
            let mut xml = cell_again(sheet, c, at, e.as_deref());
            let array = matches!(
                c.formula.as_ref().map(|f| &f.kind),
                Some(FormulaKind::Array { range: Some(r) }) if r.area() > 1
            );
            if array || data_table {
                let moved = patch::map_elements(&xml, &mut |at| {
                    let mut ch = Change::default();
                    if at.name == "f" {
                        for k in ["ref", "r1", "r2"] {
                            let v = attr(at.attrs, k).and_then(|v| ins.list(si, &v));
                            ch.attrs.extend(v.map(|v| (k, v)));
                        }
                    }
                    ch
                });
                if let Some(x) = moved.map_err(|e| e.to_string())? {
                    xml = x;
                }
            }
            bytes += xml.len();
            if bytes > MAX_NEW_BYTES + text.len() {
                return Err("its formulas are too long to put rows in".into());
            }
            made.push((c, xml));
        }
        if to == row.row && made.is_empty() {
            out.push_str(sheet.slice(row.span));
            continue;
        }
        changed = true;
        if to >= MAX_ROWS {
            // It holds nothing; that was made sure of before.
            continue;
        }
        out.push_str(sheet.slice((row.span.0, row.attrs.0)));
        if to == row.row {
            out.push_str(sheet.slice(row.attrs));
        } else {
            out.push_str(&format!(" r=\"{}\"", to + 1));
            copy_attrs(&mut out, sheet.slice(row.attrs), &["r"]);
        }
        let mut from = row.attrs.1;
        for (c, xml) in &made {
            out.push_str(sheet.slice((from, c.span.0)));
            out.push_str(xml);
            from = c.span.1;
        }
        out.push_str(sheet.slice((from, row.span.1)));
    }
    out.push_str(&text[pos..end as usize]);
    for n in fresh {
        new_rows(ins, sheet, si, *n, &mut out)?;
    }
    out.push_str(&text[end as usize..]);
    Ok(Moved {
        text: (changed || on).then_some(out),
        stirred,
    })
}

/// New rows with the looks and the height of another one.
fn new_rows(
    ins: &Inserts,
    sheet: &SheetIndex,
    si: usize,
    (at, by, like): (u32, u32, u32),
    out: &mut String,
) -> Result<(), String> {
    let row = Range {
        r1: like,
        r2: like,
        c1: 0,
        c2: crate::addr::MAX_COLS - 1,
    };
    let Some(row) = sheet.rows_in(row).first() else {
        return Ok(());
    };
    let p = sheet.prefix.as_str();
    let mut attrs = String::new();
    copy_attrs(
        &mut attrs,
        sheet.slice(row.attrs),
        &["r", "spans", "hidden", "collapsed"],
    );
    let cells = &sheet.cells[row.cells.0 as usize..row.cells.1 as usize];
    let first = ins.start_of(si, at, by);
    for to in first..first + by {
        out.push_str(&format!("<{p}row r=\"{}\"{attrs}>", to + 1));
        for c in cells {
            if let Some(s) = c.style {
                let at = CellRef::new(to, c.col);
                out.push_str(&format!("<{p}c r=\"{at}\" s=\"{s}\"/>"));
            }
        }
        out.push_str(&format!("</{p}row>"));
        if out.len() > sheet.text.len() + 2 * MAX_NEW_BYTES {
            return Err("the new rows are too long".into());
        }
    }
    Ok(())
}

/// The first row of the cells of a list, for which its formulas are
/// written, and how many rows they span.
fn height(list: &str) -> (Option<u32>, u32) {
    let mut first: Option<u32> = None;
    let mut last = 0;
    for r in list.split_ascii_whitespace().filter_map(Range::parse) {
        first = Some(first.map_or(r.r1, |f| f.min(r.r1)));
        last = last.max(r.r2);
    }
    (first, first.map_or(1, |f| last.saturating_sub(f) + 1))
}

/// What a sheet says besides its cells, afterwards.
fn moved_rules(
    follow: &Follow<'_>,
    ins: &Inserts,
    xml: &str,
    si: usize,
) -> Result<Option<String>, crate::xml::XmlError> {
    let on = ins.on(si);
    let mut later = later_lists(xml)?.into_iter();
    let mut anchor = Anchor::new(xml)?;
    let loses = ins.gone.contains_key(&si);
    // The cells of each small chart in a cell, which says so at its end.
    let mut sparks: Vec<bool> = Vec::new();
    if loses && xml.contains("sparkline>") {
        patch::map_elements(xml, &mut |at| {
            if at.name == "sheetData" {
                return Change::skip();
            }
            if at.name == "sparkline" {
                sparks.push(false);
            } else if at.name == "sqref" && at.parent == "sparkline" {
                let gone = at.text.is_some_and(|t| ins.all_gone(si, &unescape(t)));
                if let Some(s) = sparks.last_mut() {
                    *s = gone;
                }
            }
            Change::default()
        })?;
    }
    let mut sparks = sparks.into_iter();
    let mut breaks: HashSet<String> = HashSet::new();
    follow.height.set(1);
    let list = |at: &Element<'_>, k: &'static str| -> Option<(&'static str, String)> {
        let v = attr(at.attrs, k).filter(|_| on)?;
        Some((k, ins.list(si, &v)?))
    };
    let near = |at: &Element<'_>, k: &'static str| -> Option<(&'static str, String)> {
        let v = attr(at.attrs, k).filter(|_| on)?;
        Some((k, ins.near(si, &v)?))
    };
    let gone = |at: &Element<'_>, k: &str| {
        loses && attr(at.attrs, k).is_some_and(|v| ins.all_gone(si, &v))
    };
    // Rules are written for their first row. If that is taken out, the next
    // one that stays takes its place.
    let down = Cell::new(0u32);
    // New rows in front of that one belong to the rule as well.
    let up = Cell::new(0u32);
    let shifted = |text: &str, by: i64| {
        let body = text.trim();
        let e = parse_stored(body.strip_prefix('=').unwrap_or(body)).ok()?;
        Some(super::grow::printed(&crate::build::shift(&e, by, 0)?))
    };
    let formula = |text: &str| {
        let spot = |_: &Growth, _: usize, _: &Area| super::grow::Spot::FREE;
        let own = Some(i64::from(down.get()))
            .filter(|d| *d > 0)
            .and_then(|d| shifted(text, d));
        let new = follow.text(own.as_deref().unwrap_or(text), Some(si), false, &spot);
        let new = new.or(own);
        match i64::from(up.get()) {
            0 => new,
            up => shifted(new.as_deref().unwrap_or(text), -up).or(new),
        }
    };
    let mut wider = false;
    let out = patch::map_elements(xml, &mut |at| {
        let mut c = Change::default();
        match at.name {
            "sheetData" => return Change::skip(),
            "conditionalFormatting"
            | "dataValidation"
            | "protectedRange"
            | "ignoredError"
            | "scenario" => {
                if matches!(at.name, "conditionalFormatting" | "dataValidation") {
                    let own = attr(at.attrs, "sqref").map(std::borrow::Cow::into_owned);
                    let cells = own.or(later.next().flatten()).unwrap_or_default();
                    if loses && ins.all_gone(si, &cells) {
                        return Change::gone();
                    }
                    let (mut first, mut tall) = height(&cells);
                    down.set(0);
                    if let Some((f, (_, end))) = first.and_then(|f| Some((f, ins.gone(si, f)?))) {
                        let next = (cells.split_ascii_whitespace().filter_map(Range::parse))
                            .filter_map(|r| {
                                let row = ins.gone(si, r.r1).map_or(r.r1, |g| g.1 + 1);
                                (row <= r.r2).then_some(row)
                            })
                            .min()
                            .unwrap_or(end + 1);
                        down.set(next - f);
                        first = Some(next);
                        tall = tall.saturating_sub(next - f).max(1);
                    }
                    follow.first.set(first);
                    follow.height.set(tall);
                    let new = ins.list(si, &cells).filter(|_| on);
                    let top = height(new.as_deref().unwrap_or(&cells)).0;
                    up.set(match (first, top) {
                        (Some(f), Some(top)) if on => ins.row(si, f).saturating_sub(top),
                        _ => 0,
                    });
                    wider = new
                        .is_some_and(|n| super::grow::cells_of(&n) > super::grow::cells_of(&cells));
                }
                if gone(at, "sqref") {
                    return Change::gone();
                }
                c.attrs.extend(list(at, "sqref"));
            }
            "sparkline" if sparks.next().unwrap_or(false) => return Change::gone(),
            "sparklineGroup" => {
                wider = false;
                down.set(0);
                up.set(0);
                follow.height.set(1);
            }
            "sheetView" | "pane" | "customSheetView" => c.attrs.extend(near(at, "topLeftCell")),
            "selection" => {
                c.attrs.extend(near(at, "activeCell"));
                c.attrs.extend(near(at, "sqref"));
            }
            "mergeCell" | "autoFilter" | "sortState" | "sortCondition" => {
                let new = list(at, "ref");
                // One cell alone is not merged.
                let single =
                    at.name == "mergeCell" && new.as_ref().is_some_and(|(_, v)| !v.contains(':'));
                if single || gone(at, "ref") {
                    return Change::gone();
                }
                c.attrs.extend(new);
            }
            "dataRef" => {
                let sheet = attr(at.attrs, "sheet")
                    .and_then(|s| ins.sheets.get(&s.to_lowercase()).copied())
                    .filter(|_| !at.attrs.contains(":id="));
                let v = attr(at.attrs, "ref");
                if let (Some(s), Some(v)) = (sheet, v) {
                    c.attrs.extend(ins.list(s, &v).map(|v| ("ref", v)));
                }
            }
            "cellWatch" | "inputCells" => {
                if gone(at, "r") {
                    return Change::gone();
                }
                c.attrs.extend(list(at, "r"));
            }
            "hyperlink" => {
                if gone(at, "ref") {
                    return Change::gone();
                }
                c.attrs.extend(list(at, "ref"));
                let to = attr(at.attrs, "location").and_then(|l| ins.place(&l, si, follow));
                c.attrs.extend(to.map(|v| ("location", v)));
            }
            "brk" if on && at.parent == "rowBreaks" => {
                // The break stands above the row with this index.
                let id = attr(at.attrs, "id").and_then(|v| v.trim().parse::<u32>().ok());
                let Some(id) = id else { return c };
                let new = ins.row(si, id);
                if new == 0 || loses && !breaks.insert(new.to_string()) {
                    return Change::gone();
                }
                if new != id {
                    c.attrs.push(("id", new.to_string()));
                }
            }
            "controlPr" => {
                for k in ["linkedCell", "listFillRange"] {
                    let v = attr(at.attrs, k).and_then(|l| follow.target(&l, Some(si)));
                    c.attrs.extend(v.map(|v| (k, v)));
                }
            }
            "cfvo" => {
                let scale = attr(at.attrs, "type").is_some_and(|t| !matches!(&*t, "min" | "max"));
                let v = attr(at.attrs, "val").filter(|v| scale && wider && !v.trim().is_empty());
                if let Some(v) = v {
                    follow.wider.borrow_mut().insert((si, v.into_owned()));
                }
                let v = attr(at.attrs, "val").and_then(|v| formula(&v));
                c.attrs.extend(v.map(|v| ("val", v)));
            }
            "sqref" if on => {
                c.text = at.text.and_then(|t| ins.list(si, &unescape(t)));
            }
            "formula" | "formula1" | "formula2" | "f" => {
                if let Some(t) = at.text.filter(|_| wider) {
                    let t = unescape(t).into_owned();
                    follow.wider.borrow_mut().insert((si, t));
                }
                c.text = at.text.and_then(|t| formula(&unescape(t)));
            }
            _ if on => return anchor.element(at, ins, si),
            _ => {}
        }
        c
    });
    follow.height.set(1);
    follow.first.set(None);
    match out {
        Ok(Some(xml)) if loses => {
            let xml = super::shape::without_hollow(xml, &LISTS)?;
            let xml = recounted(&xml)?.unwrap_or(xml);
            Ok(Some(xml))
        }
        out => out,
    }
}

/// Lists of a sheet that may not be there without an entry.
const LISTS: [&str; 16] = [
    "mergeCells",
    "dataValidations",
    "hyperlinks",
    "protectedRanges",
    "ignoredErrors",
    "rowBreaks",
    "conditionalFormattings",
    "sparklines",
    "sparklineGroup",
    "sparklineGroups",
    "cellWatches",
    "scenarios",
    "scenario",
    "sortState",
    "ext",
    "extLst",
];

/// The lists of a sheet that say how many entries they have, with their
/// numbers as they are now.
pub(super) fn recounted(xml: &str) -> Result<Option<String>, crate::xml::XmlError> {
    const COUNTED: [&str; 3] = ["mergeCells", "dataValidations", "rowBreaks"];
    let mut counts: Vec<usize> = Vec::new();
    patch::map_elements(xml, &mut |at| {
        if at.name == "sheetData" {
            return Change::skip();
        }
        if COUNTED.contains(&at.name) {
            counts.push(0);
        } else if COUNTED.contains(&at.parent) {
            if let Some(n) = counts.last_mut() {
                *n += 1;
            }
        }
        Change::default()
    })?;
    let mut counts = counts.into_iter();
    patch::map_elements(xml, &mut |at| {
        if at.name == "sheetData" {
            return Change::skip();
        }
        if !COUNTED.contains(&at.name) {
            return Change::default();
        }
        let n = counts.next().unwrap_or(0).to_string();
        let mut c = Change::default();
        for k in ["count", "manualBreakCount"] {
            if attr(at.attrs, k).is_some_and(|v| v != n) {
                c.attrs.push((k, n.clone()));
            }
        }
        c
    })
}

/// The kinds of parts a sheet may name that Heseb moves, or that name no
/// cells.
const KNOWN: [&str; 18] = [
    "/table",
    "/comments",
    "/threadedComment",
    "/drawing",
    "/vmlDrawing",
    "/ctrlProp",
    "/control",
    "/pivotTable",
    "/queryTable",
    "/slicer",
    "/timeline",
    "/image",
    "/oleObject",
    "/package",
    "/hyperlink",
    "/printerSettings",
    "/customProperty",
    "/tableSingleCells",
];

impl Work<'_, '_> {
    /// The cells of the pivot tables of a sheet, with the filters above
    /// them.
    pub(super) fn pivots_on(&mut self, si: usize) -> Result<Vec<Range>, String> {
        let part = self.book.sheets[si].part.clone();
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for (_, kind, target) in relationships(&mut self.book.pkg, &part)? {
            if !kind.ends_with("/pivotTable")
                || !self.book.pkg.has(&target)
                || !seen.insert(target.clone())
            {
                continue;
            }
            let text = self.book.pkg.read_text(&target)?;
            self.work = self.work.saturating_add(text.len() as u64 / 8);
            if self.work > MAX_WORK {
                return Err("the workbook is too large to add rows to its tables".into());
            }
            patch::map_elements(&text, &mut |at| {
                if at.name == "location" {
                    if let Some(mut r) = attr(at.attrs, "ref").and_then(|v| Range::parse(&v)) {
                        let pages = attr(at.attrs, "rowPageCount");
                        let pages = pages.and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
                        if pages > 0 {
                            r.r1 = r.r1.saturating_sub(pages.saturating_add(1));
                        }
                        out.push(r);
                    }
                }
                Change::default()
            })
            .map_err(|e| format!("the part {target} cannot be read: {e}"))?;
        }
        Ok(out)
    }

    /// Puts the copies of rows that are repeated right below them.
    /// `whole` are the cells of the sheet that keep together.
    fn make_room(&mut self, g: &Growth, whole: &[Range], out: &mut Inserts) -> Result<(), String> {
        let (si, at) = (g.sheet, g.old.r2 + 1);
        self.work = self.work.saturating_add(1 + whole.len() as u64);
        if self.work > MAX_WORK {
            return Err("the workbook is too large to repeat its rows".into());
        }
        if let Some(r) = whole.iter().find(|r| r.r1 < at && r.r2 >= at) {
            let message = format!(
                "no rows can be put in below: they would cut through {}",
                range_text(*r)
            );
            self.err(&g.path, message, None);
            return Ok(());
        }
        let list = out.by_sheet.entry(si).or_default();
        match list.binary_search_by_key(&at, |x| x.0) {
            Ok(i) => list[i].1 = list[i].1.saturating_add(g.by),
            Err(i) => list.insert(i, (at, g.by)),
        }
        Ok(())
    }

    /// The rows to put into sheets so that all the tables have room. `None`
    /// if they have it.
    pub(super) fn inserts(
        &mut self,
        growths: &[Growth],
        rows: &super::rows::Rows,
    ) -> Result<Option<Inserts>, String> {
        let mut order: Vec<&Growth> = growths.iter().filter(|g| g.by > 0).collect();
        order.sort_by_key(|g| (g.sheet, g.old.r2, g.old.c1));
        let mut out = Inserts::default();
        for (i, s) in self.book.sheets.iter().enumerate() {
            out.sheets.entry(s.name.to_lowercase()).or_insert(i);
        }
        let mut whole: Option<(usize, Vec<Range>)> = None;
        for g in order.iter().filter(|g| g.repeats) {
            let si = g.sheet;
            let list = match whole.take().filter(|w| w.0 == si) {
                Some((_, list)) => list,
                None => {
                    let tables = self.book.tables.iter().filter(|t| t.sheet == si);
                    let mut list: Vec<Range> = tables.map(|t| t.range).collect();
                    let arrays = self.arrays.iter().filter(|(k, _)| k.0 == si);
                    list.extend(arrays.map(|(_, r)| *r));
                    list.extend(self.wide.iter().filter(|w| w.0 == si).map(|w| w.1));
                    list.extend(self.pivots_on(si)?);
                    list
                }
            };
            self.make_room(g, &list, &mut out)?;
            whole = Some((si, list));
        }
        order.retain(|g| !g.repeats);
        let mut before: Option<(usize, Vec<Range>, Vec<Range>)> = None;
        for g in order {
            if before.as_ref().is_none_or(|b| b.0 != g.sheet) {
                let things = self.above(g.sheet)?.things;
                before = Some((g.sheet, self.pivots_on(g.sheet)?, things));
            }
            let Some((_, pivots, things)) = &before else {
                continue;
            };
            let Some(sheet) = self.sheets[g.sheet].as_ref() else {
                continue;
            };
            let (mut taken, si) = (g.taken(), g.sheet);
            // What is taken out below the table leaves room farther down.
            let mut from = taken.r1;
            while from <= taken.r2 {
                let less = (from..=taken.r2).filter(|r| rows.is_gone(si, *r)).count() as u32;
                from = taken.r2 + 1;
                taken.r2 = taken.r2.saturating_add(less).min(MAX_ROWS - 1);
            }
            let plan = rows;
            let rows = sheet.rows_in(taken);
            // What keeps together: no rows may be put into it.
            let tables = self.book.tables.iter().filter(|t| t.sheet == si);
            let tables: Vec<Range> = tables.map(|t| t.range).collect();
            let arrays = self.arrays.iter().filter(|(k, _)| k.0 == si);
            let wide = self.wide.iter().filter(|w| w.0 == si);
            let filled: Vec<Range> = arrays.map(|(_, r)| *r).chain(wide.map(|w| w.1)).collect();
            self.work = self.work.saturating_add(
                (rows.len() + sheet.merges.len() + things.len() + tables.len() + filled.len())
                    as u64
                    + u64::from(g.by),
            );
            if self.work > MAX_WORK {
                return Err("the workbook is too large to add rows to its tables".into());
            }
            let cell = rows
                .iter()
                .filter(|r| !plan.is_gone(si, r.row))
                .find_map(|r| {
                    let cells = sheet.cells_in(r, taken.c1, taken.c2);
                    cells
                        .iter()
                        .any(|c| c.formula.is_some() || super::grow::filled(c))
                        .then_some(r.row)
                });
            let all = [&sheet.merges, things, &tables, &filled, pivots];
            let first = all
                .into_iter()
                .flatten()
                .filter(|r| r.r1 > g.old.r2 && r.overlaps(&taken))
                .map(|r| r.r1)
                .chain(cell)
                .min();
            let Some(first) = first else {
                continue;
            };
            let list = out.by_sheet.entry(si).or_default();
            let already: u32 = list
                .iter()
                .filter(|(at, _)| *at > g.old.r2 && *at <= first)
                .map(|(_, by)| *by)
                .sum();
            let by = g.by.saturating_sub(already);
            if by == 0 {
                continue;
            }
            let cut = |at: u32| {
                let hit = |list: &[Range]| {
                    let mut all = list.iter();
                    all.find(|r| r.r1 < at && r.r2 >= at).copied()
                };
                let table = hit(&tables).map(|r| ("the table in", r));
                let array = || hit(&filled).map(|r| ("the cells that one formula fills in", r));
                let pivot = || hit(pivots).map(|r| ("the pivot table in", r));
                table.or_else(array).or_else(pivot)
            };
            let table = self.book.tables[g.table].name.clone();
            let name = self.book.sheets[si].name.clone();
            let at = match (cut(first), cut(g.old.r2 + 1)) {
                (None, _) => first,
                (_, None) => g.old.r2 + 1,
                (Some((what, r)), _) => {
                    let message = format!(
                        "the table \"{table}\" has no room below it, and no rows can be put in there: they would cut through {what} {}",
                        range_text(r)
                    );
                    self.err(
                        &g.path,
                        message,
                        Some(
                            "leave more room below the table, or give it a sheet of its own".into(),
                        ),
                    );
                    continue;
                }
            };
            match list.binary_search_by_key(&at, |x| x.0) {
                Ok(i) => list[i].1 = list[i].1.saturating_add(by),
                Err(i) => list.insert(i, (at, by)),
            }
            // Blocks of cells beside the table are torn apart.
            let columns = |row: u32| -> HashSet<u32> {
                let here = Range {
                    r1: row,
                    r2: row,
                    c1: 0,
                    c2: crate::addr::MAX_COLS - 1,
                };
                let rows = sheet.rows_in(here).iter();
                let cells = rows.flat_map(|r| sheet.cells_in(r, here.c1, here.c2));
                cells
                    .filter(|c| c.formula.is_some() || super::grow::filled(c))
                    .map(|c| c.col)
                    .filter(|c| *c < g.old.c1 || *c > g.old.c2)
                    .collect()
            };
            let torn = !columns(at - 1).is_disjoint(&columns(at));
            self.warn(
                &g.path,
                format!(
                    "{by} row(s) were put in above row {} of the sheet \"{name}\" to make room for the table \"{table}\"; everything from there on has moved down",
                    at + 1
                ),
                torn.then(|| {
                    "cells beside the table stand in both rows around the new ones; they are apart now".into()
                }),
            );
        }
        for r in &rows.new {
            let list = out.by_sheet.entry(r.sheet).or_default();
            match list.binary_search_by_key(&r.at, |x| x.0) {
                Ok(i) => list[i].1 = list[i].1.saturating_add(r.by),
                Err(i) => list.insert(i, (r.at, r.by)),
            }
            if let Some((_, data)) = r.table.filter(|t| t.1.r1 == r.at) {
                let list = out.whole.entry((r.sheet, r.at)).or_default();
                list.push((data, r.by));
            }
            if let Some(like) = r.like {
                let list = out.new.entry(r.sheet).or_default();
                list.push((r.at, r.by, like));
            }
        }
        out.gone.clone_from(&rows.gone);
        out.blank.clone_from(&rows.blank);
        out.by_sheet.retain(|_, l| !l.is_empty());
        out.add_up();
        if out.is_empty() {
            return Ok(None);
        }
        for r in &rows.new {
            if u64::from(out.first_new(r)) + u64::from(r.by) > u64::from(MAX_ROWS) {
                let message =
                    format!("the new rows would end below row {MAX_ROWS}, the last row of a sheet");
                self.err(&r.path, message, None);
            }
        }
        let both = out
            .by_sheet
            .keys()
            .chain(out.gone.keys())
            .chain(out.blank.keys());
        let mut sheets: Vec<usize> = both.copied().collect();
        sheets.sort_unstable();
        sheets.dedup();
        for si in sheets {
            let name = self.book.sheets[si].name.clone();
            // What has to stay whole, or cannot leave the sheet.
            let mut whole: Vec<u32> = self.pivots_on(si)?.iter().map(|r| r.r2).collect();
            whole.extend(self.above(si)?.notes.iter().map(|c| c.row));
            let tables = self.book.tables.iter().filter(|t| t.sheet == si);
            whole.extend(tables.map(|t| t.range.r2));
            let arrays = self.arrays.iter().filter(|(k, _)| k.0 == si);
            whole.extend(arrays.map(|(_, r)| r.r2));
            whole.extend(self.wide.iter().filter(|w| w.0 == si).map(|w| w.1.r2));
            let Some(sheet) = self.sheets[si].as_ref() else {
                continue;
            };
            let holds = |c: &CellIx| c.formula.is_some() || super::grow::filled(c);
            let last = sheet.cells.iter().rev().find(|c| holds(c)).map(|c| c.row);
            let ends = sheet
                .merges
                .iter()
                .map(|r| r.r2)
                .chain(last)
                .chain(whole)
                .max();
            if ends.is_some_and(|r| out.row(si, r) >= MAX_ROWS) {
                let message = format!(
                    "there is no room for more rows: what stands at the end of the sheet \"{name}\" would move below row {MAX_ROWS}"
                );
                let tables = growths.iter().any(|g| g.sheet == si && !g.repeats);
                self.err(if tables { "/tables" } else { "/rows" }, message, None);
            }
            let part = self.book.sheets[si].part.clone();
            let rels = relationships(&mut self.book.pkg, &part)?;
            let odd = rels
                .iter()
                .find(|(_, kind, _)| !KNOWN.iter().any(|k| kind.ends_with(k)));
            if let Some((_, kind, _)) = odd {
                let message = format!(
                    "no rows can be put into the sheet \"{name}\" or taken out: it has something Heseb does not know, which may name its cells ({})",
                    kind.rsplit('/').next().unwrap_or_default()
                );
                self.err(
                    "/tables",
                    message,
                    (out.by_sheet.contains_key(&si) && rows.new.is_empty())
                        .then(|| "leave more room below the table".into()),
                );
            }
        }
        Ok(Some(out))
    }

    /// Puts the rows in. Returns the cells, where they stand now, whose
    /// formulas may give something else though nothing they name has
    /// changed.
    pub(super) fn insert(&mut self, ins: &Inserts) -> Result<HashSet<Key>, String> {
        let follow = Follow::inserting(ins, self.work);
        let names = self.book.names.iter().any(|n| {
            let text = n.refers.trim();
            parse_stored(text.strip_prefix('=').unwrap_or(text))
                .map_or(true, |e| ins.stirs(&e, n.scope, false))
        });
        let mut stirred: HashSet<Key> = HashSet::new();
        ins.take_lost();
        for si in 0..self.sheets.len() {
            let Some(sheet) = self.sheets[si].as_ref() else {
                continue;
            };
            let name = &self.book.sheets[si].name;
            let bad = |e: String| format!("no rows can be put into the sheet \"{name}\": {e}");
            let moved = moved_cells(&follow, ins, sheet, si, names).map_err(bad)?;
            stirred.extend(moved.stirred.into_iter().map(|(r, c)| (si, r, c)));
            let text = moved.text;
            let rules = moved_rules(&follow, ins, text.as_deref().unwrap_or(&sheet.text), si)
                .map_err(|e| bad(e.to_string()))?;
            if let Some(new) = rules.or(text) {
                let part = self.book.sheets[si].part.clone();
                let cells = sheet.cells.len();
                self.book.pkg.write(&part, new.into_bytes());
                self.sheets[si] = Some(self.book.sheet_again(si, cells)?);
            }
        }
        let of_rules = ins.take_lost();
        follow.height.set(MAX_ROWS);
        self.lose_names(ins)?;
        self.grow_names(&follow)?;
        ins.take_lost();
        self.grow_tables(&follow)?;
        follow.height.set(1);
        self.grow_parts(&follow)?;
        self.move_tables(ins)?;
        self.move_parts(&follow, ins)?;
        let of_parts = ins.take_lost();
        if of_rules + of_parts > 0 {
            self.err(
                "/rows",
                format!(
                    "{} reference(s) of rules, charts, tables or pivot tables name only cells in rows that are taken out",
                    of_rules + of_parts
                ),
                Some("let them name other cells first, or empty the rows instead".into()),
            );
        }
        if follow.work.get() > MAX_WORK {
            return Err("the workbook is too large to put rows in".into());
        }
        self.work = follow.work.get();
        self.wider_rules.extend(follow.wider.take());
        self.tell(&follow);
        self.members.clear();
        self.arrays.clear();
        self.wide.clear();
        self.index_arrays()?;
        Ok(stirred)
    }

    /// Names that stand for nothing but rows that are taken out: those of
    /// Excel for printing and filters go, others are an error.
    fn lose_names(&mut self, ins: &Inserts) -> Result<(), String> {
        if ins.gone.is_empty() {
            return Ok(());
        }
        let loses = |refers: &str, scope: Option<usize>| {
            let body = refers.trim();
            let body = body.strip_prefix('=').unwrap_or(body);
            let e = parse_stored(body).or_else(|_| parse_stored(&format!("({body})")));
            ins.take_lost();
            e.is_ok_and(|e| ins.expr(&e, scope, 1, None, &|_| {}).is_some()) && ins.take_lost() > 0
        };
        let mut gone: HashSet<(String, Option<usize>)> = HashSet::new();
        let mut lost: Vec<String> = Vec::new();
        for n in &self.book.names {
            if loses(&n.refers, n.scope) {
                if n.name.to_ascii_lowercase().starts_with("_xlnm.") {
                    gone.insert((n.name.to_lowercase(), n.scope));
                } else {
                    lost.push(n.name.clone());
                }
            }
        }
        if !lost.is_empty() {
            let some: Vec<&str> = lost.iter().take(8).map(String::as_str).collect();
            self.err(
                "/rows",
                format!(
                    "{} name(s) stand only for cells in rows that are taken out: {}",
                    lost.len(),
                    some.join(", ")
                ),
                Some("empty the rows instead of taking them out".into()),
            );
        }
        if gone.is_empty() {
            return Ok(());
        }
        let is_gone =
            |name: &str, scope: Option<usize>| gone.contains(&(name.to_lowercase(), scope));
        let part = self.book.workbook_part.clone();
        let bad = |e: crate::xml::XmlError| format!("the part {part} cannot be read: {e}");
        let text = self.book.pkg.read_text(&part)?;
        let out = patch::map_elements(&text, &mut |at| {
            if at.name != "definedName" {
                return Change::default();
            }
            let scope = attr(at.attrs, "localSheetId").and_then(|v| v.trim().parse().ok());
            match attr(at.attrs, "name") {
                Some(n) if is_gone(&n, scope) => Change::gone(),
                _ => Change::default(),
            }
        })
        .map_err(bad)?;
        if let Some(out) = out {
            let out = super::shape::without_hollow(out, &["definedNames"]).map_err(bad)?;
            self.book.pkg.write(&part, out.into_bytes());
        }
        self.book.names.retain(|n| !is_gone(&n.name, n.scope));
        Ok(())
    }

    fn move_tables(&mut self, ins: &Inserts) -> Result<(), String> {
        for ti in 0..self.book.tables.len() {
            let (part, si) = (
                self.book.tables[ti].part.clone(),
                self.book.tables[ti].sheet,
            );
            if !ins.on(si) {
                continue;
            }
            let text = self.book.pkg.read_text(&part)?;
            let out = patch::map_elements(&text, &mut |at| match at.name {
                "table" | "autoFilter" | "sortState" | "sortCondition" => {
                    let v = attr(at.attrs, "ref").and_then(|v| ins.list(si, &v));
                    match v {
                        Some(v) if v.is_empty() => Change::gone(),
                        Some(v) => Change::attr("ref", v),
                        None => Change::default(),
                    }
                }
                _ => Change::default(),
            })
            .map_err(|e| format!("the part {part} cannot be read: {e}"))?;
            if let Some(out) = out {
                self.book.pkg.write(&part, out.into_bytes());
            }
            let t = &mut self.book.tables[ti];
            t.range = ins.range(si, t.range).unwrap_or(t.range);
            t.filter = t.filter.and_then(|f| ins.range(si, f));
        }
        Ok(())
    }

    /// Notes, drawings and pivot tables on the sheets that got rows.
    fn move_parts(&mut self, follow: &Follow<'_>, ins: &Inserts) -> Result<(), String> {
        let mut seen: HashSet<String> = HashSet::new();
        for si in 0..self.book.sheets.len() {
            if !ins.on(si) {
                continue;
            }
            let home = self.book.sheets[si].part.clone();
            for (_, kind, part) in relationships(&mut self.book.pkg, &home)? {
                let kind = kind.rsplit('/').next().unwrap_or_default().to_owned();
                let moves = matches!(
                    kind.as_str(),
                    "comments"
                        | "threadedComment"
                        | "drawing"
                        | "vmlDrawing"
                        | "pivotTable"
                        | "tableSingleCells"
                );
                if !moves || !self.book.pkg.has(&part) || !seen.insert(part.clone()) {
                    continue;
                }
                let text = self.book.pkg.read_text(&part)?;
                if !follow.spend(text.len() as u64 / 8) {
                    return Err("the workbook is too large to put rows in".into());
                }
                let by_attr = |names: &[&str], key: &'static str| {
                    patch::map_elements(&text, &mut |at| {
                        let v = attr(at.attrs, key)
                            .filter(|_| names.contains(&local(at.name)))
                            .and_then(|v| ins.list(si, &v));
                        match v {
                            Some(v) if v.is_empty() => Change::gone(),
                            Some(v) => Change::attr(key, v),
                            None => Change::default(),
                        }
                    })
                };
                let out = match kind.as_str() {
                    "comments" | "threadedComment" => {
                        by_attr(&["comment", "threadedComment"], "ref")
                    }
                    "pivotTable" => by_attr(&["location"], "ref"),
                    "tableSingleCells" => by_attr(&["singleXmlCell"], "r"),
                    "drawing" => Anchor::new(&text).and_then(|mut a| {
                        patch::map_elements(&text, &mut |at| a.element(at, ins, si))
                    }),
                    _ => moved_boxes(&text, ins, si),
                };
                let out = out.map_err(|e| {
                    format!("no rows can be put in: the part {part} cannot be read: {e}")
                })?;
                if let Some(out) = out {
                    self.book.pkg.write(&part, out.into_bytes());
                }
            }
        }
        Ok(())
    }
}
