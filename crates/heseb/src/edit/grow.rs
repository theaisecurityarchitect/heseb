//! Rows added to the tables of an existing workbook.
//!
//! A table grows downwards, into cells that are empty. Its totals row moves
//! down, and whatever names all the data rows of the table by place, such
//! as `B2:B9`, names the new rows as well: formulas, defined names, rules
//! for looks and input, charts, sparklines and the sources of pivot tables.

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use super::patch::{self, Change, Write, cell_again};
use super::styles::StyleBook;
use super::{
    Body, EditCellSpec, EditRow, EditTable, Key, MAX_NODES, MAX_WORK, SetOp, Source, Work, esc,
    fixed, shared_formulas, shift,
};
use crate::addr::{CellRef, MAX_ROWS, Range};
use crate::book::{CellIx, FormulaKind, SheetIndex, relationships};
use crate::date;
use crate::decode::suggest;
use crate::formula::ast::{Area, AreaKind, Dialect, Expr, Printer, SheetRef};
use crate::formula::functions::file_prefix;
use crate::formula::{Value, parse};
use crate::xml::{Reader, Token, attr, local, unescape};

/// How a table grows.
#[derive(Debug, Clone)]
pub(super) struct Growth {
    /// The table, as an index.
    pub table: usize,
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

/// Which references follow a table that grows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// All.
    All,
    /// Those whose rows are fixed with `$`. The others mean other cells for
    /// every cell that uses the formula, such as a sum up to the own row.
    Fixed,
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

    /// Whether a cell stands in the rows of data.
    const fn in_data(&self, row: u32, col: u32) -> bool {
        row >= self.first && row <= self.last && col >= self.old.c1 && col <= self.old.c2
    }

    /// The cells after the last row of the table that it takes.
    const fn taken(&self) -> Range {
        Range {
            r1: self.old.r2 + 1,
            c1: self.old.c1,
            r2: self.bottom(),
            c2: self.old.c2,
        }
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

    /// The rows a reference names after the table has grown. `None` if they
    /// stay the same.
    fn rows(&self, a: &Area, mode: Mode) -> Option<(u32, u32)> {
        let r = &a.range;
        let free = |fixed: bool| mode == Mode::All || fixed;
        if self.by == 0 {
            return None;
        }
        if self.totals() && r.r1 == self.old.r2 && r.r2 == self.old.r2 {
            return (free(a.abs[1]) && (a.kind == AreaKind::Cell || free(a.abs[3])))
                .then_some((r.r1 + self.by, r.r2 + self.by));
        }
        // A reference to some of the rows keeps to those.
        if a.kind == AreaKind::Cell || (r.r1 > self.first && r.r2 == self.last) {
            return None;
        }
        let end = self.end(r.r1, r.r2)?;
        free(a.abs[3]).then_some((r.r1, end))
    }
}

/// Follows tables that grow, in everything that names cells by place.
struct Follow<'g> {
    growths: &'g [Growth],
    /// The tables that grow, by sheet.
    by_sheet: HashMap<usize, Vec<usize>>,
    /// The sheets by name in small letters.
    sheets: HashMap<String, usize>,
    /// References that name cells of a table together with cells beside it.
    beside: Cell<usize>,
    /// Formulas that cannot be read.
    unread: Cell<usize>,
    work: Cell<u64>,
}

impl Follow<'_> {
    fn spend(&self, n: u64) -> bool {
        self.work.set(self.work.get().saturating_add(n));
        self.work.get() <= MAX_WORK
    }

    fn at(&self, sheet: usize) -> &[usize] {
        self.by_sheet.get(&sheet).map_or(&[], Vec::as_slice)
    }

    /// A formula after the tables have grown. `None` if it stays the same.
    fn expr(
        &self,
        e: &Expr,
        home: Option<usize>,
        print: bool,
        mode: &dyn Fn(&Growth) -> Mode,
    ) -> Option<Expr> {
        let mut out: Option<Expr> = None;
        let mut index = 0usize;
        let mut new: Vec<(usize, Area)> = Vec::new();
        e.walk(|e| {
            let Expr::Ref(r) = e else {
                return;
            };
            let i = index;
            index += 1;
            let (sheet, span) = match &r.sheet {
                None => (home, false),
                Some(SheetRef::One(s)) => (self.sheets.get(&s.to_lowercase()).copied(), false),
                Some(SheetRef::Span(a, _)) => (self.sheets.get(&a.to_lowercase()).copied(), true),
            };
            let Some(sheet) = sheet else {
                return;
            };
            if span || !matches!(r.area.kind, AreaKind::Cell | AreaKind::Range) {
                return;
            }
            let here = self.at(sheet);
            if !self.spend(1 + here.len() as u64) {
                return;
            }
            let a = r.area;
            for g in here.iter().map(|g| &self.growths[*g]) {
                let (c1, c2) = (a.range.c1, a.range.c2);
                if c2 < g.old.c1 || c1 > g.old.c2 {
                    continue;
                }
                if print {
                    // What is printed takes in all of the table.
                    let o = &g.old;
                    let whole =
                        c1 <= o.c1 && c2 >= o.c2 && a.range.r1 <= o.r1 && a.range.r2 >= o.r2;
                    if whole && a.range.r2 < g.bottom() {
                        let mut a = a;
                        a.range.r2 = g.bottom();
                        new.push((i, a));
                        return;
                    }
                    continue;
                }
                let Some((r1, r2)) = g.rows(&a, mode(g)) else {
                    continue;
                };
                if c1 < g.old.c1 || c2 > g.old.c2 {
                    self.beside.set(self.beside.get() + 1);
                    continue;
                }
                let mut a = a;
                a.range.r1 = r1;
                a.range.r2 = r2;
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
    fn text(
        &self,
        text: &str,
        home: Option<usize>,
        print: bool,
        mode: &dyn Fn(&Growth) -> Mode,
    ) -> Option<String> {
        let body = text.trim();
        let body = body.strip_prefix('=').unwrap_or(body);
        if body.is_empty() || !self.spend(body.len() as u64 / 8) {
            return None;
        }
        // Only a formula on the sheet itself names its cells without it.
        if !body.contains('!') && home.is_none_or(|s| self.at(s).is_empty()) {
            return None;
        }
        if body.len() > 4 * crate::formula::parse::MAX_FORMULA_LEN {
            self.unread.set(self.unread.get() + 1);
            return None;
        }
        match parse(body) {
            Ok(e) => self.expr(&e, home, print, mode).map(|e| printed(&e)),
            Err(_) => {
                self.unread.set(self.unread.get() + 1);
                None
            }
        }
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
            let Some(mut r) = Range::parse(word) else {
                out.push(word.to_owned());
                continue;
            };
            if !self.spend(1 + here.len() as u64) {
                return None;
            }
            let old = r;
            let mut more: Vec<Range> = Vec::new();
            for g in here.iter().map(|g| &self.growths[*g]) {
                if g.by == 0 || old.c2 < g.old.c1 || old.c1 > g.old.c2 {
                    continue;
                }
                let within = old.c1 >= g.old.c1 && old.c2 <= g.old.c2;
                if g.totals() && old.r1 == g.old.r2 && old.r2 == g.old.r2 {
                    if within {
                        r.r1 += g.by;
                        r.r2 += g.by;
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
            if r == old {
                out.push(word.to_owned());
            } else {
                out.push(range_text(r));
            }
            out.extend(more.into_iter().map(range_text));
        }
        changed.then(|| out.join(" "))
    }

    /// Whether all the cells of a list stand in totals rows that move.
    fn all_move(&self, list: &str, sheet: usize) -> bool {
        let here = self.at(sheet);
        !list.trim().is_empty()
            && !here.is_empty()
            && list.split_ascii_whitespace().all(|w| {
                self.spend(here.len() as u64)
                    && Range::parse(w).is_some_and(|r| {
                        r.r1 == r.r2
                            && here.iter().any(|g| {
                                self.growths[*g].moves(r.r1, r.c1)
                                    && self.growths[*g].moves(r.r1, r.c2)
                            })
                    })
            })
    }
}

fn printed(e: &Expr) -> String {
    Printer {
        dialect: Dialect::File,
        this_table: None,
        prefix: &file_prefix,
    }
    .print(e)
}

/// A range as a file writes it.
fn range_text(r: Range) -> String {
    if r.area() == 1 {
        r.first().to_string()
    } else {
        format!("{}:{}", r.first(), r.last())
    }
}

/// The cell a key names after the tables have grown.
pub(super) fn moved(growths: &[Growth], key: Key) -> Key {
    match growths
        .iter()
        .find(|g| g.sheet == key.0 && g.moves(key.1, key.2))
    {
        Some(g) => (key.0, key.1 + g.by, key.2),
        None => key,
    }
}

impl Work<'_, '_> {
    /// The tables the instructions add rows to.
    pub(super) fn growths(&mut self, tables: &BTreeMap<String, EditTable>) -> Vec<Growth> {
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
            if rows == 0 {
                continue;
            }
            let width = u64::from(self.book.tables[table].range.cols());
            if (rows as u64).saturating_mul(width) > self.limits.cells {
                let message = format!("the new rows have more than {} cells", self.limits.cells);
                self.err(&path, message, None);
                continue;
            }
            out.extend(self.growth(table, rows, name, &path));
        }
        out
    }

    /// How a table grows by rows, if it can.
    fn growth(&mut self, table: usize, rows: usize, key: &str, path: &str) -> Option<Growth> {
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
        for row in sheet
            .rows_in(Range {
                r1: first,
                r2: last,
                ..t.range
            })
            .iter()
            .rev()
            .map(Some)
            .chain([None])
        {
            let Some(row) = row else {
                start = first;
                break;
            };
            let cells = sheet.cells_in(row, t.range.c1, t.range.c2);
            let formulas = cells.iter().filter(|c| c.formula.is_some()).count();
            let holds = |c: &&CellIx| c.formula.is_none() && filled(c);
            if formulas == width || cells.iter().any(|c| holds(&c)) {
                start = row.row + 1;
                break;
            }
        }
        // Columns that are all formulas leave nothing to fill in.
        let free = (last + 1 - start) as usize;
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
        for g in growths {
            for t in after.entry(g.sheet).or_default() {
                if t.1 == g.table {
                    t.0.r2 = g.bottom();
                }
            }
        }
        for g in growths.iter().filter(|g| g.by > 0) {
            let Some(sheet) = self.sheets[g.sheet].as_ref() else {
                continue;
            };
            let table = self.book.tables[g.table].name.clone();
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
                .saturating_add(u64::from(g.by) + after[&g.sheet].len() as u64);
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
                continue;
            }
            let moving = Range {
                r1: if g.totals() { g.old.r2 } else { taken.r1 },
                ..taken
            };
            if let Some((other, _)) = after[&g.sheet]
                .iter()
                .find(|(r, i)| *i != g.table && r.overlaps(&moving))
            {
                let message = format!(
                    "the table \"{table}\" would run into the table in {}",
                    range_text(*other)
                );
                self.err(&g.path, message, hint());
                continue;
            }
            if let Some(m) = sheet.merges.iter().find(|m| m.overlaps(&moving)) {
                let message = format!(
                    "the table \"{table}\" would run into the merged cells {}",
                    range_text(*m)
                );
                self.err(&g.path, message, hint());
                continue;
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
                continue;
            }
            let hidden = sheet.rows_in(taken).iter().any(|r| r.hidden);
            let path = g.path.clone();
            if hidden {
                self.warn(
                    &path,
                    format!("some of the new rows of the table \"{table}\" stand in rows that are hidden"),
                    None,
                );
            }
            if self.book.tables[g.table].filter.is_some() {
                self.warn(
                    &path,
                    format!("the table \"{table}\" is filtered; the new rows are shown whatever they hold"),
                    Some("apply the filter again in Excel".into()),
                );
            }
            self.around(g, &table)?;
        }
        Ok(())
    }

    /// What lies over the cells the table takes, and notes on its totals.
    fn around(&mut self, g: &Growth, table: &str) -> Result<(), String> {
        let part = self.book.sheets[g.sheet].part.clone();
        let mut over = 0usize;
        for (_, kind, target) in relationships(&mut self.book.pkg, &part)? {
            if !self.book.pkg.has(&target) {
                continue;
            }
            let bad = |e: crate::xml::XmlError| format!("the part {target} cannot be read: {e}");
            if kind.ends_with("/comments") || kind.ends_with("/threadedComment") {
                let text = self.book.pkg.read_text(&target)?;
                let mut r = Reader::new(&text);
                let mut note = None;
                while let Some((t, _)) = r.next_token().map_err(bad)? {
                    if let Token::Start { name, attrs, .. } = t {
                        if matches!(local(name), "comment" | "threadedComment") {
                            note = attr(attrs, "ref")
                                .and_then(|v| CellRef::parse(&v))
                                .filter(|c| g.moves(c.row, c.col))
                                .or(note);
                        }
                    }
                }
                if let Some(at) = note {
                    self.err(
                        &g.path,
                        format!("{at} in the totals row of the table \"{table}\" has a note, which Heseb cannot move"),
                        None,
                    );
                }
            } else if kind.ends_with("/drawing") {
                let text = self.book.pkg.read_text(&target)?;
                over += anchors(&text)
                    .map_err(bad)?
                    .iter()
                    .filter(|r| r.overlaps(&g.taken()))
                    .count();
            }
        }
        if over > 0 {
            self.warn(
                &g.path.clone(),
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
    pub(super) fn grow(&mut self, growths: &[Growth]) -> Result<(), String> {
        let mut by_sheet: HashMap<usize, Vec<usize>> = HashMap::new();
        for (i, g) in growths.iter().enumerate().filter(|(_, g)| g.by > 0) {
            by_sheet.entry(g.sheet).or_default().push(i);
        }
        if by_sheet.is_empty() {
            return Ok(());
        }
        let mut sheets = HashMap::new();
        for (i, s) in self.book.sheets.iter().enumerate() {
            sheets.entry(s.name.to_lowercase()).or_insert(i);
        }
        let follow = Follow {
            growths,
            by_sheet,
            sheets,
            beside: Cell::new(0),
            unread: Cell::new(0),
            work: Cell::new(self.work),
        };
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
                self.sheets[si] = Some(self.book.sheet_again(si, cells)?);
            }
        }
        self.grow_names(&follow)?;
        self.grow_tables(&follow)?;
        self.grow_parts(&follow)?;
        if follow.work.get() > MAX_WORK {
            return Err("the workbook is too large to add rows to its tables".into());
        }
        self.work = follow.work.get();
        if follow.beside.get() > 0 {
            self.warn(
                "",
                format!(
                    "{} reference(s) name cells of a table that grows together with cells beside it; they stay as they are",
                    follow.beside.get()
                ),
                Some("name the table in the formula, such as Sales[Amount]".into()),
            );
        }
        if follow.unread.get() > 0 {
            self.warn(
                "",
                format!(
                    "{} formula(s) cannot be read; if they name cells of a table that grows, they do not follow it",
                    follow.unread.get()
                ),
                None,
            );
        }
        self.members.clear();
        self.arrays.clear();
        self.wide.clear();
        self.index_arrays()
    }

    /// The new content of the rows a table got.
    pub(super) fn fill(
        &mut self,
        g: &Growth,
        rows: &[EditRow],
        styles: &mut StyleBook,
    ) -> Result<(), String> {
        let columns = self.book.tables[g.table].columns.clone();
        let calculated = self.book.tables[g.table].calculated.clone();
        let table = self.book.tables[g.table].name.clone();
        // What the last row of data hands on: its looks and its formulas.
        let mut looks: Vec<Option<u32>> = Vec::new();
        let mut formulas: Vec<Option<(Arc<Expr>, u32, Source)>> = Vec::new();
        // The columns whose formula is there but cannot be carried on.
        let mut unread: Vec<bool> = Vec::new();
        {
            let Some(sheet) = self.sheets[g.sheet].as_ref() else {
                return Ok(());
            };
            let masters = shared_formulas(sheet);
            for (ci, calculated) in calculated.iter().enumerate() {
                let col = g.old.c1 + ci as u32;
                looks.push(sheet.cell(g.last, col).and_then(|c| c.style));
                // A calculated column may hold a value in its last row.
                let mut from = None;
                let top = if calculated.is_some() {
                    g.first
                } else {
                    g.last
                };
                for row in (top..=g.last).rev() {
                    from = sheet.cell(row, col).filter(|c| c.formula.is_some());
                    if from.is_some() {
                        break;
                    }
                }
                let of_cell = from.and_then(|c| {
                    let f = c.formula.as_ref()?;
                    let e = match &f.kind {
                        FormulaKind::DataTable { .. } => None,
                        FormulaKind::SharedMaster { group, .. }
                        | FormulaKind::SharedUse { group } => {
                            let (at, e) = masters.get(group)?;
                            shift(
                                e.as_ref()?,
                                i64::from(c.row) - i64::from(at.row),
                                i64::from(c.col) - i64::from(at.col),
                            )
                        }
                        _ => parse(&f.text).ok(),
                    }?;
                    let source = Source {
                        cell: Some((g.sheet, c.row, c.col)),
                        array: matches!(f.kind, FormulaKind::Array { .. }),
                    };
                    Some((Arc::new(e), c.row, source))
                });
                formulas.push(of_cell.or_else(|| {
                    let e = parse(calculated.as_deref()?.trim_start_matches('=')).ok()?;
                    // One that names cells by their place says nothing
                    // about which row it was written for.
                    let source = Source {
                        cell: None,
                        array: false,
                    };
                    fixed(&e).then(|| (Arc::new(e), g.last, source))
                }));
            }
            for (ci, f) in formulas.iter().enumerate() {
                let col = g.old.c1 + ci as u32;
                let has = calculated[ci].is_some()
                    || sheet.cell(g.last, col).is_some_and(|c| c.formula.is_some());
                unread.push(has && f.is_none());
            }
        }
        let dates: Vec<bool> = looks
            .iter()
            .map(|l| styles.shows_dates(&mut self.book, *l))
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
            let path = format!("{}/add/{ri}", g.path);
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
                        given[i] = Some((c, format!("{path}/{i}")));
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
                        // In a column of dates a text that is a date is one.
                        if let (true, Body::Value(Value::Text(t))) = (dates[ci], &op.body) {
                            let n = date::parse_iso(t)
                                .map(|n| n - offset)
                                .or_else(|| date::parse_time(t));
                            match n {
                                Some(n) => op.body = Body::Value(Value::Num(n)),
                                None => self.warn(
                                    &path,
                                    format!(
                                        "the text is not a date and stays text in the date column \"{}\"",
                                        columns[ci]
                                    ),
                                    Some("write dates as \"2026-01-31\"".into()),
                                ),
                            }
                        }
                        op
                    }
                    None if own => continue,
                    None => {
                        let mut op = SetOp {
                            body: Body::Blank,
                            date: None,
                            path: Arc::from(path.as_str()),
                            look: None,
                            from: None,
                        };
                        if let Some((e, row, source)) = &formulas[ci] {
                            match shift(e, i64::from(at) - i64::from(*row), 0) {
                                Some(e) => {
                                    op.body = Body::Formula(Arc::new(e));
                                    op.from = Some(*source);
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

    fn grow_names(&mut self, follow: &Follow<'_>) -> Result<(), String> {
        let new = |name: &str, refers: &str| {
            let print = name.eq_ignore_ascii_case("_xlnm.Print_Area");
            follow.text(refers, None, print, &|_| Mode::Fixed)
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
        let (beside, unread) = (follow.beside.get(), follow.unread.get());
        for n in &mut self.book.names {
            if let Some(r) = new(&n.name, &n.refers) {
                n.refers = r;
            }
        }
        follow.beside.set(beside);
        follow.unread.set(unread);
        Ok(())
    }

    fn grow_tables(&mut self, follow: &Follow<'_>) -> Result<(), String> {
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
            let text = self.book.pkg.read_text(&part)?;
            let out = patch::map_elements(&text, &mut |at| {
                if let Some(g) = g {
                    let end = |v: &str| {
                        let mut r = Range::parse(v)?;
                        r.r2 = g.end(r.r1, r.r2)?;
                        Some(range_text(r))
                    };
                    match at.name {
                        "table" if at.depth == 0 => {
                            let mut c = Change::attr(
                                "ref",
                                range_text(Range {
                                    r2: g.bottom(),
                                    ..g.old
                                }),
                            );
                            for k in ["insertRow", "insertRowShift"] {
                                if attr(at.attrs, k).is_some() {
                                    c.attrs.push((k, "0".into()));
                                }
                            }
                            return c;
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
                let mode = match at.name {
                    "calculatedColumnFormula" => Mode::Fixed,
                    "totalsRowFormula" => Mode::All,
                    _ => return Change::default(),
                };
                Change::text(
                    at.text
                        .and_then(|t| follow.text(&unescape(t), Some(sheet), false, &|_| mode)),
                )
            })
            .map_err(|e| format!("the part {part} cannot be read: {e}"))?;
            if let Some(out) = out {
                self.book.pkg.write(&part, out.into_bytes());
            }
            let t = &mut self.book.tables[ti];
            for f in t.calculated.iter_mut().flatten() {
                if let Some(new) = follow.text(f, Some(sheet), false, &|_| Mode::Fixed) {
                    *f = new;
                }
            }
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
    fn grow_parts(&mut self, follow: &Follow<'_>) -> Result<(), String> {
        let names: Vec<String> = self
            .book
            .pkg
            .names()
            .filter(|n| {
                let n = n.to_ascii_lowercase();
                n.ends_with(".xml")
                    && ["/charts/", "/chartex/", "/drawings/", "/pivotcache/"]
                        .iter()
                        .any(|d| n.contains(d))
                    && !n.contains("records")
            })
            .map(str::to_owned)
            .collect();
        for part in names {
            let text = self.book.pkg.read_text(&part)?;
            let all = |_: &Growth| Mode::All;
            let out = patch::map_elements(&text, &mut |at| match at.name {
                "f" => Change::text(
                    at.text
                        .and_then(|t| follow.text(&unescape(t), None, false, &all)),
                ),
                "sp" => match attr(at.attrs, "textlink")
                    .filter(|v| !v.is_empty())
                    .and_then(|v| follow.text(&v, None, false, &all))
                {
                    Some(v) => Change::attr("textlink", v),
                    None => Change::default(),
                },
                "worksheetSource" => {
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
        Ok(())
    }
}

/// Whether a cell holds something of its own.
fn filled(c: &CellIx) -> bool {
    c.value.is_some_and(|v| v.0 < v.1) || c.inline.as_deref().is_some_and(|t| !t.is_empty())
}

/// The cells under the things that lie above a sheet.
fn anchors(xml: &str) -> Result<Vec<Range>, crate::xml::XmlError> {
    let mut out: Vec<Range> = Vec::new();
    let mut r = Reader::new(xml);
    let mut corner = None;
    while let Some((t, _)) = r.next_token()? {
        let Token::Start { name, empty, .. } = t else {
            continue;
        };
        match local(name) {
            "twoCellAnchor" | "oneCellAnchor" if !empty => {
                corner = None;
                out.push(Range::cell(CellRef::new(u32::MAX, u32::MAX)));
            }
            "from" => corner = Some(false),
            "to" => corner = Some(true),
            n @ ("row" | "col" | "rowOff" | "colOff") if !empty => {
                let (Some(to), Some(a)) = (corner, out.last_mut()) else {
                    continue;
                };
                let v = r.text()?.trim().parse::<i64>().unwrap_or(0);
                let at = u32::try_from(v).unwrap_or(0);
                match (n, to) {
                    ("row", false) => (a.r1, a.r2) = (at, at),
                    ("col", false) => (a.c1, a.c2) = (at, at),
                    ("row", true) => a.r2 = at.max(a.r1),
                    ("col", true) => a.c2 = at.max(a.c1),
                    // An end at the very edge of a cell does not cover it.
                    ("rowOff", true) if v <= 0 && a.r2 > a.r1 => a.r2 -= 1,
                    ("colOff", true) if v <= 0 && a.c2 > a.c1 => a.c2 -= 1,
                    _ => {}
                }
            }
            "graphicFrame" | "pic" | "sp" | "grpSp" | "cxnSp" => corner = None,
            _ => {}
        }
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
    let moves = |c: &CellIx| {
        here.iter()
            .map(|g| &follow.growths[*g])
            .find(|g| g.moves(c.row, c.col))
    };
    let masters = shared_formulas(sheet);
    let mut nodes = 0u64;
    // The formula a cell has, and the one it gets if that is another.
    let mut follows = |c: &CellIx, whole: bool| -> Result<Option<Expr>, String> {
        let Some(f) = &c.formula else {
            return Ok(None);
        };
        let shared;
        let parsed;
        let e: &Expr = match &f.kind {
            FormulaKind::DataTable { .. } => return Ok(None),
            FormulaKind::SharedMaster { group, .. } | FormulaKind::SharedUse { group } => {
                let Some((from, Some(e))) = masters.get(group) else {
                    follow.unread.set(follow.unread.get() + 1);
                    return Ok(None);
                };
                let by = (
                    i64::from(c.row) - i64::from(from.row),
                    i64::from(c.col) - i64::from(from.col),
                );
                match shift(e, by.0, by.1) {
                    Some(e) => shared = e,
                    None => return Ok(None),
                }
                &shared
            }
            _ => {
                if here.is_empty() && !f.text.contains('!') {
                    return Ok(None);
                }
                match parse(&f.text) {
                    Ok(e) => parsed = e,
                    Err(_) => {
                        follow.unread.set(follow.unread.get() + 1);
                        return Ok(None);
                    }
                }
                &parsed
            }
        };
        e.walk(|_| nodes += 1);
        if nodes > 2 * MAX_NODES || !follow.spend(here.len() as u64) {
            return Err("its formulas are too long to follow tables that grow".into());
        }
        let new = follow.expr(e, Some(si), false, &|g| {
            if g.sheet == si && g.in_data(c.row, c.col) {
                Mode::Fixed
            } else {
                Mode::All
            }
        });
        Ok(new.or_else(|| whole.then(|| e.clone())))
    };
    let group = |c: &CellIx| match c.formula.as_ref().map(|f| &f.kind) {
        Some(FormulaKind::SharedMaster { group, .. } | FormulaKind::SharedUse { group }) => {
            Some(*group)
        }
        _ => None,
    };
    // Cells share a formula only as long as it is the same for all.
    let mut apart: HashSet<u32> = HashSet::new();
    let mut new: BTreeMap<(u32, u32), Expr> = BTreeMap::new();
    for c in sheet.cells.iter().filter(|c| c.formula.is_some()) {
        let group = group(c);
        if group.is_some_and(|g| apart.contains(&g)) {
            continue;
        }
        let e = follows(c, false)?;
        match group {
            Some(g) if e.is_some() || moves(c).is_some() => {
                apart.insert(g);
            }
            None => {
                if let Some(e) = e {
                    new.insert((c.row, c.col), e);
                }
            }
            _ => {}
        }
    }
    if apart
        .iter()
        .any(|g| !matches!(masters.get(g), Some((_, Some(_)))))
    {
        return Err("cells share a formula Heseb cannot read".into());
    }
    let mut out = BTreeMap::new();
    let mut bytes = 0usize;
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
        bytes += xml.len();
        if bytes > super::MAX_NEW_BYTES {
            return Err("its formulas are too long to follow tables that grow".into());
        }
        out.insert((at.row, at.col), Write::Raw(xml));
    }
    Ok(out)
}

/// The rules, links and sparklines of a sheet after tables have grown.
fn sheet_rules(
    follow: &Follow<'_>,
    xml: &str,
    si: usize,
) -> Result<Option<String>, crate::xml::XmlError> {
    // Whether the rule being read holds for totals rows only.
    let mut totals = false;
    patch::map_elements(xml, &mut |at| {
        if at.depth == 1 && matches!(at.name, "sheetData" | "sheetViews" | "cols" | "mergeCells") {
            return Change::skip();
        }
        let sparkline = at.parent == "sparkline";
        match at.name {
            "conditionalFormatting" | "dataValidation" | "protectedRange" | "ignoredError" => {
                let list = attr(at.attrs, "sqref");
                totals = list.as_deref().is_some_and(|l| follow.all_move(l, si));
                match list.and_then(|l| follow.places(&l, si, false)) {
                    Some(v) => Change::attr("sqref", v),
                    None => Change::default(),
                }
            }
            "hyperlink" => match attr(at.attrs, "ref").and_then(|l| follow.places(&l, si, true)) {
                Some(v) => Change::attr("ref", v),
                None => Change::default(),
            },
            "sqref" => Change::text(
                at.text
                    .and_then(|t| follow.places(&unescape(t), si, sparkline)),
            ),
            "formula" | "formula1" | "formula2" | "f" => {
                let mode = if sparkline || totals {
                    Mode::All
                } else {
                    Mode::Fixed
                };
                Change::text(
                    at.text
                        .and_then(|t| follow.text(&unescape(t), Some(si), false, &|_| mode)),
                )
            }
            _ => Change::default(),
        }
    })
}
