//! Rows added to the tables of an existing workbook.
//!
//! A table grows downwards, into cells that are empty. Its totals row moves
//! down, and whatever names all the data rows of the table by place, such
//! as `B2:B9`, names the new rows as well: formulas, defined names, rules
//! for looks and input, charts, sparklines and the sources of pivot tables.

use std::cell::{Cell, RefCell};
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use super::insert::{Inserts, Lost};
use super::patch::{self, Change, Write, cell_again};
use super::styles::{Shows, StyleBook};
use super::{
    Body, Edit, EditCellSpec, EditRow, EditTable, Key, MAX_NODES, MAX_WORK, SetOp, Source, Work,
    esc, fixed, shared_formulas, shift,
};
use crate::addr::{CellRef, MAX_COLS, MAX_ROWS, Range};
use crate::book::{CellIx, FormulaKind, SheetIndex, relationships};
use crate::date;
use crate::decode::suggest;
use crate::formula::Value;
use crate::formula::ast::{Area, AreaKind, Dialect, Expr, Printer, Ref, SheetRef};
use crate::formula::functions::file_prefix;
use crate::formula::parse::parse_stored;
use crate::steps::Steps;
use crate::xml::{Reader, Token, attr, local, unescape};

/// How a table grows.
#[derive(Debug, Clone)]
pub(super) struct Growth {
    /// The table, as an index. None has it if rows are repeated.
    pub table: usize,
    /// Whether these are rows of a sheet that are repeated, and no table.
    pub repeats: bool,
    /// Its sheet.
    pub sheet: usize,
    /// All its cells before.
    pub old: Range,
    /// Its first row of data.
    pub first: u32,
    /// Its last row of data before.
    pub last: u32,
    /// The rows it gets.
    pub by: u32,
    /// The first row that takes new content. Rows at the end of the table
    /// that hold nothing are filled first.
    pub start: u32,
    /// The rows it is given.
    pub rows: u32,
    /// The name the instructions give it.
    pub key: String,
    /// Where the instructions say so.
    pub path: String,
}

/// What a reference to the only row of a table of one row stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum One {
    /// Data of a chart: a single cell is a whole column.
    Data,
    /// In the totals row: a single cell that a function adds up is one.
    Totals,
    /// A sparkline shows the row.
    Row,
    /// A defined name: what a single cell stands for cannot be told.
    Name,
    /// Elsewhere only a range in one column or over all of them counts.
    Other,
}

/// What is known of the place a reference stands in.
#[derive(Debug, Clone, Copy)]
pub(super) struct Spot {
    /// Whether rows that are not fixed with `$` follow. Where they do not,
    /// they mean other cells for every cell that uses the formula, such as
    /// a sum up to the own row.
    free: bool,
    /// Whether one that does not follow for that reason is worth a word.
    say: bool,
    /// Whether one from a row down to the last, which is fixed, follows.
    tail: bool,
    /// The row of the formula, if it stands in the columns of the reference.
    /// That must not come to name the cell it stands in.
    own: Option<u32>,
    one: One,
    /// Whether one that names a single cell of rows that are repeated is
    /// worth a word, because it stays with the first copy.
    single: bool,
}

impl Spot {
    pub(super) const FREE: Self = Self {
        free: true,
        say: false,
        tail: false,
        own: None,
        one: One::Other,
        single: false,
    };
    const FIXED: Self = Self {
        free: false,
        say: true,
        tail: false,
        own: None,
        one: One::Other,
        single: false,
    };
}

impl Growth {
    /// Whether the table has a totals row.
    const fn totals(&self) -> bool {
        self.old.r2 > self.last
    }

    /// The last row of the table after.
    pub const fn bottom(&self) -> u32 {
        self.old.r2 + self.by
    }

    /// Whether a cell stands in the totals row, which moves.
    const fn moves(&self, row: u32, col: u32) -> bool {
        self.by > 0
            && self.totals()
            && row == self.old.r2
            && col >= self.old.c1
            && col <= self.old.c2
    }

    /// The cells of the totals that have moved, where they stand now.
    pub fn totals_now(&self) -> impl Iterator<Item = (u32, u32)> {
        let some = self.by > 0 && self.totals();
        let row = self.bottom();
        (self.old.c1..=self.old.c2)
            .filter(move |_| some)
            .map(move |c| (row, c))
    }

    /// Whether a cell takes content of the new rows, or the totals row that
    /// makes room for them.
    pub const fn claims(&self, sheet: usize, row: u32, col: u32) -> bool {
        let last = self.start + self.rows - 1;
        let end = if self.by > 0 { self.bottom() } else { last };
        sheet == self.sheet
            && row >= self.start
            && row <= end
            && col >= self.old.c1
            && col <= self.old.c2
    }

    /// The cells after the last row of the table that it takes.
    pub(super) const fn taken(&self) -> Range {
        Range {
            r1: self.old.r2 + 1,
            c1: self.old.c1,
            r2: self.bottom(),
            c2: self.old.c2,
        }
    }

    /// The last row of a range that begins above the repeated rows, or with
    /// them, and ends in them: it takes in all the copies.
    fn down_to(&self, r: &Range) -> Option<u32> {
        (self.repeats && r.r1 <= self.first && r.r2 >= self.first && r.r2 <= self.last)
            .then_some(r.r2 + self.by)
    }

    /// Whether a range begins inside of rows that are repeated together, not
    /// with the first of them, and ends below: the copies lie in it then.
    fn cut(&self, r: &Range) -> bool {
        self.repeats && self.by > 0 && r.r1 > self.first && r.r1 <= self.last && r.r2 > self.last
    }

    /// The last row of a block that ends with the data or the totals of the
    /// table, or goes beyond. `None` if it does not change.
    fn end(&self, r1: u32, r2: u32) -> Option<u32> {
        if r2 == self.last || r2 == self.old.r2 {
            Some(r2 + self.by)
        } else if r1 <= self.old.r2 && r2 > self.old.r2 && r2 < self.bottom() {
            Some(self.bottom())
        } else {
            None
        }
    }

    /// Whether a reference names the only row of data.
    fn one_row(&self, a: &Area) -> bool {
        let r = &a.range;
        self.first == self.last && r.r1 == self.last && r.r2 == self.last
    }

    /// Whether a reference may change at all.
    fn touches(&self, a: &Area) -> bool {
        let r = &a.range;
        if self.by == 0 {
            return false;
        }
        if self.totals() && r.r1 == self.old.r2 {
            return true;
        }
        // A reference to some of the rows keeps to those.
        if a.kind == AreaKind::Cell {
            self.one_row(a)
        } else {
            !(r.r1 > self.first && r.r2 == self.last) && self.end(r.r1, r.r2).is_some()
        }
    }

    /// Whether a reference goes from some row, which is not fixed, down to
    /// the last, which is, such as `B3:B$9`: what is left from there on.
    fn tail(&self, a: &Area) -> bool {
        let r = &a.range;
        self.by > 0
            && a.kind == AreaKind::Range
            && r.r1 > self.first
            && r.r2 == self.last
            && a.abs[3]
            && !a.abs[1]
    }

    /// The rows a reference names after the table has grown. `None` if they
    /// stay the same. `sums` says that a function adds it up.
    fn rows(&self, a: &Area, spot: &Spot, sums: bool) -> Option<(u32, u32)> {
        let (r1, r2) = self.new_rows(a, spot, sums)?;
        let itself = a.kind == AreaKind::Range
            && spot.own.is_some_and(|row| {
                (r1..=r2).contains(&row) && !(a.range.r1..=a.range.r2).contains(&row)
            });
        (!itself).then_some((r1, r2))
    }

    fn new_rows(&self, a: &Area, spot: &Spot, sums: bool) -> Option<(u32, u32)> {
        let r = &a.range;
        let free = |fixed: bool| spot.free || fixed;
        if self.tail(a) {
            return spot.tail.then_some((r.r1, r.r2 + self.by));
        }
        if !self.touches(a) {
            return None;
        }
        if self.totals() && r.r1 == self.old.r2 {
            // The cells below do not move.
            let r2 = if r.r2 == self.old.r2 {
                r.r2 + self.by
            } else {
                r.r2.max(self.bottom())
            };
            return (free(a.abs[1]) && (a.kind == AreaKind::Cell || free(a.abs[3])))
                .then_some((r.r1 + self.by, r2));
        }
        if self.one_row(a) {
            let column = r.c1 == r.c2;
            let follows = match (a.kind, spot.one) {
                (AreaKind::Cell, One::Data) => true,
                (AreaKind::Cell, One::Totals) => sums,
                (_, One::Row) => false,
                (AreaKind::Cell, _) => self.repeats && sums,
                (_, One::Data) => column,
                _ => self.repeats || column || (r.c1 == self.old.c1 && r.c2 == self.old.c2),
            };
            if !follows {
                return None;
            }
        }
        let last = if a.kind == AreaKind::Cell {
            a.abs[1]
        } else {
            a.abs[3]
        };
        let end = self.end(r.r1, r.r2)?;
        free(last).then_some((r.r1, end))
    }
}

/// How a reference in a row of data relates to the same one in the row
/// next to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NextTo {
    /// Both name the same cells.
    Same,
    /// It goes along with the row.
    Along,
    /// There is nothing to compare it with.
    Unknown,
}

fn next_to(a: &Area, other: Option<&Area>, by: i64) -> NextTo {
    match other {
        Some(o) if o.range == a.range => NextTo::Same,
        Some(o) if a.shifted(by, 0).is_some_and(|s| s.range == o.range) => NextTo::Along,
        _ => NextTo::Unknown,
    }
}

/// Where a formula stands that another one is compared with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    /// In the next row of the table, by the distance.
    Next(i64),
    /// The nearest one above.
    Above,
    /// The nearest one on the left.
    Left,
    /// The nearest one below.
    Below,
    /// The nearest one on the right.
    Right,
}

/// The most ranges a rule for some of the rows of a block is copied to.
const MAX_COPIES: u32 = 1000;

/// How far a formula looks for another one of the same list.
const REACH: i32 = 8;

impl Way {
    /// The cells to look at, the nearest first.
    fn cells(self, row: u32, col: u32) -> impl Iterator<Item = (u32, u32)> {
        let (rows, cols, reach) = match self {
            Self::Next(by) => (by as i32, 0, 1),
            Self::Above => (-1, 0, REACH),
            Self::Left => (0, -1, REACH),
            Self::Below => (1, 0, REACH),
            Self::Right => (0, 1, REACH),
        };
        (1..=reach).map_while(move |n| {
            let row = row.checked_add_signed(n * rows)?;
            Some((row, col.checked_add_signed(n * cols)?))
        })
    }
}

/// Whether the range of a formula outside the table ends farther down than
/// the one of the formula before it, as in a list of running totals. `None`
/// if the two have nothing to do with each other.
fn goes_along(a: &Area, before: &Area) -> Option<bool> {
    let (r, o) = (&a.range, &before.range);
    if o == r {
        return Some(false);
    }
    let down = i64::from(r.r2) - i64::from(o.r2);
    let begins = if a.abs[1] { 0 } else { down };
    (down != 0 && i64::from(r.r1) - i64::from(o.r1) == begins && a.abs == before.abs)
        .then_some(true)
}

/// The references of a formula that is the same as another but for its rows
/// and its values, in the order of the references of the other.
fn alike(a: &Expr, b: &Expr) -> Option<Vec<Area>> {
    let (mut x, mut y) = (Vec::new(), Vec::new());
    a.walk(|e| x.push(e));
    b.walk(|e| y.push(e));
    if x.len() != y.len() {
        return None;
    }
    let mut out = Vec::new();
    for (p, q) in x.into_iter().zip(y) {
        let same = match (p, q) {
            (Expr::Ref(p), Expr::Ref(q)) => {
                out.push(q.area);
                p.sheet == q.sheet
                    && p.area.kind == q.area.kind
                    && p.area.range.c1 == q.area.range.c1
                    && p.area.range.c2 == q.area.range.c2
            }
            (Expr::Name(p), Expr::Name(q))
            | (Expr::Optional(p), Expr::Optional(q))
            | (Expr::Func(p), Expr::Func(q)) => p == q,
            (Expr::Apply(_, m), Expr::Apply(_, n)) => m.len() == n.len(),
            (Expr::Table(p), Expr::Table(q)) => p == q,
            (Expr::Unary(p, _), Expr::Unary(q, _)) => p == q,
            (Expr::Binary(p, ..), Expr::Binary(q, ..)) => p == q,
            (Expr::Call(p, m), Expr::Call(q, n)) => p == q && m.len() == n.len(),
            (p, q) => std::mem::discriminant(p) == std::mem::discriminant(q),
        };
        if !same {
            return None;
        }
    }
    Some(out)
}

/// The row of data next to one, as a distance: the one above, or for the
/// first the one below.
const fn neighbour(g: &Growth, row: u32) -> Option<i64> {
    if row > g.first {
        Some(-1)
    } else if row < g.last {
        Some(1)
    } else {
        None
    }
}

/// Whether a function makes one value of all the cells it is given.
fn adds_up(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    let n = n.strip_prefix("_XLFN.").unwrap_or(&n);
    matches!(
        n,
        "SUM"
            | "AVERAGE"
            | "AVERAGEA"
            | "COUNT"
            | "COUNTA"
            | "MIN"
            | "MINA"
            | "MAX"
            | "MAXA"
            | "PRODUCT"
            | "MEDIAN"
            | "SUBTOTAL"
            | "AGGREGATE"
            | "STDEV"
            | "STDEVP"
            | "STDEV.S"
            | "STDEV.P"
            | "VAR"
            | "VARP"
            | "VAR.S"
            | "VAR.P"
    )
}

/// What a person should know of the references that were looked at.
#[derive(Debug, Clone, Copy, Default)]
struct Counts {
    /// References that name cells of a table together with cells beside it.
    beside: usize,
    /// Formulas that cannot be read.
    unread: usize,
    /// References of rules and names that mean other cells for every cell.
    loose: usize,
    /// References to the one cell of a column of a table of one row.
    alone: usize,
    /// References to whole rows, and to several sheets at once.
    wide: usize,
    /// References to some of the rows that are repeated together.
    part: usize,
    /// Parts of a print area that divide rows that are repeated together.
    print: usize,
    /// References that begin inside of rows that are repeated together.
    cut: usize,
    /// References to one cell of rows that are repeated.
    first: usize,
    /// Rules for some of the repeated rows that the copies do not get.
    rules: usize,
}

impl Counts {
    fn add(&mut self, o: Self) {
        self.beside += o.beside;
        self.unread += o.unread;
        self.loose += o.loose;
        self.alone += o.alone;
        self.wide += o.wide;
        self.part += o.part;
        self.print += o.print;
        self.cut += o.cut;
        self.first += o.first;
        self.rules += o.rules;
    }

    /// What has come since an earlier count.
    const fn since(self, o: Self) -> Self {
        Self {
            beside: self.beside - o.beside,
            unread: self.unread - o.unread,
            loose: self.loose - o.loose,
            alone: self.alone - o.alone,
            wide: self.wide - o.wide,
            part: self.part - o.part,
            print: self.print - o.print,
            cut: self.cut - o.cut,
            first: self.first - o.first,
            rules: self.rules - o.rules,
        }
    }
}

/// Follows tables that grow, in everything that names cells by place.
pub(super) struct Follow<'g> {
    growths: &'g [Growth],
    /// The tables that grow, by sheet.
    by_sheet: HashMap<usize, Vec<usize>>,
    /// The sheets by name in small letters.
    sheets: HashMap<String, usize>,
    counts: Cell<Counts>,
    /// The cell whose formula is looked at.
    cell: Cell<Option<Key>>,
    /// The first one whose reference stays with the first copy.
    stays: Cell<Option<Key>>,
    /// The parts of all the formulas of cells.
    pub nodes: Cell<u64>,
    /// The bytes of the cells written again.
    bytes: Cell<usize>,
    pub work: Cell<u64>,
    /// Rows that are put in, instead of tables that grow.
    insert: Option<&'g Inserts>,
    /// For rows put in: over how many rows the formula read is used.
    pub height: Cell<u32>,
    /// The first of those rows, if it is known.
    pub first: Cell<Option<u32>>,
    /// The formulas of rules that hold for more cells than before.
    pub wider: RefCell<HashSet<(usize, String)>>,
}

/// How many cells a list of ranges names.
pub(super) fn cells_of(list: &str) -> u64 {
    let words = list.split_ascii_whitespace();
    words.filter_map(Range::parse).map(|r| r.area()).sum()
}

impl<'g> Follow<'g> {
    /// Follows rows that are put in.
    pub(super) fn inserting(ins: &'g Inserts, work: u64) -> Self {
        Self {
            growths: &[],
            by_sheet: HashMap::new(),
            sheets: ins.sheets.clone(),
            counts: Cell::new(Counts::default()),
            cell: Cell::new(None),
            stays: Cell::new(None),
            nodes: Cell::new(0),
            bytes: Cell::new(0),
            work: Cell::new(work),
            insert: Some(ins),
            height: Cell::new(1),
            first: Cell::new(None),
            wider: RefCell::default(),
        }
    }

    /// Follows tables that grow.
    pub(super) fn growing(book: &crate::book::Book, growths: &'g [Growth], work: u64) -> Self {
        let mut by_sheet: HashMap<usize, Vec<usize>> = HashMap::new();
        for (i, g) in growths.iter().enumerate().filter(|(_, g)| g.by > 0) {
            by_sheet.entry(g.sheet).or_default().push(i);
        }
        let mut sheets = HashMap::new();
        for (i, s) in book.sheets.iter().enumerate() {
            sheets.entry(s.name.to_lowercase()).or_insert(i);
        }
        Self {
            growths,
            by_sheet,
            sheets,
            counts: Cell::new(Counts::default()),
            cell: Cell::new(None),
            stays: Cell::new(None),
            nodes: Cell::new(0),
            bytes: Cell::new(0),
            work: Cell::new(work),
            insert: None,
            height: Cell::new(1),
            first: Cell::new(None),
            wider: RefCell::default(),
        }
    }

    /// What is known of a reference in the formula of a cell. `look` finds
    /// the same reference in the formula of a cell next to it.
    fn spot(
        &self,
        g: &Growth,
        a: &Area,
        (si, row, col): Key,
        look: &mut dyn FnMut(Way) -> Option<Area>,
    ) -> Spot {
        let mut spot = Spot::FREE;
        if g.sheet == si && g.moves(row, col) {
            spot.one = One::Totals;
        }
        let fixed = if a.kind == AreaKind::Cell {
            a.abs[1]
        } else {
            a.abs[1] && a.abs[3]
        };
        let within = g.sheet == si && row >= g.first && row <= g.last;
        spot.single = g.repeats && !within;
        // Elsewhere a list may go along with the table as well, such as
        // one of running totals. A copy of its totals follows them.
        let list = a.kind == AreaKind::Range && !a.abs[3] && a.range.r1 <= g.last;
        if fixed || !(within || list || g.tail(a)) {
            return spot;
        }
        if within && g.repeats {
            // Every copy has its own.
            return Spot {
                free: false,
                one: One::Row,
                ..spot
            };
        }
        if !within {
            let before = [Way::Above, Way::Left].map(&mut *look);
            if g.tail(a) {
                // The first one of a list has the others after it.
                let after = [Way::Below, Way::Right].map(&mut *look);
                spot.tail = before
                    .iter()
                    .chain(&after)
                    .flatten()
                    .any(|o| o.abs[3] && o.range.r2 == a.range.r2 && o.range.r1 != a.range.r1);
                if !spot.tail {
                    self.count(|c| c.loose += 1);
                }
                return spot;
            }
            if g.repeats {
                // The rows are named as a whole, whatever the formulas
                // beside this one name.
                return spot;
            }
            let known = before.iter().flatten().find_map(|o| goes_along(a, o));
            // The first one of a list is known by the next.
            let known = known.or_else(|| look(Way::Below).and_then(|o| goes_along(&o, a)));
            spot.free = !known.unwrap_or(false);
            spot.say = !spot.free;
            return spot;
        }
        let Some(by) = neighbour(g, row) else {
            spot.free = !up_to(a, row);
            return spot;
        };
        let other = look(Way::Next(by));
        spot.free = match next_to(a, other.as_ref(), by) {
            NextTo::Same => true,
            NextTo::Along => false,
            NextTo::Unknown => !up_to(a, row),
        };
        if g.tail(a) {
            spot.tail = other.is_some_and(|o| o.abs[3] && o.range.r2 == a.range.r2);
            if !spot.tail {
                self.count(|c| c.loose += 1);
            }
        }
        spot
    }

    pub(super) fn lost(&self, what: Lost) {
        self.count(|c| match what {
            Lost::Loose => c.loose += 1,
            Lost::Wide => c.wide += 1,
        });
    }

    pub(super) fn unread(&self) {
        self.count(|c| c.unread += 1);
    }

    pub(super) fn spend(&self, n: u64) -> bool {
        self.work.set(self.work.get().saturating_add(n));
        self.work.get() <= MAX_WORK
    }

    /// Counts a reference that stays with the first copy of repeated rows.
    fn stay(&self, f: impl FnOnce(&mut Counts)) {
        self.count(f);
        if self.stays.get().is_none() {
            self.stays.set(self.cell.get());
        }
    }

    fn count(&self, f: impl FnOnce(&mut Counts)) {
        let mut c = self.counts.get();
        f(&mut c);
        self.counts.set(c);
    }

    /// Whether the formula looked at stands in rows that are repeated.
    fn in_copies(&self) -> bool {
        self.cell.get().is_some_and(|(sheet, row, _)| {
            let here = self.at(sheet);
            self.spend(here.len() as u64)
                && here.iter().any(|g| {
                    let g = &self.growths[*g];
                    g.repeats && (g.first..=g.last).contains(&row)
                })
        })
    }

    fn at(&self, sheet: usize) -> &[usize] {
        self.by_sheet.get(&sheet).map_or(&[], Vec::as_slice)
    }

    /// Whether the rows a reference names are those of a table that grows.
    fn touched(&self, sheet: usize, a: &Area) -> bool {
        let here = self.at(sheet);
        self.spend(1 + here.len() as u64)
            && here.iter().any(|g| {
                let g = &self.growths[*g];
                a.range.c1 <= g.old.c2 && a.range.c2 >= g.old.c1 && g.touches(a)
            })
    }

    /// A formula after the tables have grown. `None` if it stays the same.
    /// `spot` is asked what is known of a reference, by its number.
    fn expr(
        &self,
        e: &Expr,
        home: Option<usize>,
        print: bool,
        spot: &dyn Fn(&Growth, usize, &Area) -> Spot,
    ) -> Option<Expr> {
        if let Some(ins) = self.insert {
            return ins.expr(e, home, self.height.get(), self.first.get(), &|l| {
                self.lost(l);
            });
        }
        let mut out: Option<Expr> = None;
        let mut index = 0usize;
        let mut new: Vec<(usize, Area)> = Vec::new();
        // The references a function adds up.
        let mut sums: HashSet<*const Ref> = HashSet::new();
        // The rows the parts of a print area begin with.
        let mut tops: BTreeSet<u32> = BTreeSet::new();
        if print {
            e.walk(|e| {
                if let Expr::Ref(r) = e {
                    tops.insert(r.area.range.r1);
                }
            });
        }
        e.walk(|e| {
            let r = match e {
                Expr::Ref(r) => r,
                Expr::Call(name, args) if adds_up(name) => {
                    for a in args {
                        if let Expr::Ref(r) = a.unparen() {
                            if r.area.range.r1 == r.area.range.r2 {
                                sums.insert(std::ptr::from_ref(r));
                            }
                        }
                    }
                    return;
                }
                _ => return,
            };
            let i = index;
            index += 1;
            let by_name = |s: &String| self.sheets.get(&s.to_lowercase()).copied();
            let a = r.area;
            let sheet = match &r.sheet {
                None => home,
                Some(SheetRef::One(s)) => by_name(s),
                Some(SheetRef::Span(x, y)) => {
                    if let (Some(x), Some(y)) = (by_name(x), by_name(y)) {
                        if (x.min(y)..=x.max(y)).any(|s| self.touched(s, &a)) {
                            self.count(|c| c.wide += 1);
                        }
                    }
                    return;
                }
            };
            let Some(sheet) = sheet else {
                return;
            };
            match a.kind {
                AreaKind::Cols => return,
                AreaKind::Rows if print => {}
                AreaKind::Rows => {
                    if self.touched(sheet, &a) {
                        self.count(|c| c.wide += 1);
                    }
                    return;
                }
                AreaKind::Cell | AreaKind::Range => {}
            }
            let here = self.at(sheet);
            if !self.spend(1 + here.len() as u64) {
                return;
            }
            let (c1, c2) = (a.range.c1, a.range.c2);
            if print {
                // What is printed takes in all of every table in it.
                let end = here
                    .iter()
                    .map(|g| &self.growths[*g])
                    .filter(|g| {
                        // Where the next part begins among the same rows,
                        // the copies belong to that one.
                        let next = (a.range.r2 + 1).max(g.first + 1)..=g.last;
                        let parted = g.repeats
                            && a.range.r2 >= g.first
                            && a.range.r2 < g.last
                            && tops.range(next).next().is_some();
                        if parted {
                            self.stay(|c| c.print += 1);
                        }
                        !parted
                    })
                    .filter_map(|g| {
                        let o = &g.old;
                        // The last part of the rows takes the copies.
                        let r = &a.range;
                        if g.repeats
                            && g.by > 0
                            && r.r1 > g.first
                            && r.r1 <= g.last
                            && r.r2 == g.last
                        {
                            self.stay(|c| c.print += 1);
                            return Some(g.last + g.by);
                        }
                        let all =
                            c1 <= o.c1 && c2 >= o.c2 && a.range.r1 <= o.r1 && a.range.r2 >= o.r2;
                        g.down_to(&a.range).or(all.then(|| g.bottom()))
                    })
                    .max();
                if let Some(end) = end.filter(|end| *end > a.range.r2) {
                    let mut a = a;
                    a.range.r2 = end;
                    new.push((i, a));
                }
                return;
            }
            for g in here.iter().map(|g| &self.growths[*g]) {
                if c2 < g.old.c1 || c1 > g.old.c2 {
                    continue;
                }
                let sums = sums.contains(&std::ptr::from_ref(r));
                let ends = g.repeats && (g.first..=g.last).contains(&a.range.r2);
                if ends && a.kind == AreaKind::Cell && !sums {
                    let spot = spot(g, i, &a);
                    if spot.one != One::Data || !g.one_row(&a) {
                        // A formula that is repeated itself goes along, and
                        // is spoken of where its copies are made.
                        if spot.single && (a.abs[1] || !self.in_copies()) {
                            self.stay(|c| c.first += 1);
                        } else if spot.one == One::Data {
                            self.stay(|c| c.part += 1);
                        }
                        continue;
                    }
                }
                if !(g.touches(&a) || g.tail(&a)) {
                    let cut = a.kind == AreaKind::Range && g.cut(&a.range);
                    if (ends || cut) && spot(g, i, &a).one != One::Row {
                        self.stay(|c| {
                            if cut {
                                c.cut += 1;
                            } else {
                                c.part += 1;
                            }
                        });
                    }
                    continue;
                }
                let spot = spot(g, i, &a);
                let Some((r1, r2)) = g.rows(&a, &spot, sums) else {
                    let free = Spot { free: true, ..spot };
                    if g.one_row(&a) && a.kind == AreaKind::Cell {
                        if sums || spot.one == One::Name {
                            self.count(|c| c.alone += 1);
                        }
                    } else if ends {
                        // A formula of these rows, or a rule for them, means
                        // the cells beside it.
                        if spot.one == One::Data {
                            self.stay(|c| {
                                if g.one_row(&a) {
                                    c.first += 1;
                                } else {
                                    c.part += 1;
                                }
                            });
                        }
                    } else if spot.say
                        // A range with one end fixed is meant to go along.
                        && a.abs[1] == a.abs[3]
                        && g.rows(&a, &free, sums).is_some()
                    {
                        self.count(|c| c.loose += 1);
                    }
                    continue;
                };
                if c1 < g.old.c1 || c2 > g.old.c2 {
                    self.count(|c| c.beside += 1);
                    continue;
                }
                let mut a = a;
                a.range.r1 = r1;
                a.range.r2 = r2;
                if r1 != r2 && a.kind == AreaKind::Cell {
                    a.kind = AreaKind::Range;
                    a.abs[2] = a.abs[0];
                    a.abs[3] = a.abs[1];
                }
                new.push((i, a));
                return;
            }
        });
        if !new.is_empty() {
            let mut e = e.clone();
            let mut new = new.into_iter().peekable();
            let mut index = 0usize;
            e.walk_mut(&mut |e| {
                if let Expr::Ref(r) = e {
                    if let Some((_, a)) = new.next_if(|(i, _)| *i == index) {
                        r.area = a;
                    }
                    index += 1;
                }
            });
            out = Some(e);
        }
        out
    }

    /// The same for a formula as text.
    pub(super) fn text(
        &self,
        text: &str,
        home: Option<usize>,
        print: bool,
        spot: &dyn Fn(&Growth, usize, &Area) -> Spot,
    ) -> Option<String> {
        let body = text.trim();
        let body = body.strip_prefix('=').unwrap_or(body);
        if body.is_empty() || !self.spend(body.len() as u64 / 8) {
            return None;
        }
        // Only a formula on the sheet itself names its cells without it.
        let here = |s: usize| match self.insert {
            Some(ins) => ins.on(s),
            None => !self.at(s).is_empty(),
        };
        if !body.contains('!') && !home.is_some_and(here) {
            return None;
        }
        if body.len() > 4 * crate::formula::parse::MAX_FORMULA_LEN {
            self.count(|c| c.unread += 1);
            return None;
        }
        if let Ok(e) = parse_stored(body) {
            return self.expr(&e, home, print, spot).map(|e| printed(&e));
        }
        // Names hold several ranges without brackets around them.
        if let Ok(e) = parse_stored(&format!("({body})")) {
            let new = printed(&self.expr(&e, home, print, spot)?);
            let inner = new.strip_prefix('(').and_then(|s| s.strip_suffix(')'));
            return Some(inner.unwrap_or(&new).to_owned());
        }
        self.count(|c| c.unread += 1);
        None
    }

    /// The same for a place something points at. What it says need not be a
    /// formula.
    pub(super) fn target(&self, text: &str, home: Option<usize>) -> Option<String> {
        let before = self.counts.get();
        let out = self.text(text, home, false, &|_, _, _| Spot::FREE);
        self.counts.set(before);
        out
    }

    /// Whether a rule may get a range for every copy of some rows; says so
    /// otherwise.
    fn copies(&self, g: &Growth) -> bool {
        let copies = g.by / (g.last - g.first + 1);
        let bytes = self.bytes.get() + 24 * copies as usize;
        if copies > MAX_COPIES || bytes > super::MAX_NEW_BYTES {
            self.count(|c| c.rules += 1);
            return false;
        }
        self.bytes.set(bytes);
        true
    }

    /// The cells a rule of a sheet holds for, as a list with spaces.
    /// `None` if they stay the same.
    fn places(&self, list: &str, sheet: usize, only_moves: bool) -> Option<String> {
        let here = self.at(sheet);
        if here.is_empty() {
            return None;
        }
        let mut out: Vec<String> = Vec::new();
        let mut changed = false;
        for word in list.split_ascii_whitespace() {
            let Some(mut old) = Range::parse(word) else {
                out.push(word.to_owned());
                continue;
            };
            if !self.spend(1 + here.len() as u64) {
                return None;
            }
            // One that begins inside of rows that are repeated together holds
            // for a part of every copy, and for what comes after them.
            let cuts = |g: &&Growth| g.cut(&old) && old.c2 >= g.old.c1 && old.c1 <= g.old.c2;
            let cut = here.iter().map(|g| &self.growths[*g]).find(cuts);
            if let Some(g) = cut.filter(|g| !only_moves && self.copies(g)) {
                let height = (g.last - g.first + 1) as usize;
                changed = true;
                out.extend((0..=g.by).step_by(height).map(|down| {
                    range_text(Range {
                        r1: old.r1 + down,
                        r2: g.last + down,
                        ..old
                    })
                }));
                old.r1 = g.last + g.by + 1;
                if old.r1 > old.r2 {
                    continue;
                }
            }
            let mut r = old;
            let mut more: Vec<Range> = Vec::new();
            for g in here.iter().map(|g| &self.growths[*g]) {
                if g.by == 0 || old.c2 < g.old.c1 || old.c1 > g.old.c2 {
                    continue;
                }
                let within = old.c1 >= g.old.c1 && old.c2 <= g.old.c2;
                let height = g.last - g.first + 1;
                let top = old.r1.max(g.first);
                let part = old.r2 >= top && old.r2 <= g.last && old.r2 - top + 1 < height;
                if g.repeats && part {
                    // It holds for the same of the rows in every copy.
                    if !only_moves && self.copies(g) {
                        more.extend((height..=g.by).step_by(height as usize).map(|down| Range {
                            r1: top + down,
                            r2: old.r2 + down,
                            ..old
                        }));
                    }
                    continue;
                }
                if g.totals() && old.r1 == g.old.r2 && (within || old.r2 == old.r1) {
                    if within {
                        r.r1 += g.by;
                        r.r2 = if old.r2 == old.r1 {
                            r.r1
                        } else {
                            old.r2.max(g.bottom())
                        };
                        break;
                    }
                    continue;
                }
                if only_moves {
                    continue;
                }
                let Some(end) = g.end(old.r1, old.r2) else {
                    continue;
                };
                if within {
                    r.r2 = end;
                    break;
                }
                // Beside the table the rule ends where it did.
                more.push(Range {
                    r1: old.r2 + 1,
                    c1: old.c1.max(g.old.c1),
                    r2: end,
                    c2: old.c2.min(g.old.c2),
                });
            }
            changed |= r != old || !more.is_empty();
            if r == old && cut.is_none() {
                out.push(word.to_owned());
            } else {
                out.push(range_text(r));
            }
            out.extend(more.into_iter().map(range_text));
        }
        changed.then(|| out.join(" "))
    }
}

/// Whether all the cells of a list stand in the same row.
fn same_row(list: &str) -> bool {
    let mut row = None;
    list.split_ascii_whitespace()
        .all(|w| Range::parse(w).is_some_and(|r| r.r1 == r.r2 && *row.get_or_insert(r.r1) == r.r1))
        && row.is_some()
}

pub(super) fn printed(e: &Expr) -> String {
    Printer {
        dialect: Dialect::File,
        this_table: None,
        prefix: &file_prefix,
    }
    .print(e)
}

/// A range as a file writes it.
pub(super) fn range_text(r: Range) -> String {
    if r.area() == 1 {
        r.first().to_string()
    } else {
        format!("{}:{}", r.first(), r.last())
    }
}

/// The totals rows that move, by where they stood and where they stand.
pub(super) struct Moves<'g> {
    from: HashMap<(usize, u32), Vec<&'g Growth>>,
    to: HashMap<(usize, u32), Vec<&'g Growth>>,
}

impl<'g> Moves<'g> {
    pub(super) fn new(growths: &'g [Growth]) -> Self {
        let (mut from, mut to) = (HashMap::new(), HashMap::new());
        for g in growths.iter().filter(|g| g.by > 0 && g.totals()) {
            let add =
                |m: &mut HashMap<_, Vec<_>>, row| m.entry((g.sheet, row)).or_default().push(g);
            add(&mut from, g.old.r2);
            add(&mut to, g.bottom());
        }
        Self { from, to }
    }

    fn find(list: &HashMap<(usize, u32), Vec<&'g Growth>>, key: Key) -> Option<&'g Growth> {
        let here = list.get(&(key.0, key.1))?;
        here.iter()
            .find(|g| key.2 >= g.old.c1 && key.2 <= g.old.c2)
            .copied()
    }

    /// The cell a key names after the tables have grown.
    pub(super) fn after(&self, key: Key) -> Key {
        match Self::find(&self.from, key) {
            Some(g) => (key.0, key.1 + g.by, key.2),
            None => key,
        }
    }

    /// Whether a cell holds totals that have moved there.
    pub(super) fn came(&self, key: Key) -> bool {
        Self::find(&self.to, key).is_some()
    }
}

impl Work<'_, '_> {
    /// Puts the rows of data in the place of rows that are written out.
    pub(super) fn rows_from_data(&mut self, edit: &mut Edit) {
        // Many tables may take the same data, many columns the same field.
        let (mut cells, mut bytes) = (0u64, 0u64);
        // The columns of each data as they are written and in small letters.
        let mut heads: HashMap<&str, [HashMap<String, usize>; 2]> = HashMap::new();
        for (name, change) in &mut edit.tables {
            let path = format!("/tables/{}", esc(name));
            let Some(from) = &change.from else {
                if !change.fields.is_empty() {
                    let hint = Some("name the data with \"from\"".into());
                    self.err(&path, "\"fields\" belongs to rows from data", hint);
                }
                continue;
            };
            if !change.add.is_empty() {
                let message =
                    "a table takes its new rows from \"add\" or from \"from\", not from both";
                self.err(&path, message, None);
                continue;
            }
            let Some(data) = edit.data.get(from) else {
                let names: Vec<&str> = edit.data.keys().map(String::as_str).collect();
                let hint = suggest(from, &names)
                    .or_else(|| Some("put the data under \"data\" at the top".into()));
                let message = format!("there is no data named \"{from}\"");
                self.err(&format!("{path}/from"), message, hint);
                continue;
            };
            // A table that is not there is reported later.
            let wanted = name.trim().to_lowercase();
            let mut all = self.book.tables.iter();
            let Some(table) = all.find(|t| t.name.to_lowercase() == wanted) else {
                continue;
            };
            let width = table.columns.len() as u64;
            cells = cells.saturating_add(width.saturating_mul(data.rows.len() as u64));
            if cells > self.limits.cells {
                let message = format!("the new rows have more than {} cells", self.limits.cells);
                self.err(&path, message, None);
                continue;
            }
            let [exact, small] = heads.entry(from).or_insert_with(|| {
                let mut out = [HashMap::new(), HashMap::new()];
                for (i, c) in data.columns.iter().enumerate() {
                    out[0].entry(c.clone()).or_insert(i);
                    out[1].entry(c.to_lowercase()).or_insert(i);
                }
                out
            });
            let find = |want: &str| {
                let found = exact.get(want);
                found.or_else(|| small.get(&want.to_lowercase())).copied()
            };
            let mut problems: Vec<(String, String, Option<String>)> = Vec::new();
            let columns: Vec<&str> = table.columns.iter().map(String::as_str).collect();
            let known: HashSet<&str> = columns.iter().copied().collect();
            for (column, field) in &change.fields {
                let path = format!("{path}/fields/{}", esc(column));
                if !known.contains(column.as_str()) {
                    let message = format!("the table \"{name}\" has no column \"{column}\"");
                    let hint = (problems.len() < 100).then(|| suggest(column, &columns));
                    problems.push((path, message, hint.flatten()));
                } else if find(field).is_none() {
                    let hint = (problems.len() < 100).then(|| {
                        let names: Vec<&str> = data.columns.iter().map(String::as_str).collect();
                        suggest(field, &names)
                    });
                    let message = format!("the data has no column \"{field}\"");
                    problems.push((path, message, hint.flatten()));
                }
            }
            let mut places: Vec<Option<usize>> = Vec::new();
            let mut without: Vec<&str> = Vec::new();
            for (column, calculated) in columns.iter().zip(&table.calculated) {
                let place = find(change.fields.get(*column).map_or(*column, String::as_str))
                    .filter(|_| calculated.is_none());
                if place.is_none() && calculated.is_none() {
                    without.push(column);
                }
                places.push(place);
            }
            if problems.is_empty() && places.iter().all(Option::is_none) {
                let names: Vec<&str> = data.columns.iter().map(String::as_str).take(30).collect();
                problems.push((
                    format!("{path}/from"),
                    format!(
                        "no column of the data \"{from}\" is named like one of the table \"{name}\""
                    ),
                    Some(format!(
                        "the data has the columns {}; say with \"fields\" which goes where",
                        names.join(", ")
                    )),
                ));
            }
            let none = (!without.is_empty() && problems.is_empty()).then(|| {
                let some: Vec<&str> = without.iter().take(10).copied().collect();
                format!(
                    "the data \"{from}\" has nothing for {} column(s) of the table \"{name}\": {}; they stay empty or go on with the formula above",
                    without.len(),
                    some.join(", ")
                )
            });
            // How often each column of the data is taken.
            let mut times: HashMap<usize, u64> = HashMap::new();
            for p in places.iter().flatten() {
                *times.entry(*p).or_default() += 1;
            }
            for row in &data.rows {
                for (p, n) in &times {
                    if let Some(serde_json::Value::String(s)) = row.get(*p) {
                        bytes = bytes.saturating_add(s.len() as u64 * n);
                    }
                }
            }
            if bytes > self.limits.text_bytes {
                let mb = self.limits.text_bytes >> 20;
                let message = format!("the texts of the new rows come to more than {mb} MB");
                self.err(&path, message, None);
                continue;
            }
            change.add = data
                .rows
                .iter()
                .map(|row| {
                    let cell = |place: &Option<usize>| match place.and_then(|p| row.get(p)) {
                        None | Some(serde_json::Value::Null) => EditCellSpec::Empty,
                        Some(v) => EditCellSpec::Value(v.clone()),
                    };
                    EditRow::List(places.iter().map(cell).collect())
                })
                .collect();
            if let Some(message) = none {
                self.warn(&path, message, None);
            }
            for (path, message, hint) in problems {
                self.err(&path, message, hint);
            }
        }
    }

    /// The tables the instructions add rows to.
    pub(super) fn growths(
        &mut self,
        tables: &BTreeMap<String, EditTable>,
        plan: &super::rows::Rows,
    ) -> Vec<Growth> {
        let mut by_name: HashMap<String, usize> = HashMap::new();
        for (i, t) in self.book.tables.iter().enumerate() {
            by_name.entry(t.name.to_lowercase()).or_insert(i);
        }
        let mut out: Vec<Growth> = Vec::new();
        let mut seen: HashSet<usize> = HashSet::new();
        for (name, change) in tables {
            let path = format!("/tables/{}", esc(name));
            let Some(&table) = by_name.get(&name.trim().to_lowercase()) else {
                let all: Vec<&str> = self.book.tables.iter().map(|t| t.name.as_str()).collect();
                let hint = suggest(name, &all).or_else(|| {
                    (!all.is_empty()).then(|| {
                        let some: Vec<&str> = all.iter().take(30).copied().collect();
                        format!("the workbook has the tables {}", some.join(", "))
                    })
                });
                self.err(&path, format!("the workbook has no table \"{name}\""), hint);
                continue;
            };
            if !seen.insert(table) {
                self.err(&path, format!("the table \"{name}\" is named twice"), None);
                continue;
            }
            let rows = change.add.len();
            // Rows put in between others have made their room.
            if rows == 0 || change.before.is_some() {
                continue;
            }
            let width = u64::from(self.book.tables[table].range.cols());
            if (rows as u64).saturating_mul(width) > self.limits.cells {
                let message = format!("the new rows have more than {} cells", self.limits.cells);
                self.err(&path, message, None);
                continue;
            }
            out.extend(self.growth(table, rows, (name, &path), plan));
        }
        out
    }

    /// How a table grows by rows, if it can.
    fn growth(
        &mut self,
        table: usize,
        rows: usize,
        (key, path): (&str, &str),
        plan: &super::rows::Rows,
    ) -> Option<Growth> {
        let t = self.book.tables[table].clone();
        let sheet = self.sheets[t.sheet].as_ref()?;
        let name = &t.name;
        let first = t.range.r1 + u32::from(t.header);
        let last = t.range.r2.checked_sub(u32::from(t.totals));
        let Some(last) = last.filter(|l| *l >= first) else {
            let message = format!("the table \"{name}\" has no row of data in the file");
            self.err(path, message, None);
            return None;
        };
        let width = t.range.cols() as usize;
        if t.columns.len() != width {
            let message = format!("the table \"{name}\" does not name all its columns");
            self.err(path, message, None);
            return None;
        }
        // Rows at the end that hold nothing but formulas are filled first.
        let mut start = last + 1;
        let mut work = self.work;
        for row in sheet
            .rows_in(Range {
                r1: first,
                r2: last,
                ..t.range
            })
            .iter()
            .rev()
            .filter(|r| !plan.is_gone(t.sheet, r.row))
            .map(Some)
            .chain([None])
        {
            let Some(row) = row else {
                start = first;
                break;
            };
            let cells = sheet.cells_in(row, t.range.c1, t.range.c2);
            work += 1 + cells.len() as u64;
            if work > MAX_WORK {
                break;
            }
            let formulas = cells.iter().filter(|c| c.formula.is_some()).count();
            let holds = |c: &&CellIx| {
                c.formula.is_none() && filled(c) && !plan.is_blank(t.sheet, c.row, c.col)
            };
            if formulas == width || cells.iter().any(|c| holds(&c)) {
                start = row.row + 1;
                break;
            }
        }
        self.work = work;
        if work > MAX_WORK {
            let message = "the tables of the workbook are too large to add rows to so many";
            self.err(path, message, None);
            return None;
        }
        let free = (start..=last)
            .filter(|r| !plan.is_gone(t.sheet, *r))
            .count();
        let by = rows.saturating_sub(free);
        if u64::from(t.range.r2) + by as u64 >= u64::from(MAX_ROWS) {
            let message = format!(
                "the table \"{name}\" would end below row {MAX_ROWS}, the last row of a sheet"
            );
            self.err(path, message, None);
            return None;
        }
        Some(Growth {
            table,
            repeats: false,
            sheet: t.sheet,
            old: t.range,
            first,
            last,
            by: by as u32,
            start,
            rows: rows as u32,
            key: key.to_owned(),
            path: path.to_owned(),
        })
    }

    /// Checks that each table has the room it needs.
    pub(super) fn room(&mut self, growths: &[Growth]) -> Result<(), String> {
        // The tables of each sheet as they will be.
        let mut after: HashMap<usize, Vec<(Range, usize)>> = HashMap::new();
        for (i, t) in self.book.tables.iter().enumerate() {
            after.entry(t.sheet).or_default().push((t.range, i));
        }
        for g in growths.iter().filter(|g| !g.repeats) {
            for t in after.entry(g.sheet).or_default() {
                if t.1 == g.table {
                    t.0.r2 = g.bottom();
                }
            }
        }
        let mut above: HashMap<usize, Above> = HashMap::new();
        // Repeated rows have made their room.
        for g in growths.iter().filter(|g| !g.repeats) {
            let Some(sheet) = self.sheets[g.sheet].as_ref() else {
                continue;
            };
            let table = self.book.tables[g.table].name.clone();
            let mut filled_rows = Range {
                r1: g.start,
                r2: g.start + g.rows - 1,
                ..g.old
            };
            if g.by > 0 {
                filled_rows.r2 = g.bottom();
            }
            let rows = sheet.rows_in(filled_rows);
            let hidden = rows.iter().any(|r| r.hidden);
            self.work = self.work.saturating_add(rows.len() as u64);
            let ready = self.problems.len();
            if g.by > 0 {
                self.has_room(g, &table, &after[&g.sheet], &mut above)?;
            }
            if self.problems.len() > ready {
                continue;
            }
            if hidden {
                self.warn(
                    &g.path,
                    format!("the table \"{table}\" gets content in rows that are hidden"),
                    None,
                );
            }
            if self.book.tables[g.table].filter.is_some()
                && !self.refiltered.contains(&table.to_lowercase())
            {
                self.warn(
                    &g.path,
                    format!("the table \"{table}\" is filtered; the new rows are shown whatever they hold"),
                    Some("set the filter again with \"filter\" of the table in the same change".into()),
                );
            }
        }
        Ok(())
    }

    /// Checks that a table has the room it needs below it.
    fn has_room(
        &mut self,
        g: &Growth,
        table: &str,
        after: &[(Range, usize)],
        above: &mut HashMap<usize, Above>,
    ) -> Result<(), String> {
        {
            let Some(sheet) = self.sheets[g.sheet].as_ref() else {
                return Ok(());
            };
            let taken = g.taken();
            let hint = || {
                Some(format!(
                    "the table needs the empty cells {} below it",
                    range_text(taken)
                ))
            };
            self.work = self
                .work
                .saturating_add(sheet.merges.len() as u64 + self.arrays.len() as u64)
                .saturating_add(u64::from(g.by) + after.len() as u64);
            if self.work > MAX_WORK {
                return Err(
                    "the workbook has too many tables, merged cells and array formulas to add rows"
                        .into(),
                );
            }
            let full = sheet
                .rows_in(taken)
                .iter()
                .flat_map(|r| sheet.cells_in(r, taken.c1, taken.c2))
                .find(|c| c.formula.is_some() || filled(c))
                .map(|c| CellRef::new(c.row, c.col));
            if let Some(at) = full {
                self.err(
                    &g.path,
                    format!("{at}, below the table \"{table}\", is not empty; Heseb adds rows only where they have room"),
                    hint(),
                );
                return Ok(());
            }
            let moving = Range {
                r1: if g.totals() { g.old.r2 } else { taken.r1 },
                ..taken
            };
            if let Some((other, _)) = after
                .iter()
                .find(|(r, i)| *i != g.table && r.overlaps(&moving))
            {
                let message = format!(
                    "the table \"{table}\" would run into the table in {}",
                    range_text(*other)
                );
                self.err(&g.path, message, hint());
                return Ok(());
            }
            if let Some(m) = sheet.merges.iter().find(|m| m.overlaps(&moving)) {
                let message = format!(
                    "the table \"{table}\" would run into the merged cells {}",
                    range_text(*m)
                );
                self.err(&g.path, message, hint());
                return Ok(());
            }
            let array = self
                .arrays
                .iter()
                .filter(|(k, _)| k.0 == g.sheet)
                .map(|(_, r)| *r)
                .chain(self.wide.iter().filter(|w| w.0 == g.sheet).map(|w| w.1))
                .filter(|r| r.overlaps(&moving))
                .min_by_key(|r| (r.r1, r.c1));
            if let Some(r) = array {
                let message = format!(
                    "the table \"{table}\" would run into the cells {} that one formula fills",
                    range_text(r)
                );
                self.err(&g.path, message, None);
                return Ok(());
            }
            self.around(g, table, above)
        }
    }

    /// What lies above the cells of a sheet.
    pub(super) fn above(&mut self, si: usize) -> Result<Above, String> {
        let part = self.book.sheets[si].part.clone();
        let mut out = Above::default();
        // A part may be named again and again.
        let mut seen: HashSet<String> = HashSet::new();
        for (_, kind, target) in relationships(&mut self.book.pkg, &part)? {
            if !self.book.pkg.has(&target) || !seen.insert(target.clone()) {
                continue;
            }
            if self.work > MAX_WORK {
                return Err("the workbook is too large to add rows to its tables".into());
            }
            let bad = |e: crate::xml::XmlError| format!("the part {target} cannot be read: {e}");
            if kind.ends_with("/comments") || kind.ends_with("/threadedComment") {
                let text = self.book.pkg.read_text(&target)?;
                self.work = self.work.saturating_add(text.len() as u64 / 8);
                let mut r = Reader::new(&text);
                while let Some((t, _)) = r.next_token().map_err(bad)? {
                    if let Token::Start { name, attrs, .. } = t {
                        if matches!(local(name), "comment" | "threadedComment") {
                            out.notes
                                .extend(attr(attrs, "ref").and_then(|v| CellRef::parse(&v)));
                        }
                    }
                }
            } else if kind.ends_with("/drawing") {
                let text = self.book.pkg.read_text(&target)?;
                self.work = self.work.saturating_add(text.len() as u64 / 8);
                if let Some(sheet) = self.sheets[si].as_ref() {
                    out.things.extend(anchors(&text, sheet).map_err(bad)?);
                }
            }
        }
        // The cells data tables put their inputs into.
        if let Some(sheet) = self.sheets[si].as_ref() {
            for c in &sheet.cells {
                let Some(f) = &c.formula else {
                    continue;
                };
                if !matches!(f.kind, FormulaKind::DataTable { .. }) {
                    continue;
                }
                let tag = sheet.slice(f.span);
                if let Ok(Some((Token::Start { attrs, .. }, _))) = Reader::new(tag).next_token() {
                    for k in ["r1", "r2"] {
                        out.inputs
                            .extend(attr(attrs, k).and_then(|v| CellRef::parse(&v)));
                    }
                }
            }
        }
        Ok(out)
    }

    /// What lies over the cells the table takes, and what hangs on its
    /// totals.
    fn around(
        &mut self,
        g: &Growth,
        table: &str,
        above: &mut HashMap<usize, Above>,
    ) -> Result<(), String> {
        let all = match above.entry(g.sheet) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => e.insert(self.above(g.sheet)?),
        };
        self.work = self
            .work
            .saturating_add((all.notes.len() + all.things.len() + all.inputs.len()) as u64);
        let moving = |list: &[CellRef]| list.iter().copied().find(|c| g.moves(c.row, c.col));
        if let Some(at) = moving(&all.notes) {
            self.err(
                &g.path,
                format!("{at} in the totals row of the table \"{table}\" has a note, which Heseb cannot move"),
                None,
            );
        }
        if let Some(at) = moving(&all.inputs) {
            self.err(
                &g.path,
                format!("a data table puts its inputs into {at} in the totals row of the table \"{table}\", which would move"),
                None,
            );
        }
        let over = all.things.iter().filter(|r| r.overlaps(&g.taken())).count();
        if over > 0 {
            self.warn(
                &g.path,
                format!(
                    "{over} chart(s) or picture(s) lie over the new rows of the table \"{table}\""
                ),
                Some("leave more room below the table, or put them beside it".into()),
            );
        }
        Ok(())
    }

    /// Makes the tables longer, with the new rows still empty, and lets
    /// everything that names their cells follow.
    /// `keep` says that instructions hold formulas, which are compared with
    /// those of the file as they were.
    pub(super) fn grow(&mut self, growths: &[Growth], keep: bool) -> Result<(), String> {
        let follow = Follow::growing(&self.book, growths, self.work);
        if follow.by_sheet.is_empty() {
            return Ok(());
        }
        for si in 0..self.sheets.len() {
            let Some(sheet) = self.sheets[si].as_ref() else {
                continue;
            };
            let name = &self.book.sheets[si].name;
            let bad = |e: String| format!("the sheet \"{name}\" cannot be changed: {e}");
            let writes = sheet_writes(&follow, sheet, si).map_err(bad)?;
            let text = if writes.is_empty() {
                None
            } else {
                Some(patch::rewrite_sheet(sheet, &writes).map_err(bad)?)
            };
            let rules = sheet_rules(&follow, text.as_deref().unwrap_or(&sheet.text), si)
                .map_err(|e| bad(e.to_string()))?;
            if let Some(new) = rules.or(text) {
                let part = self.book.sheets[si].part.clone();
                let cells = sheet.cells.len();
                self.book.pkg.write(&part, new.into_bytes());
                let old = self.sheets[si].replace(self.book.sheet_again(si, cells)?);
                if let Some(old) = old.filter(|_| keep) {
                    self.before.insert(si, old);
                }
            }
        }
        self.grow_names(&follow)?;
        self.grow_tables(&follow)?;
        self.grow_parts(&follow)?;
        if follow.work.get() > MAX_WORK {
            return Err("the workbook is too large to add rows to its tables".into());
        }
        self.work = follow.work.get();
        self.wider_rules.extend(follow.wider.take());
        self.tell(&follow);
        self.members.clear();
        self.arrays.clear();
        self.wide.clear();
        self.index_arrays()
    }

    /// Lets formulas of the instructions follow the tables as if they had
    /// been in the file: all so far, or after that those of the new rows.
    /// They name cells as these stood before, and are compared with the
    /// formulas next to them as those were before.
    pub(super) fn adopt(&mut self, follow: &Follow<'_>, rows: bool) {
        if follow.by_sheet.is_empty() {
            return;
        }
        let mut new: Vec<(Key, Expr)> = Vec::new();
        let mut masters: Option<(usize, HashMap<u32, (CellRef, Option<Expr>)>)> = None;
        let keys: Vec<Key> = if rows {
            self.fresh.iter().copied().collect()
        } else {
            self.ops.keys().copied().collect()
        };
        for key in keys {
            let Some(SetOp {
                body: Body::Formula(e),
                ..
            }) = self.ops.get(&key)
            else {
                continue;
            };
            let (si, row, col) = key;
            let Some(sheet) = self.before.get(&si).or(self.sheets[si].as_ref()) else {
                continue;
            };
            if masters.as_ref().is_none_or(|m| m.0 != si) {
                masters = Some((si, shared_formulas(sheet)));
            }
            let masters = masters.as_ref().map(|m| &m.1);
            let size = |e: &Expr| {
                let mut n = 0u64;
                e.walk(|_| n += 1);
                n
            };
            // The same references in a formula next to it. `None` goes on to
            // the next cell.
            let there = |row: u32, col: u32| -> Option<Option<Vec<Area>>> {
                let k = (si, row, col);
                if let Some(op) = self.ops.get(&k) {
                    // One that was carried on into a new row says nothing.
                    if op.look.is_some() && !self.fresh.contains(&k) {
                        return None;
                    }
                    let Body::Formula(now) = &op.body else {
                        return None;
                    };
                    let o = self.said.get(&k).unwrap_or(now);
                    follow.spend(size(e) + size(o));
                    return Some(alike(e, o));
                }
                // Where the cell stood.
                let mut from = row;
                for g in follow.at(si).iter().map(|g| &follow.growths[*g]) {
                    if row > g.last && row <= g.bottom() && col >= g.old.c1 && col <= g.old.c2 {
                        if !(g.totals() && row == g.bottom()) {
                            return None;
                        }
                        from = g.old.r2;
                    }
                }
                let o = sheet.cell(from, col)?;
                o.formula.as_ref()?;
                let o = formula_of(o, masters?);
                // It was read or copied for this.
                follow.spend(size(e) + 4 * o.as_ref().map_or(1, size));
                Some(o.and_then(|o| alike(e, &o)))
            };
            let next: RefCell<Vec<(Way, Option<Vec<Area>>)>> = RefCell::new(Vec::new());
            let mut own = follow.at(si).iter().map(|g| &follow.growths[*g]);
            let own = own
                .find(|g| rows && g.claims(si, row, col))
                .map(|g| NewRow {
                    row,
                    start: g.start,
                    cols: (g.old.c1, g.old.c2),
                });
            let spot = |g: &Growth, i: usize, a: &Area| {
                if g.sheet == si && own.is_some_and(|own| own.run(a)) {
                    return Spot {
                        free: false,
                        ..Spot::FREE
                    };
                }
                let mut next = next.borrow_mut();
                let mut look = |way: Way| {
                    if !next.iter().any(|n| n.0 == way) {
                        let other = way
                            .cells(row, col)
                            .take_while(|_| follow.spend(1 + follow.at(si).len() as u64))
                            .find_map(|(row, col)| there(row, col));
                        next.push((way, other.flatten()));
                    }
                    let found = next.iter().find(|n| n.0 == way);
                    found.and_then(|n| n.1.as_ref()?.get(i).copied())
                };
                let inside = g.sheet == si && a.range.c1 <= col && a.range.c2 >= col;
                Spot {
                    own: inside.then_some(row),
                    ..follow.spot(g, a, key, &mut look)
                }
            };
            if let Some(e) = follow.expr(e, Some(si), false, &spot) {
                new.push((key, e));
            }
            if !follow.spend(1 + follow.at(si).len() as u64) {
                return;
            }
        }
        for (key, e) in new {
            if let Some(op) = self.ops.get_mut(&key) {
                let old = std::mem::replace(&mut op.body, Body::Formula(Arc::new(e)));
                if let (Body::Formula(old), false) = (old, rows) {
                    self.said.insert(key, old);
                }
            }
        }
        if rows {
            self.before.clear();
            self.said.clear();
        }
    }

    /// Says what could not follow.
    pub(super) fn tell(&mut self, follow: &Follow<'_>) {
        let Counts {
            beside,
            unread,
            loose,
            alone,
            wide,
            part,
            print,
            cut,
            first,
            rules,
        } = follow.counts.get();
        let such = follow.stays.get().map_or_else(String::new, |k| {
            format!(", such as that in {}", self.place(k))
        });
        let grows = if follow.growths.iter().all(|g| g.repeats) {
            "rows that are repeated"
        } else {
            "a table that grows"
        };
        let among = if follow.growths.iter().all(|g| g.repeats) {
            "some of which are repeated"
        } else {
            "some of which belong to a table that grows"
        };
        let (wide_text, loose_text) = if follow.insert.is_some() {
            (
                "name cells of several sheets, on one of which they have moved; they stay as they are".to_owned(),
                "name cells that have moved without \"$\" and are used in several rows; not all of those rows mean the same cells as before".to_owned(),
            )
        } else {
            (
                format!(
                    "name whole rows, {among}, or cells of several sheets; they stay as they are"
                ),
                format!(
                    "name the rows of {grows} without \"$\"; they mean other cells for every cell and stay as they are"
                ),
            )
        };
        if beside > 0 {
            self.warn(
                "",
                format!("{beside} reference(s) name cells of {grows} together with cells beside it; they stay as they are"),
                Some("name the table in the formula, such as Sales[Amount]".into()),
            );
        }
        if wide > 0 {
            self.warn("", format!("{wide} reference(s) {wide_text}"), None);
        }
        if loose > 0 {
            self.warn(
                "",
                format!(
                    "{loose} reference(s) in rules, names and formulas of columns {loose_text}"
                ),
                Some("fix the rows with \"$\", such as B$2:B$9".into()),
            );
        }
        if alone > 0 {
            self.warn(
                "",
                format!("{alone} reference(s) name one cell in the only row of a table that grows; they stay with that cell"),
                Some("to name the whole column, write Sales[Amount]".into()),
            );
        }
        if part > 0 {
            self.warn(
                "",
                format!("{part} reference(s) name some of several rows that are repeated together{such}; they stay with the first of them"),
                Some("add up a column over all the rows of the block, such as D5:D6 if rows 5 to 6 are repeated".into()),
            );
        }
        if print > 0 {
            self.warn(
                "",
                format!("{print} part(s) of a print area divide rows that are repeated together; all copies are printed with the part that ends them"),
                Some("let the parts begin and end where the repeated rows do".into()),
            );
        }
        if cut > 0 {
            self.warn(
                "",
                format!("{cut} reference(s) begin inside of several rows that are repeated together{such}; they take in the other copies as a whole"),
                Some("let them begin with the first of these rows, or below them".into()),
            );
        }
        if first > 0 {
            self.warn(
                "",
                format!("{first} reference(s) name cells of one row that is repeated{such}; they stay with the first copy"),
                Some("to take in all copies, name the cells of one column; a formula adds them up with SUM(D5)".into()),
            );
        }
        if rules > 0 {
            self.warn(
                "",
                format!("{rules} rule(s) hold for some of the repeated rows; the copies do not get them, because they would be too many"),
                Some("let each rule hold for all the rows that are repeated together".into()),
            );
        }
        if unread > 0 {
            self.warn(
                "",
                format!("{unread} formula(s) cannot be read; if they name cells that move, they do not follow them"),
                None,
            );
        }
    }

    /// The new content of the rows a table got.
    pub(super) fn fill(
        &mut self,
        g: &Growth,
        rows: &[EditRow],
        from: Option<&str>,
        between: bool,
        styles: &mut StyleBook,
    ) -> Result<(), String> {
        let columns = self.book.tables[g.table].columns.clone();
        let calculated = self.book.tables[g.table].calculated.clone();
        let table = self.book.tables[g.table].name.clone();
        self.no_insert_row(g)?;
        // What the last row of data hands on: its looks and its formulas.
        let mut looks: Vec<Option<u32>> = Vec::new();
        let mut formulas: Vec<Option<Carried>> = Vec::new();
        // The columns whose formula is there but cannot be carried on.
        let mut unread: Vec<bool> = Vec::new();
        let mut ended: Vec<bool> = Vec::new();
        {
            let Some(sheet) = self.sheets[g.sheet].as_ref() else {
                return Ok(());
            };
            let masters = shared_formulas(sheet);
            // The last formula of each column. A calculated column may hold
            // a value in its last row.
            let mut last: Vec<Option<&CellIx>> = vec![None; columns.len()];
            let mut open = calculated.iter().flatten().count();
            let data = Range {
                r1: g.first,
                r2: g.last,
                ..g.old
            };
            for row in sheet.rows_in(data).iter().rev() {
                if row.row < g.last && open == 0 {
                    break;
                }
                let cells = sheet.cells_in(row, g.old.c1, g.old.c2);
                self.work = self.work.saturating_add(1 + cells.len() as u64);
                if self.work > MAX_WORK {
                    return Err("the workbook is too large to add rows to its tables".into());
                }
                for c in cells.iter().filter(|c| c.formula.is_some()) {
                    let ci = (c.col - g.old.c1) as usize;
                    let of_column = calculated[ci].is_some();
                    if last[ci].is_none() && (of_column || row.row == g.last) {
                        last[ci] = Some(c);
                        open -= usize::from(of_column);
                    }
                }
            }
            let read = |c: &CellIx| formula_of(c, &masters);
            let name = self.book.sheets[g.sheet].name.to_lowercase();
            for (ci, calculated) in calculated.iter().enumerate() {
                let col = g.old.c1 + ci as u32;
                looks.push(sheet.cell(g.last, col).and_then(|c| c.style));
                // A value set in the last row ends what the column had there.
                let gone = calculated.is_none()
                    && self
                        .ops
                        .get(&(g.sheet, g.last, col))
                        .is_some_and(|op| !matches!(op.body, Body::Formula(_)));
                ended.push(gone);
                if gone {
                    formulas.push(None);
                    continue;
                }
                if let Some(f) = self.set_formula(g, col, calculated.is_some(), &name, &read) {
                    formulas.push(Some(f));
                    continue;
                }
                let of_cell = last[ci].and_then(|c| {
                    let f = c.formula.as_ref()?;
                    let e = read(c)?;
                    let array = matches!(f.kind, FormulaKind::Array { .. });
                    let more = attr(sheet.slice(c.attrs), "cm")
                        .filter(|_| array)
                        .and_then(|v| v.trim().parse().ok());
                    let by = neighbour(g, c.row);
                    let other = by
                        .and_then(|by| sheet.cell((i64::from(c.row) + by) as u32, col))
                        .and_then(read)
                        .and_then(|o| alike(&e, &o));
                    let keep = kept_places(&e, g, &name, other.as_deref(), by.unwrap_or(-1));
                    Some(Carried {
                        expr: e,
                        row: c.row,
                        keep,
                        source: Some(Source {
                            cell: Some((g.sheet, c.row, c.col)),
                            array,
                            more,
                        }),
                    })
                });
                formulas.push(of_cell.or_else(|| {
                    let e = parse_stored(calculated.as_deref()?.trim_start_matches('=')).ok()?;
                    // One that names cells by their place says nothing
                    // about which row it was written for.
                    fixed(&e).then(|| Carried {
                        expr: e,
                        row: g.last,
                        keep: Vec::new(),
                        source: Some(Source {
                            cell: None,
                            array: false,
                            more: None,
                        }),
                    })
                }));
            }
            for (ci, f) in formulas.iter().enumerate() {
                let col = g.old.c1 + ci as u32;
                let has = calculated[ci].is_some()
                    || sheet.cell(g.last, col).is_some_and(|c| c.formula.is_some());
                unread.push(has && f.is_none() && !ended[ci]);
            }
        }
        let shows: Vec<Shows> = looks
            .iter()
            .map(|l| styles.shows(&mut self.book, *l))
            .collect::<Result<_, _>>()?;
        let offset = if self.book.date1904 { 1462.0 } else { 0.0 };
        let mut by_name: HashMap<&str, usize> = HashMap::new();
        for (i, c) in columns.iter().enumerate() {
            by_name.entry(c.as_str()).or_insert(i);
        }
        for (ri, row) in rows.iter().enumerate() {
            if self.problems.len() >= 100 {
                return Ok(());
            }
            let path = match from {
                Some(data) => format!("/data/{}/{ri}", esc(data)),
                None => format!("{}/add/{ri}", g.path),
            };
            let mut given: Vec<Option<(&EditCellSpec, String)>> = vec![None; columns.len()];
            match row {
                EditRow::List(list) => {
                    if list.len() > columns.len() {
                        let message = format!(
                            "the row has {} cells, but the table has {} columns",
                            list.len(),
                            columns.len()
                        );
                        self.err(&path, message, None);
                        continue;
                    }
                    for (i, c) in list.iter().enumerate() {
                        let path = match from {
                            Some(_) => format!("{path}/{}", esc(&columns[i])),
                            None => format!("{path}/{i}"),
                        };
                        given[i] = Some((c, path));
                    }
                }
                EditRow::Map(map) => {
                    for (k, c) in map {
                        let path = format!("{path}/{}", esc(k));
                        let Some(&i) = by_name.get(k.as_str()) else {
                            let names: Vec<&str> = columns.iter().map(String::as_str).collect();
                            let hint = suggest(k, &names).or_else(|| {
                                let some: Vec<&str> = names.iter().take(30).copied().collect();
                                Some(format!("its columns are {}", some.join(", ")))
                            });
                            let message = format!("the table \"{table}\" has no column \"{k}\"");
                            self.err(&path, message, hint);
                            continue;
                        };
                        given[i] = Some((c, path));
                    }
                }
            }
            let at = g.start + ri as u32;
            for (ci, given) in given.into_iter().enumerate() {
                let col = g.old.c1 + ci as u32;
                let key = (g.sheet, at, col);
                let given = given.filter(|(c, _)| !matches!(c, EditCellSpec::Empty));
                // A cell with a look alone is one left out.
                let mut dressed = None;
                let given = match given {
                    Some((EditCellSpec::Full(c), path)) if c.only_look() => {
                        dressed = self.look_of(&c.style.0, &c.props, &path);
                        None
                    }
                    given => given,
                };
                // What an empty row of the file has already.
                let there = self.sheets[g.sheet]
                    .as_ref()
                    .filter(|_| at <= g.last)
                    .and_then(|s| s.cell(at, col));
                let own = there.is_some_and(|c| c.formula.is_some());
                let look = match there {
                    Some(c) => c.style,
                    None => looks[ci],
                };
                let mut op = match given {
                    Some((_, path)) if calculated[ci].is_some() => {
                        let message = format!(
                            "the column \"{}\" is calculated by its formula; leave its cell out or null",
                            columns[ci]
                        );
                        self.err(&path, message, None);
                        continue;
                    }
                    Some((spec, path)) => {
                        let Some(mut op) = self.spec(spec, &path) else {
                            continue;
                        };
                        if let Some(ins) = &self.inserted {
                            let old = op.clone();
                            let down = g.first - ins.before(g.sheet, g.first);
                            let new = NewRow {
                                row: at - down,
                                start: g.start - down,
                                cols: (g.old.c1, g.old.c2),
                            };
                            let sheet = &self.book.sheets[g.sheet].name;
                            op = ins.adopt(op, g.sheet);
                            // In between others a row of the file is meant.
                            if !between {
                                op = keep_runs(op, &old, new, down, sheet);
                            }
                        }
                        if matches!(op.body, Body::Formula(_)) {
                            self.fresh.insert(key);
                        }
                        // In a column of dates a text that is a date is one.
                        if let (Shows::Dates | Shows::Times, Body::Value(Value::Text(t))) =
                            (shows[ci], &op.body)
                        {
                            let times = shows[ci] == Shows::Times;
                            let time = date::parse_time(t);
                            let n = if times && t.contains(':') {
                                time.or_else(|| date::parse_duration(t))
                            } else if time.is_some() {
                                // Without a day it is no date.
                                None
                            } else {
                                date::parse_iso(t).map(|n| n - offset)
                            };
                            let (what, how) = if times {
                                ("time", "write times as \"14:30\"")
                            } else {
                                ("date", "write dates as \"2026-01-31\"")
                            };
                            match n {
                                Some(n) => op.body = Body::Value(Value::Num(n)),
                                None => self.warn(
                                    &path,
                                    format!(
                                        "the text is not a {what} and stays text in the {what} column \"{}\"",
                                        columns[ci]
                                    ),
                                    Some(how.into()),
                                ),
                            }
                        }
                        op
                    }
                    None if own && dressed.is_none() => continue,
                    None => {
                        let mut op = SetOp {
                            body: Body::Blank,
                            date: None,
                            path: Arc::from(path.as_str()),
                            look: None,
                            props: dressed,
                            from: None,
                        };
                        if let Some(f) = &formulas[ci] {
                            match f.down(i64::from(at) - i64::from(f.row)) {
                                Some(e) => {
                                    op.body = Body::Formula(Arc::new(e));
                                    op.from = f.source;
                                }
                                None => {
                                    let message = format!(
                                        "in this row the formula of the column \"{}\" would point outside the sheet",
                                        columns[ci]
                                    );
                                    self.err(&path, message, None);
                                    continue;
                                }
                            }
                        } else if unread[ci] {
                            let message = format!(
                                "Heseb cannot carry on the formula of the column \"{}\"",
                                columns[ci]
                            );
                            self.err(&path, message, None);
                            continue;
                        }
                        op
                    }
                };
                op.look = Some(look);
                self.set(key, op);
            }
        }
        Ok(())
    }

    /// The formula that the instructions set in the last row of data of a
    /// column. In a calculated column it counts if they set one in every row:
    /// a single one is an exception.
    fn set_formula(
        &self,
        g: &Growth,
        col: u32,
        calculated: bool,
        name: &str,
        read: &dyn Fn(&CellIx) -> Option<Expr>,
    ) -> Option<Carried> {
        let set = |row: u32| match &self.ops.get(&(g.sheet, row, col))?.body {
            Body::Formula(e) => Some(e),
            _ => None,
        };
        let e = set(g.last)?;
        if calculated && !(g.first..=g.last).all(|row| set(row).is_some()) {
            return None;
        }
        let by = neighbour(g, g.last);
        let other = by.and_then(|by| {
            let row = (i64::from(g.last) + by) as u32;
            match self.ops.get(&(g.sheet, row, col)) {
                Some(_) => alike(e, set(row)?),
                None => alike(e, &read(self.sheets[g.sheet].as_ref()?.cell(row, col)?)?),
            }
        });
        Some(Carried {
            expr: (**e).clone(),
            row: g.last,
            keep: kept_places(e, g, name, other.as_deref(), by.unwrap_or(-1)),
            source: None,
        })
    }

    /// A table with rows has no row waiting for its first content.
    fn no_insert_row(&mut self, g: &Growth) -> Result<(), String> {
        let part = self.book.tables[g.table].part.clone();
        let text = self.book.pkg.read_text(&part)?;
        let out = patch::map_elements(&text, &mut |at| {
            if at.depth > 0 {
                return Change::default();
            }
            let set = ["insertRow", "insertRowShift"]
                .into_iter()
                .filter(|k| attr(at.attrs, k).is_some_and(|v| !matches!(v.trim(), "0" | "false")));
            Change {
                attrs: set.map(|k| (k, "0".to_owned())).collect(),
                skip: true,
                ..Change::default()
            }
        })
        .map_err(|e| format!("the part {part} cannot be read: {e}"))?;
        if let Some(out) = out {
            self.book.pkg.write(&part, out.into_bytes());
        }
        Ok(())
    }

    pub(super) fn grow_names(&mut self, follow: &Follow<'_>) -> Result<(), String> {
        let new = |name: &str, refers: &str| {
            // Titles are the rows they were.
            if name.eq_ignore_ascii_case("_xlnm.Print_Titles") && follow.insert.is_none() {
                return None;
            }
            let print = name.eq_ignore_ascii_case("_xlnm.Print_Area")
                || name.eq_ignore_ascii_case("_xlnm._FilterDatabase");
            follow.text(refers, None, print, &|_, _, _| Spot {
                one: One::Name,
                single: true,
                ..Spot::FIXED
            })
        };
        let part = self.book.workbook_part.clone();
        let text = self.book.pkg.read_text(&part)?;
        let out = patch::map_elements(&text, &mut |at| {
            let name = (at.name == "definedName")
                .then(|| attr(at.attrs, "name"))
                .flatten();
            match (name, at.text) {
                (Some(n), Some(t)) => Change::text(new(&n, &unescape(t))),
                _ => Change::default(),
            }
        })
        .map_err(|e| format!("the part {part} cannot be read: {e}"))?;
        if let Some(out) = out {
            self.book.pkg.write(&part, out.into_bytes());
        }
        // Counted once only.
        let counts = follow.counts.get();
        for n in &mut self.book.names {
            if let Some(r) = new(&n.name, &n.refers) {
                n.refers = r;
            }
        }
        follow.counts.set(counts);
        Ok(())
    }

    pub(super) fn grow_tables(&mut self, follow: &Follow<'_>) -> Result<(), String> {
        let mut own: HashMap<usize, &Growth> = HashMap::new();
        for g in follow.growths.iter().filter(|g| g.by > 0) {
            own.insert(g.table, g);
        }
        for ti in 0..self.book.tables.len() {
            let (part, sheet) = (
                self.book.tables[ti].part.clone(),
                self.book.tables[ti].sheet,
            );
            let g = own.get(&ti).copied();
            let tall = self.book.tables[ti].range.rows();
            let text = self.book.pkg.read_text(&part)?;
            let out =
                patch::map_elements(&text, &mut |at| {
                    if let Some(g) = g {
                        let end = |v: &str| {
                            let mut r = Range::parse(v)?;
                            r.r2 = g.end(r.r1, r.r2)?;
                            Some(range_text(r))
                        };
                        match at.name {
                            "table" if at.depth == 0 => {
                                return Change::attr(
                                    "ref",
                                    range_text(Range {
                                        r2: g.bottom(),
                                        ..g.old
                                    }),
                                );
                            }
                            "autoFilter" | "sortState" | "sortCondition" => {
                                return match attr(at.attrs, "ref").and_then(|v| end(&v)) {
                                    Some(v) => Change::attr("ref", v),
                                    None => Change::default(),
                                };
                            }
                            _ => {}
                        }
                    }
                    let spot = match at.name {
                        "calculatedColumnFormula" => Spot::FIXED,
                        "totalsRowFormula" => Spot {
                            one: One::Totals,
                            ..Spot::FREE
                        },
                        _ => return Change::default(),
                    };
                    // A formula of a column is used in all its rows.
                    follow.height.set(if spot.free { 1 } else { tall });
                    Change::text(at.text.and_then(|t| {
                        follow.text(&unescape(t), Some(sheet), false, &|_, _, _| spot)
                    }))
                })
                .map_err(|e| format!("the part {part} cannot be read: {e}"))?;
            if let Some(out) = out {
                self.book.pkg.write(&part, out.into_bytes());
            }
            let t = &mut self.book.tables[ti];
            // Counted once only.
            let counts = follow.counts.get();
            follow.height.set(tall);
            for f in t.calculated.iter_mut().flatten() {
                if let Some(new) = follow.text(f, Some(sheet), false, &|_, _, _| Spot::FIXED) {
                    *f = new;
                }
            }
            follow.counts.set(counts);
            if let Some(g) = g {
                t.range.r2 = g.bottom();
                if let Some(f) = &mut t.filter {
                    f.r2 = g.end(f.r1, f.r2).unwrap_or(f.r2);
                }
            }
        }
        Ok(())
    }

    /// Charts, shapes that show a cell, and the sources of pivot tables.
    pub(super) fn grow_parts(&mut self, follow: &Follow<'_>) -> Result<(), String> {
        let typed = self.typed_parts()?;
        let names: Vec<String> = self
            .book
            .pkg
            .names()
            .filter(|n| {
                let n = n.to_ascii_lowercase();
                typed.contains(&n)
                    || n.ends_with(".xml")
                        && DATA_PARTS.iter().any(|d| n.contains(d))
                        && !n.contains("records")
            })
            .map(str::to_owned)
            .collect();
        for part in names {
            let text = self.book.pkg.read_text(&part)?;
            let all = |_: &Growth, _: usize, _: &Area| Spot::FREE;
            let out = patch::map_elements(&text, &mut |at| match at.name {
                // The second one keeps all the cells of a chart that leaves
                // some out.
                "f" | "sqref" => {
                    let data = DATA.contains(&at.around)
                        || matches!(at.parent, "strDim" | "numDim" | "fullRef" | "levelRef")
                        || at.parent == "formulaRef" && at.path.iter().any(|n| DATA.contains(n));
                    let one = if data { One::Data } else { One::Other };
                    Change::text(at.text.and_then(|t| {
                        follow.text(&unescape(t), None, false, &|_, _, _| Spot {
                            one,
                            ..Spot::FREE
                        })
                    }))
                }
                "sp" => match attr(at.attrs, "textlink")
                    .filter(|v| !v.is_empty())
                    .and_then(|v| follow.text(&v, None, false, &all))
                {
                    Some(v) => Change::attr("textlink", v),
                    None => Change::default(),
                },
                "worksheetSource" | "rangeSet" => {
                    let sheet = attr(at.attrs, "sheet")
                        .and_then(|s| follow.sheets.get(&s.to_lowercase()).copied());
                    let range = attr(at.attrs, "ref").and_then(|v| Range::parse(&v));
                    let (Some(sheet), Some(range)) = (sheet, range) else {
                        return Change::default();
                    };
                    // A source in another file.
                    if at.attrs.contains(":id=") {
                        return Change::default();
                    }
                    let area = Expr::Ref(crate::formula::ast::Ref {
                        sheet: None,
                        area: Area {
                            kind: AreaKind::Range,
                            range,
                            abs: [false; 4],
                        },
                    });
                    match follow.expr(&area, Some(sheet), false, &all) {
                        Some(Expr::Ref(r)) => Change::attr("ref", range_text(r.area.range)),
                        _ => Change::default(),
                    }
                }
                _ => Change::default(),
            })
            .map_err(|e| format!("the part {part} cannot be read: {e}"))?;
            if let Some(out) = out {
                self.book.pkg.write(&part, out.into_bytes());
            }
        }
        self.grow_controls(follow)
    }

    /// The parts that hold charts, drawings and sources of pivot tables, by
    /// what the file says they are, in small letters.
    pub(super) fn typed_parts(&mut self) -> Result<HashSet<String>, String> {
        let part = "[Content_Types].xml";
        let text = self.book.pkg.read_text(part)?;
        let mut out = HashSet::new();
        let mut r = Reader::new(&text);
        while let Some((t, _)) = r
            .next_token()
            .map_err(|e| format!("the part {part} cannot be read: {e}"))?
        {
            let Token::Start { name, attrs, .. } = t else {
                continue;
            };
            if local(name) != "Override" {
                continue;
            }
            if let (Some(name), Some(kind)) = (attr(attrs, "PartName"), attr(attrs, "ContentType"))
            {
                let kind = kind.to_ascii_lowercase();
                if [
                    "drawingml.chart+xml",
                    "ms-office.chartex+xml",
                    "officedocument.drawing+xml",
                    "pivotcachedefinition+xml",
                ]
                .iter()
                .any(|k| kind.ends_with(k))
                {
                    out.insert(name.trim_start_matches('/').to_ascii_lowercase());
                }
            }
        }
        Ok(out)
    }

    /// Lists and fields to fill in on a sheet: the cells they take their
    /// choices from and put the answer into.
    fn grow_controls(&mut self, follow: &Follow<'_>) -> Result<(), String> {
        for si in 0..self.book.sheets.len() {
            let home = self.book.sheets[si].part.clone();
            let mut seen: HashSet<String> = HashSet::new();
            for (_, kind, part) in relationships(&mut self.book.pkg, &home)? {
                let old = kind.ends_with("/vmlDrawing");
                if !(old || kind.ends_with("/ctrlProp"))
                    || !self.book.pkg.has(&part)
                    || !seen.insert(part.clone())
                {
                    continue;
                }
                let text = self.book.pkg.read_text(&part)?;
                // Several sheets may name the same part.
                if !follow.spend(text.len() as u64 / 8) {
                    return Err("the workbook is too large to add rows to its tables".into());
                }
                if !text.contains("Fmla") && !text.contains("fmla") {
                    continue;
                }
                let out = patch::map_elements(&text, &mut |at| match at.name {
                    "FmlaRange" | "FmlaLink" | "FmlaTxbx" | "FmlaPict" | "FmlaGroup" => {
                        Change::text(at.text.and_then(|t| follow.target(&unescape(t), Some(si))))
                    }
                    "formControlPr" => {
                        let set = ["fmlaRange", "fmlaLink", "fmlaTxbx", "fmlaGroup"]
                            .into_iter()
                            .filter_map(|k| {
                                let v = follow.target(&attr(at.attrs, k)?, Some(si))?;
                                Some((k, v))
                            });
                        Change {
                            attrs: set.collect(),
                            ..Change::default()
                        }
                    }
                    _ => Change::default(),
                });
                match out {
                    Ok(Some(out)) => self.book.pkg.write(&part, out.into_bytes()),
                    Ok(None) => {}
                    // The old form need not be in good order.
                    Err(_) if old => follow.count(|c| c.unread += 1),
                    Err(e) => return Err(format!("the part {part} cannot be read: {e}")),
                }
            }
        }
        Ok(())
    }
}

/// What lies above the cells of a sheet, and what else hangs on single
/// cells of it.
#[derive(Debug, Default)]
pub(super) struct Above {
    /// The cells with notes.
    pub(super) notes: Vec<CellRef>,
    /// The cells under charts, pictures and shapes.
    pub things: Vec<Range>,
    /// The cells data tables put their inputs into.
    pub(super) inputs: Vec<CellRef>,
}

/// A formula that new rows take over.
struct Carried {
    expr: Expr,
    /// The row it stands in.
    row: u32,
    /// Which of its references name the same cells in every row.
    keep: Vec<bool>,
    /// `None` for one that the instructions set.
    source: Option<Source>,
}

impl Carried {
    /// The formula some rows farther down. `None` if it leaves the sheet.
    fn down(&self, rows: i64) -> Option<Expr> {
        let mut out = self.expr.clone();
        let mut ok = true;
        let mut index = 0usize;
        out.walk_mut(&mut |e| {
            if let Expr::Ref(r) = e {
                if !self.keep.get(index).copied().unwrap_or(false) {
                    match r.area.shifted(rows, 0) {
                        Some(a) => r.area = a,
                        None => ok = false,
                    }
                }
                index += 1;
            }
        });
        ok.then_some(out)
    }
}

/// Which references of a formula in a row of data name the same cells in
/// every row though `$` does not say so: those the row next to it has as
/// well and, where nothing can be compared, the totals and the whole data of
/// the table. `sheet` is the name of the sheet in small letters.
fn kept_places(e: &Expr, g: &Growth, sheet: &str, other: Option<&[Area]>, by: i64) -> Vec<bool> {
    let mut out = Vec::new();
    e.walk(|e| {
        let Expr::Ref(r) = e else {
            return;
        };
        let a = &r.area;
        let here = match &r.sheet {
            None => true,
            Some(SheetRef::One(s)) => s.to_lowercase() == sheet,
            Some(SheetRef::Span(..)) => false,
        };
        let keep = match next_to(a, other.and_then(|o| o.get(out.len())), by) {
            NextTo::Same => true,
            NextTo::Along => false,
            NextTo::Unknown => {
                let (r, o) = (&a.range, &g.old);
                let inside = here && r.c1 >= o.c1 && r.c2 <= o.c2;
                let totals = g.totals() && r.r1 == g.bottom() && r.r2 == g.bottom();
                let whole = a.kind == AreaKind::Range
                    && r.r1 <= g.first
                    && r.r2 >= g.last + g.by
                    && r.r1 < r.r2
                    && a.abs[1] == a.abs[3];
                inside && (totals || whole)
            }
        };
        out.push(keep);
    });
    out
}

/// The new rows of a table, as a formula in one of them sees them.
#[derive(Debug, Clone, Copy)]
struct NewRow {
    /// The row of the formula, and the first of the new ones.
    row: u32,
    start: u32,
    /// The columns of the table.
    cols: (u32, u32),
}

impl NewRow {
    /// Whether a range goes from a fixed row above the new ones down to the
    /// own one, as a running total does, or to a new one before it. It means
    /// the rows as they stand in the end.
    const fn run(&self, a: &Area) -> bool {
        let r = &a.range;
        let inside = r.c1 >= self.cols.0 && r.c2 <= self.cols.1;
        matches!(a.kind, AreaKind::Range)
            && a.abs[1]
            && !a.abs[3]
            && r.r1 < r.r2
            && (r.r2 == self.row
                || inside && r.r1 < self.start && r.r2 >= self.start && r.r2 < self.row)
    }
}

/// The content of a new row after rows were put in, which moved the table
/// down by `down`. Its running totals reach to the same new rows as in `old`.
/// `new` is the row as `old` sees it, `sheet` the name of its sheet.
fn keep_runs(mut op: SetOp, old: &SetOp, new: NewRow, down: u32, sheet: &str) -> SetOp {
    if let (Body::Formula(now), Body::Formula(old)) = (&mut op.body, &old.body) {
        let sheet = sheet.to_lowercase();
        let mut ends: Vec<Option<(Option<u32>, u32)>> = Vec::new();
        old.walk(|e| {
            if let Expr::Ref(r) = e {
                let here = match &r.sheet {
                    None => true,
                    Some(SheetRef::One(s)) => s.to_lowercase() == sheet,
                    Some(SheetRef::Span(..)) => false,
                };
                // One that begins in a new row keeps that as well.
                let old = &r.area.range;
                let first = (old.r1 >= new.start).then_some(old.r1 + down);
                ends.push((here && new.run(&r.area)).then_some((first, old.r2 + down)));
            }
        });
        if ends.iter().any(Option::is_some) {
            let mut ends = ends.into_iter();
            Arc::make_mut(now).walk_mut(&mut |e| {
                if let Expr::Ref(r) = e {
                    if let Some((first, end)) = ends.next().flatten() {
                        r.area.range.r1 = first.unwrap_or(r.area.range.r1);
                        r.area.range.r2 = end;
                    }
                }
            });
        }
    }
    op
}

/// The formula of a cell as it stands there.
pub(super) fn formula_of(
    c: &CellIx,
    masters: &HashMap<u32, (CellRef, Option<Expr>)>,
) -> Option<Expr> {
    let f = c.formula.as_ref()?;
    match &f.kind {
        FormulaKind::DataTable { .. } => None,
        FormulaKind::SharedMaster { group, .. } | FormulaKind::SharedUse { group } => {
            let (at, e) = masters.get(group)?;
            shift(
                e.as_ref()?,
                i64::from(c.row) - i64::from(at.row),
                i64::from(c.col) - i64::from(at.col),
            )
        }
        _ => parse_stored(&f.text).ok(),
    }
}

/// Whether a cell holds something of its own.
pub(super) fn filled(c: &CellIx) -> bool {
    c.value.is_some_and(|v| v.0 < v.1) || c.inline.as_deref().is_some_and(|t| !t.is_empty())
}

/// Where charts, drawings and the sources of pivot tables stand.
pub(super) const DATA_PARTS: [&str; 4] = ["/charts/", "/chartex/", "/drawings/", "/pivotcache/"];

/// The bytes of a drawing that make a pixel, in the unit of drawings.
const EMU: f64 = 9525.0;

/// The columns and the rows of a sheet of a file, in pixels.
fn steps(sheet: &SheetIndex) -> Result<(Steps, Steps), crate::xml::XmlError> {
    let number = |attrs: &str, k: &str| {
        attr(attrs, k)
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|n| (0.0..=10_000.0).contains(n))
    };
    let yes =
        |attrs: &str, k: &str| attr(attrs, k).is_some_and(|v| matches!(v.trim(), "1" | "true"));
    let pixels = |width: f64| (width * 7.0).round();
    let (mut width, mut height) = (64.0, 20.0);
    let mut cols: BTreeMap<u32, f64> = BTreeMap::new();
    // Columns are listed once each; a list that says more is not followed.
    let mut room = u64::from(4 * MAX_COLS);
    let mut r = Reader::new(&sheet.text);
    while let Some((t, _)) = r.next_token()? {
        let Token::Start { name, attrs, .. } = t else {
            continue;
        };
        match local(name) {
            "sheetData" => break,
            "sheetFormatPr" => {
                width = number(attrs, "defaultColWidth").map_or(width, pixels);
                height = number(attrs, "defaultRowHeight").map_or(height, |h| h / 0.75);
            }
            "col" => {
                let (Some(a), Some(b)) = (number(attrs, "min"), attr(attrs, "max")) else {
                    continue;
                };
                let b = b.trim().parse::<u32>().unwrap_or(0).min(MAX_COLS);
                let size = if yes(attrs, "hidden") {
                    0.0
                } else {
                    number(attrs, "width").map_or(width, pixels)
                };
                for c in (a as u32).max(1)..=b {
                    room = room.saturating_sub(1);
                    if room == 0 {
                        break;
                    }
                    cols.insert(c - 1, size);
                }
            }
            _ => {}
        }
    }
    let rows = sheet.rows.iter().map(|r| {
        let size = if r.hidden {
            0.0
        } else {
            number(sheet.slice(r.attrs), "ht").map_or(height, |h| h / 0.75)
        };
        (r.row, size)
    });
    Ok((
        Steps::new(width, cols.into_iter()),
        Steps::new(height, rows),
    ))
}

/// The cells under the things that lie above a sheet.
fn anchors(xml: &str, sheet: &SheetIndex) -> Result<Vec<Range>, crate::xml::XmlError> {
    /// Where a thing lies: column, offset, row, offset for each corner, and
    /// its place and size.
    #[derive(Default)]
    struct Thing {
        from: [i64; 4],
        to: Option<[i64; 4]>,
        place: [i64; 2],
        size: [i64; 2],
    }
    let mut all: Vec<Thing> = Vec::new();
    let mut r = Reader::new(xml);
    let mut corner = None;
    // Whether the thing itself has begun.
    let mut inside = true;
    while let Some((t, _)) = r.next_token()? {
        let Token::Start { name, attrs, empty } = t else {
            continue;
        };
        let pair = |a: &str, b: &str| {
            [a, b].map(|k| {
                attr(attrs, k)
                    .and_then(|v| v.trim().parse::<i64>().ok())
                    .filter(|v| v.unsigned_abs() < 1 << 40)
                    .unwrap_or(0)
            })
        };
        match local(name) {
            "twoCellAnchor" | "oneCellAnchor" | "absoluteAnchor" if !empty => {
                corner = None;
                inside = false;
                all.push(Thing::default());
            }
            _ if inside => {}
            "from" => corner = Some(false),
            "to" => corner = Some(true),
            "pos" => {
                if let Some(t) = all.last_mut() {
                    t.place = pair("x", "y");
                }
            }
            "ext" => {
                if let Some(t) = all.last_mut() {
                    t.size = pair("cx", "cy");
                }
            }
            n @ ("col" | "colOff" | "row" | "rowOff") if !empty => {
                let (Some(to), Some(t)) = (corner, all.last_mut()) else {
                    continue;
                };
                let i = ["col", "colOff", "row", "rowOff"]
                    .iter()
                    .position(|k| *k == n)
                    .unwrap_or(0);
                let v = r.text()?.trim().parse::<i64>().ok();
                let v = v.filter(|v| v.unsigned_abs() < 1 << 40).unwrap_or(0);
                if to {
                    t.to.get_or_insert([0; 4])[i] = v;
                } else {
                    t.from[i] = v;
                }
            }
            "graphicFrame" | "pic" | "sp" | "grpSp" | "cxnSp" | "contentPart"
            | "AlternateContent" => inside = true,
            _ => {}
        }
    }
    let mut sizes: Option<(Steps, Steps)> = None;
    let mut out = Vec::with_capacity(all.len());
    for t in all {
        let n = |v: i64| u32::try_from(v).unwrap_or(0);
        if let Some(to) = t.to {
            // An end at the very edge of a cell does not cover it.
            let end = |from: i64, to: i64, off: i64| {
                let (a, b) = (n(from), n(to));
                if off <= 0 && b > a { b - 1 } else { b.max(a) }
            };
            out.push(Range {
                r1: n(t.from[2]),
                c1: n(t.from[0]),
                r2: end(t.from[2], to[2], to[3]),
                c2: end(t.from[0], to[0], to[1]),
            });
            continue;
        }
        let (cols, rows) = match &sizes {
            Some(s) => (&s.0, &s.1),
            None => {
                let s = sizes.insert(steps(sheet)?);
                (&s.0, &s.1)
            }
        };
        let span = |steps: &Steps, cell: i64, off: i64, place: i64, size: i64, count: u32| {
            let start = steps.start(n(cell).min(count)) + (off as f64 + place as f64) / EMU;
            let end = start + size as f64 / EMU;
            let first = steps.at(start, count);
            (first, steps.at(end - 0.01, count).max(first))
        };
        let (c1, c2) = span(cols, t.from[0], t.from[1], t.place[0], t.size[0], MAX_COLS);
        let (r1, r2) = span(rows, t.from[2], t.from[3], t.place[1], t.size[1], MAX_ROWS);
        out.push(Range { r1, c1, r2, c2 });
    }
    Ok(out)
}

/// The cells of a sheet that change when tables grow: the totals rows that
/// move, and the formulas that follow.
fn sheet_writes(
    follow: &Follow<'_>,
    sheet: &SheetIndex,
    si: usize,
) -> Result<BTreeMap<(u32, u32), Write>, String> {
    let here = follow.at(si);
    let with_totals: Vec<&Growth> = here
        .iter()
        .map(|g| &follow.growths[*g])
        .filter(|g| g.totals())
        .collect();
    let moves = |c: &CellIx| with_totals.iter().find(|g| g.moves(c.row, c.col)).copied();
    let masters = shared_formulas(sheet);
    // Without a table that grows here, only formulas that name another
    // sheet can change.
    let mut near: HashSet<u32> = HashSet::new();
    if here.is_empty() {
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
        let e = formula_of(c, &masters);
        if let Some(e) = &e {
            let mut n = 0u64;
            e.walk(|_| n += 1);
            follow.nodes.set(follow.nodes.get() + n);
        }
        if follow.nodes.get() > 2 * MAX_NODES || !follow.spend(1 + here.len() as u64) {
            return Err("its formulas are too long to follow tables that grow".into());
        }
        Ok(e)
    };
    // The formula a cell has, and the one it gets if that is another.
    let follows = |c: &CellIx, whole: bool| -> Result<Option<Expr>, String> {
        let Some(f) = &c.formula else {
            return Ok(None);
        };
        match &f.kind {
            FormulaKind::DataTable { .. } => return Ok(None),
            FormulaKind::SharedMaster { group, .. } | FormulaKind::SharedUse { group }
                if near.contains(group) =>
            {
                return Ok(None);
            }
            FormulaKind::Normal | FormulaKind::Array { .. }
                if here.is_empty() && !f.text.contains('!') =>
            {
                return Ok(None);
            }
            _ => {}
        }
        let Some(e) = read(c)? else {
            if whole {
                return Err(format!(
                    "{} shares its formula with other cells, and there it names cells outside the sheet",
                    CellRef::new(c.row, c.col)
                ));
            }
            follow.count(|c| c.unread += 1);
            return Ok(None);
        };
        // The same formula one row farther, by the distance. It is read only
        // if a reference asks for it.
        let next: RefCell<Vec<(Way, Option<Vec<Area>>)>> = RefCell::new(Vec::new());
        let failed: RefCell<Option<String>> = RefCell::new(None);
        let spot = |g: &Growth, i: usize, a: &Area| {
            let mut next = next.borrow_mut();
            let mut look = |way: Way| {
                if !next.iter().any(|n| n.0 == way) {
                    let other = way.cells(c.row, c.col).find_map(|(row, col)| {
                        sheet.cell(row, col).filter(|o| o.formula.is_some())
                    });
                    let other = other.and_then(|o| {
                        read(o).unwrap_or_else(|e| {
                            *failed.borrow_mut() = Some(e);
                            None
                        })
                    });
                    next.push((way, other.and_then(|o| alike(&e, &o))));
                }
                let found = next.iter().find(|n| n.0 == way);
                found.and_then(|n| n.1.as_ref()?.get(i).copied())
            };
            follow.spot(g, a, (si, c.row, c.col), &mut look)
        };
        follow.cell.set(Some((si, c.row, c.col)));
        let new = follow.expr(&e, Some(si), false, &spot);
        follow.cell.set(None);
        if let Some(e) = failed.take() {
            return Err(e);
        }
        Ok(new.or_else(|| whole.then_some(e)))
    };
    let group = |c: &CellIx| match c.formula.as_ref().map(|f| &f.kind) {
        Some(FormulaKind::SharedMaster { group, .. } | FormulaKind::SharedUse { group }) => {
            Some(*group)
        }
        _ => None,
    };
    // Cells share a formula only as long as it is the same for all.
    let mut apart: HashSet<u32> = HashSet::new();
    // What is to be said of the groups that stay together.
    let mut together: HashMap<u32, Counts> = HashMap::new();
    let mut new: BTreeMap<(u32, u32), Expr> = BTreeMap::new();
    for c in sheet.cells.iter().filter(|c| c.formula.is_some()) {
        let group = group(c);
        if group.is_some_and(|g| apart.contains(&g)) {
            continue;
        }
        let counts = follow.counts.get();
        let e = follows(c, false)?;
        match group {
            Some(g) if e.is_some() || moves(c).is_some() => {
                // It is looked at again with the rest of its group.
                follow.counts.set(counts);
                together.remove(&g);
                apart.insert(g);
            }
            Some(g) => {
                let more = follow.counts.replace(counts).since(counts);
                together.entry(g).or_default().add(more);
            }
            None => {
                if let Some(e) = e {
                    new.insert((c.row, c.col), e);
                }
            }
        }
    }
    for more in together.into_values() {
        follow.count(|c| c.add(more));
    }
    if apart
        .iter()
        .any(|g| !matches!(masters.get(g), Some((_, Some(_)))))
    {
        return Err("cells share a formula Heseb cannot read".into());
    }
    let mut out = BTreeMap::new();
    for c in &sheet.cells {
        let key = (c.row, c.col);
        let e = match group(c) {
            Some(g) if apart.contains(&g) => follows(c, true)?,
            _ => new.remove(&key),
        };
        let to = moves(c);
        if e.is_none() && to.is_none() {
            continue;
        }
        let at = CellRef::new(c.row + to.map_or(0, |g| g.by), c.col);
        if to.is_some() {
            out.entry(key).or_insert(Write::Gone);
        }
        let xml = cell_again(sheet, c, at, e.as_ref().map(printed).as_deref());
        follow.bytes.set(follow.bytes.get() + xml.len());
        if follow.bytes.get() > super::MAX_NEW_BYTES {
            return Err("its formulas are too long to follow tables that grow".into());
        }
        out.insert((at.row, at.col), Write::Raw(xml));
    }
    Ok(out)
}

/// Whether a reference in a row ends with that row and means it: one row
/// of cells, or all from a fixed one down to it.
const fn up_to(a: &Area, row: u32) -> bool {
    a.range.r2 == row && (a.range.r1 == row || a.abs[1]) && !a.abs[3]
}

/// The elements of a chart that hold its data.
const DATA: [&str; 5] = ["cat", "val", "xVal", "yVal", "bubbleSize"];

/// The elements of a sheet without rules.
const CELLS: [&str; 4] = ["sheetData", "sheetViews", "cols", "mergeCells"];
const RULES: [&str; 2] = ["conditionalFormatting", "dataValidation"];

/// For each rule of a sheet the cells it holds for, if it says so only at
/// its end, as newer ones do.
pub(super) fn later_lists(xml: &str) -> Result<Vec<Option<String>>, crate::xml::XmlError> {
    let mut later: Vec<Option<String>> = Vec::new();
    if xml.contains("sqref>") {
        patch::map_elements(xml, &mut |at| {
            if at.depth == 1 && CELLS.contains(&at.name) {
                return Change::skip();
            }
            if RULES.contains(&at.name) {
                later.push(None);
            } else if at.name == "sqref" && at.parent != "sparkline" {
                if let (Some(l), Some(t)) = (later.last_mut(), at.text) {
                    *l = Some(unescape(t).into_owned());
                }
            }
            Change::default()
        })?;
    }
    Ok(later)
}

/// The rules, links and sparklines of a sheet after tables have grown.
fn sheet_rules(
    follow: &Follow<'_>,
    xml: &str,
    si: usize,
) -> Result<Option<String>, crate::xml::XmlError> {
    let mut later = later_lists(xml)?.into_iter();
    // A rule of several rows means other cells in each of them.
    let mut rule = Spot::FREE;
    let mut wider = false;
    patch::map_elements(xml, &mut |at| {
        if at.depth == 1 && CELLS.contains(&at.name) {
            return Change::skip();
        }
        let sparkline = at.parent == "sparkline";
        match at.name {
            "conditionalFormatting" | "dataValidation" | "protectedRange" | "ignoredError" => {
                let own = attr(at.attrs, "sqref").map(std::borrow::Cow::into_owned);
                let list = if RULES.contains(&at.name) {
                    own.clone().or(later.next().flatten())
                } else {
                    own.clone()
                };
                let list = list.unwrap_or_default();
                let new = follow.places(&list, si, false);
                wider = new
                    .as_deref()
                    .is_some_and(|n| cells_of(n) > cells_of(&list));
                rule = if same_row(&list) && new.as_deref().is_none_or(same_row) {
                    Spot::FREE
                } else {
                    Spot::FIXED
                };
                match new.filter(|_| own.is_some()) {
                    Some(v) => Change::attr("sqref", v),
                    None => Change::default(),
                }
            }
            // The cells a filter hides rows of, as the name behind it says.
            "autoFilter" | "sortState" | "sortCondition" => {
                let new = attr(at.attrs, "ref").and_then(|v| {
                    let mut r = Range::parse(&v)?;
                    let here = follow.at(si);
                    if !follow.spend(1 + here.len() as u64) {
                        return None;
                    }
                    let mut here = here.iter().map(|g| &follow.growths[*g]);
                    r.r2 = here.find_map(|g| g.down_to(&r))?;
                    Some(range_text(r))
                });
                match new {
                    Some(v) => Change::attr("ref", v),
                    None => Change::default(),
                }
            }
            "sparklineGroup" => {
                wider = false;
                rule = Spot::FREE;
                Change::default()
            }
            "hyperlink" => {
                let mut c = Change::default();
                let place = attr(at.attrs, "ref").and_then(|l| follow.places(&l, si, true));
                c.attrs.extend(place.map(|v| ("ref", v)));
                let to = attr(at.attrs, "location").and_then(|l| follow.target(&l, Some(si)));
                c.attrs.extend(to.map(|v| ("location", v)));
                c
            }
            "controlPr" => {
                let mut c = Change::default();
                for k in ["linkedCell", "listFillRange"] {
                    let v = attr(at.attrs, k).and_then(|l| follow.target(&l, Some(si)));
                    c.attrs.extend(v.map(|v| (k, v)));
                }
                c
            }
            "cfvo" => {
                let scale = attr(at.attrs, "type").is_some_and(|t| !matches!(&*t, "min" | "max"));
                let v = attr(at.attrs, "val").filter(|v| scale && wider && !v.trim().is_empty());
                if let Some(v) = v {
                    follow.wider.borrow_mut().insert((si, v.into_owned()));
                }
                let new = attr(at.attrs, "val")
                    .and_then(|v| follow.text(&v, Some(si), false, &|_, _, _| rule));
                match new {
                    Some(v) => Change::attr("val", v),
                    None => Change::default(),
                }
            }
            "sqref" => Change::text(
                at.text
                    .and_then(|t| follow.places(&unescape(t), si, sparkline)),
            ),
            "formula" | "formula1" | "formula2" | "f" => {
                if let Some(t) = at.text.filter(|_| wider) {
                    let t = unescape(t).into_owned();
                    follow.wider.borrow_mut().insert((si, t));
                }
                let spot = if sparkline {
                    Spot {
                        one: One::Row,
                        ..Spot::FREE
                    }
                } else {
                    rule
                };
                Change::text(
                    at.text
                        .and_then(|t| follow.text(&unescape(t), Some(si), false, &|_, _, _| spot)),
                )
            }
            _ => Change::default(),
        }
    })
}
