//! The cells of a workbook as the calculator sees them, and the order in
//! which formulas are calculated.
//!
//! The calculator never reaches outside the workbook: no files, no network,
//! no clock unless the caller hands one in. Every step is counted against a
//! budget, so hostile input cannot keep it busy for ever.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use super::ast::{ErrKind, Expr};
use super::eval::Cx;
use super::order;
use super::value::{AreaRef, Array, Value};
use super::written;
use crate::addr::{CellRef, MAX_COLS, MAX_ROWS, Range};
use crate::date;

/// Why the calculation of a formula stops before it has a value.
#[derive(Debug, Clone, PartialEq)]
pub enum Stop {
    /// Another formula must be calculated first.
    Need(u32),
    /// The value cannot be known here; the text says why.
    Unknown(String),
    /// The budget of steps or of time is used up.
    Budget,
    /// The result is this error.
    Err(ErrKind),
}

impl From<ErrKind> for Stop {
    fn from(e: ErrKind) -> Self {
        Self::Err(e)
    }
}

/// The result of a step of a calculation.
pub type R<T> = Result<T, Stop>;

/// The most cells one array may hold during a calculation.
pub const MAX_ARRAY_CELLS: usize = 1 << 20;

/// The most cells that the arrays a function works on hold together.
pub const MAX_HELD: usize = 10 * MAX_ARRAY_CELLS;

/// The most cells below the rows in use that a formula fills.
const MAX_REPEATED: usize = 100_000;

/// How the reason ends when a formula asks for the time and has no clock.
pub const NO_CLOCK: &str = ", and none was given";

/// A cell with content.
#[derive(Debug, Clone)]
pub struct Slot {
    /// The value: given, calculated or spilled into the cell.
    pub value: Value,
    /// The formula in the cell, as an index into the formulas.
    pub formula: Option<u32>,
    /// The formula whose result spilled into the cell.
    pub spill_of: Option<u32>,
}

/// The cells of one sheet.
#[derive(Debug, Clone, Default)]
pub struct SheetData {
    /// The name of the sheet.
    pub name: String,
    /// Cells by column, then by row.
    cols: BTreeMap<u32, crate::sorted::Sorted<u32, Slot>>,
    /// The number of rows in use.
    pub used_rows: u32,
    /// The number of columns in use.
    pub used_cols: u32,
    /// Formulas that may spill and are not calculated yet, by
    /// column, then by row.
    pending_spills: BTreeMap<u32, BTreeSet<(u32, u32)>>,
    /// Formulas whose result is not known and may fill cells, with all the
    /// cells it may fill at most.
    unsized_spills: Vec<(u32, Range)>,
    /// The rows that are not shown, and whether a filter hides them.
    /// `SUBTOTAL` and `AGGREGATE` leave such rows out.
    pub hidden_rows: HashMap<u32, bool>,
    /// The rows of merged ranges, by column and in rising order. No formula
    /// may fill one of their cells.
    merged: HashMap<u32, Vec<(u32, u32)>>,
}

impl SheetData {
    /// Notes the merged ranges, of which none overlaps another.
    pub fn merge(&mut self, merges: &[Range]) {
        for m in merges {
            for col in m.c1..=m.c2 {
                self.merged.entry(col).or_default().push((m.r1, m.r2));
            }
        }
        for rows in self.merged.values_mut() {
            rows.sort_unstable();
        }
    }

    /// Whether a range has a cell of a merged one.
    fn meets_merged(&self, r: &Range) -> bool {
        !self.merged.is_empty()
            && (r.c1..=r.c2).filter_map(|c| self.merged.get(&c)).any(|m| {
                let after = m.partition_point(|m| m.1 < r.r1);
                m.get(after).is_some_and(|m| m.0 <= r.r2)
            })
    }

    /// Notes a formula that may fill cells and is not calculated yet.
    fn wait(&mut self, cell: CellRef, f: u32) {
        let rows = self.pending_spills.entry(cell.col).or_default();
        rows.insert((cell.row, f));
    }

    fn wait_no_more(&mut self, cell: CellRef, f: u32) {
        if let Some(rows) = self.pending_spills.get_mut(&cell.col) {
            rows.remove(&(cell.row, f));
            if rows.is_empty() {
                self.pending_spills.remove(&cell.col);
            }
        }
    }

    /// Whether something stands in a cell that no result may cover.
    fn stands(slot: &Slot) -> bool {
        slot.formula.is_some() || slot.spill_of.is_none()
    }

    /// Tells each formula of unknown size that may fill a cell of a range,
    /// until `found` says that it is enough. Gives how many places were
    /// looked at.
    fn filled_by_unsized(&self, range: &Range, found: &mut dyn FnMut(u32) -> bool) -> u64 {
        let mut work = 0;
        for &(f, r) in &self.unsized_spills {
            work += 1;
            if !r.overlaps(range) {
                continue;
            }
            // A result fills a rectangle from its formula on. If it cannot
            // reach the nearest cell, it reaches none.
            let reach = Range {
                r2: r.r1.max(range.r1),
                c2: r.c1.max(range.c1),
                ..r
            };
            let free = !self.meets_merged(&reach)
                && self.cols.range(r.c1..=reach.c2).all(|(&col, rows)| {
                    rows.range(r.r1..=reach.r2).all(|(&row, slot)| {
                        work += 1;
                        (row, col) == (r.r1, r.c1) || !Self::stands(slot)
                    })
                });
            if free && !found(f) {
                break;
            }
        }
        work
    }

    /// The first formula of unknown size that may fill a cell of a range.
    fn first_unsized(&self, range: &Range) -> (Option<u32>, u64) {
        let mut first = None;
        let work = self.filled_by_unsized(range, &mut |f| {
            first = Some(f);
            false
        });
        (first, work)
    }

    /// The cell, if it has content.
    pub fn slot(&self, row: u32, col: u32) -> Option<&Slot> {
        self.cols.get(&col)?.get(&row)
    }

    fn put(&mut self, row: u32, col: u32, slot: Slot) {
        self.used_rows = self.used_rows.max(row + 1);
        self.used_cols = self.used_cols.max(col + 1);
        self.cols.entry(col).or_default().insert(row, slot);
    }

    /// The part of a range that can hold content.
    pub fn clip(&self, r: Range) -> Option<Range> {
        if self.used_rows == 0 || r.r1 >= self.used_rows || r.c1 >= self.used_cols {
            return None;
        }
        Some(Range {
            r1: r.r1,
            c1: r.c1,
            r2: r.r2.min(self.used_rows - 1),
            c2: r.c2.min(self.used_cols - 1),
        })
    }
}

/// A table as formulas refer to it.
#[derive(Debug, Clone)]
pub struct TableInfo {
    /// The name.
    pub name: String,
    /// The sheet it stands on.
    pub sheet: u32,
    /// All its cells, with the header and the totals row.
    pub range: Range,
    /// Whether the first row holds the headers.
    pub header: bool,
    /// Whether the last row holds totals.
    pub totals: bool,
    /// The names of the columns, from the left.
    pub columns: Vec<String>,
}

impl TableInfo {
    /// The data rows, or `None` if the table has none.
    pub fn data(&self) -> Option<Range> {
        let r1 = self.range.r1 + u32::from(self.header);
        let r2 = self.range.r2.checked_sub(u32::from(self.totals))?;
        (r1 <= r2).then_some(Range {
            r1,
            r2,
            ..self.range
        })
    }

    /// The index of a column by its name, without regard to case.
    pub fn column(&self, name: &str) -> Option<u32> {
        self.columns
            .iter()
            .position(|c| c.to_lowercase() == name.to_lowercase())
            .map(|i| i as u32)
    }
}

/// A defined name.
#[derive(Debug, Clone)]
pub struct NameDef {
    /// The name as written.
    pub name: String,
    /// What it stands for.
    pub expr: Arc<Expr>,
    /// The sheet it belongs to, or `None` for the whole workbook.
    pub scope: Option<u32>,
    /// Whether formulas can be calculated with it. What uses another is
    /// unknown.
    pub known: bool,
}

/// Cells read as empty that a formula may still fill.
#[derive(Debug, Clone, Default)]
struct Early {
    by: HashMap<u32, Vec<Range>>,
    len: usize,
}

impl Early {
    fn note(&mut self, f: u32, range: Range) {
        if self.len >= 100_000 {
            return;
        }
        let list = self.by.entry(f).or_default();
        if list.last() != Some(&range) {
            list.push(range);
            self.len += 1;
        }
    }

    fn overlaps(&self, f: u32, range: &Range) -> bool {
        self.by
            .get(&f)
            .is_some_and(|l| l.iter().any(|r| r.overlaps(range)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    New,
    Running,
    Done,
}

/// What became of a formula.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// Not calculated yet.
    Pending,
    /// The value. For a result of several cells, the value of the first.
    Value(Value),
    /// Heseb cannot calculate it; the text says why.
    Unknown(String),
}

/// A formula in a cell.
#[derive(Debug, Clone)]
pub struct Formula {
    /// The sheet.
    pub sheet: u32,
    /// The cell.
    pub cell: CellRef,
    /// The formula.
    pub expr: Arc<Expr>,
    /// The table whose rows the formula stands in, for `[@Column]`.
    pub table: Option<u32>,
    /// What became of it.
    pub outcome: Outcome,
    /// The cells its result fills, if more than its own.
    pub spill: Option<Range>,
    /// Whether it is part of a circle.
    pub circular: bool,
    state: State,
    may_spill: bool,
    /// Never calculated.
    opaque: bool,
    /// The cells its result has to fill, for an array formula of a file.
    fills: Option<Range>,
    /// What becomes of a result of several cells.
    single: Single,
    /// Whether the result is fitted to the cells it has to fill.
    fitted: bool,
}

/// What a formula does with a result of several cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Single {
    /// It fills the cells beside it.
    #[default]
    Fills,
    /// Its cell takes the first value: an array formula over one cell.
    First,
    /// Excel takes the value beside the cell, which is not followed here.
    Unknown,
}

impl Formula {
    /// Whether the result may fill more than one cell, so that the formula
    /// is stored as a dynamic array formula.
    pub const fn dynamic(&self) -> bool {
        self.may_spill
    }
}

/// A circle of formulas that need each other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Circle {
    /// The formulas on the circle, in order, as indexes.
    pub formulas: Vec<u32>,
}

/// The workbook as the calculator sees it.
#[derive(Debug, Default)]
pub struct Engine {
    /// The sheets.
    pub sheets: Vec<SheetData>,
    sheet_index: HashMap<String, u32>,
    /// The defined names, by lower-case name; names of a sheet as `sheet!name`.
    names: HashMap<String, NameDef>,
    /// Which of them may fill several cells, by key and sheet.
    spilling: RefCell<HashMap<(String, u32), bool>>,
    /// The tables.
    pub tables: Vec<TableInfo>,
    table_index: HashMap<String, u32>,
    /// The columns of each table by their names in lower case.
    column_index: Vec<HashMap<String, u32>>,
    /// The formulas.
    pub formulas: Vec<Formula>,
    /// The moment `NOW` and `TODAY` give, as a serial number. Without it
    /// formulas that ask for the time cannot be calculated.
    pub now: Option<f64>,
    /// The circles found.
    pub circles: Vec<Circle>,
    /// Steps taken.
    steps: Cell<u64>,
    /// The steps taken to find what reads some cells. They have a budget of
    /// their own, so that this is known also after a long calculation.
    asked: Cell<u64>,
    /// The most steps allowed.
    pub max_steps: u64,
    /// When the calculation must be over.
    pub deadline: Option<Instant>,
    /// Whether the budget ran out.
    pub out_of_budget: bool,
    /// Whether the workbook lets formulas in a circle run round it. What
    /// they give then is not known here.
    pub iterates: bool,
    /// Whether the workbook counts days from 1904.
    pub from_1904: bool,
    /// Formulas not calculated yet that may fill cells another formula has
    /// already read as empty, with those cells.
    early: RefCell<Early>,
    /// The pivot tables that are filled here. `None` while they are not
    /// known.
    pub pivots: Option<Vec<super::functions::pivot::PivotInfo>>,
    /// Whether the size of every result is known from the file, also of
    /// those that are not calculated.
    pub sizes_told: bool,
    /// The most cells that results may fill beside their formulas.
    pub max_filled: usize,
    /// How many they fill so far.
    filled: usize,
    /// Whether new formulas that reach out of the workbook are refused.
    pub closed: bool,
    /// What the new formulas use that reaches out, and how often.
    pub outside: RefCell<BTreeMap<&'static str, usize>>,
    /// The names of an existing workbook that reach out of it, as
    /// [`super::check::name_key`] writes them, and by which function.
    pub reaching: HashMap<String, &'static str>,
    /// Those that Heseb cannot read or that call what it does not know,
    /// and all that use them.
    pub unclear: HashSet<String>,
    /// The cells with a formula that is not known here, only its value.
    untold: HashMap<(u32, u32, u32), Option<Arc<Expr>>>,
    /// The last regular expression read, and whether without regard to case.
    pub(super) pattern: RefCell<Option<(String, bool, Arc<super::regex::Regex>)>>,
}

/// The default budget of steps.
pub const DEFAULT_MAX_STEPS: u64 = 400_000_000;

impl Engine {
    /// An empty workbook.
    pub fn new() -> Self {
        Self {
            max_steps: DEFAULT_MAX_STEPS,
            max_filled: 4 * MAX_ARRAY_CELLS,
            ..Self::default()
        }
    }

    /// Adds a sheet and gives its index.
    pub fn add_sheet(&mut self, name: &str) -> u32 {
        let idx = self.sheets.len() as u32;
        self.sheet_index.insert(name.to_lowercase(), idx);
        self.sheets.push(SheetData {
            name: name.to_owned(),
            ..SheetData::default()
        });
        idx
    }

    /// The index of a sheet by its name, without regard to case.
    pub fn sheet_by_name(&self, name: &str) -> Option<u32> {
        self.sheet_index.get(&name.to_lowercase()).copied()
    }

    /// Puts a value into a cell.
    pub fn set_value(&mut self, sheet: u32, cell: CellRef, value: Value) {
        if matches!(value, Value::Empty) {
            return;
        }
        self.sheets[sheet as usize].put(
            cell.row,
            cell.col,
            Slot {
                value,
                formula: None,
                spill_of: None,
            },
        );
    }

    /// Takes a value out of a cell that [`Self::set_value`] put there.
    pub fn clear_value(&mut self, sheet: u32, cell: CellRef) {
        if let Some(rows) = self.sheets[sheet as usize].cols.get_mut(&cell.col) {
            if rows.get(&cell.row).is_some_and(|s| s.formula.is_none()) {
                rows.remove(&cell.row);
            }
        }
    }

    /// Whether nothing stands in a range, be it a value or a formula.
    pub fn is_free(&self, sheet: u32, range: &Range) -> bool {
        let mut columns = self.sheets[sheet as usize].cols.range(range.c1..=range.c2);
        columns.all(|(_, rows)| rows.range(range.r1..=range.r2).next().is_none())
    }

    /// Puts a formula into a cell and gives its index.
    pub fn set_formula(
        &mut self,
        sheet: u32,
        cell: CellRef,
        expr: Arc<Expr>,
        table: Option<u32>,
    ) -> u32 {
        let idx = self.formulas.len() as u32;
        let may_spill = self.may_spill(&expr, sheet);
        self.formulas.push(Formula {
            sheet,
            cell,
            expr,
            table,
            outcome: Outcome::Pending,
            spill: None,
            circular: false,
            state: State::New,
            may_spill,
            opaque: false,
            fills: None,
            single: Single::Fills,
            fitted: false,
        });
        let s = &mut self.sheets[sheet as usize];
        if may_spill {
            s.wait(cell, idx);
        }
        s.put(
            cell.row,
            cell.col,
            Slot {
                value: Value::Empty,
                formula: Some(idx),
                spill_of: None,
            },
        );
        idx
    }

    /// Puts a formula into a cell that is not calculated: its value is
    /// unknown, and so is that of every formula that reads it. The text
    /// says why.
    pub fn set_opaque(&mut self, sheet: u32, cell: CellRef, why: &str) -> u32 {
        let idx = self.formulas.len() as u32;
        self.formulas.push(Formula {
            sheet,
            cell,
            expr: Arc::new(Expr::Error(ErrKind::Value)),
            table: None,
            outcome: Outcome::Unknown(why.to_owned()),
            spill: None,
            circular: false,
            state: State::Done,
            may_spill: false,
            opaque: true,
            fills: None,
            single: Single::Fills,
            fitted: false,
        });
        self.sheets[sheet as usize].put(
            cell.row,
            cell.col,
            Slot {
                value: Value::Empty,
                formula: Some(idx),
                spill_of: None,
            },
        );
        idx
    }

    /// Says that the result of a formula that is not calculated may fill
    /// cells, and that nobody knows which.
    pub fn may_fill(&mut self, f: u32) {
        self.formulas[f as usize].may_spill = true;
    }

    /// Puts an array formula of a file into its first cell. Its result has
    /// to fill `fills`, no more and no less; if it does not, it counts as
    /// unknown, and so do all the cells it fills.
    pub fn set_array(
        &mut self,
        sheet: u32,
        cell: CellRef,
        expr: Arc<Expr>,
        table: Option<u32>,
        fills: Range,
    ) -> u32 {
        let idx = self.set_formula(sheet, cell, expr, table);
        let f = &mut self.formulas[idx as usize];
        f.fills = Some(fills);
        f.may_spill = true;
        self.sheets[sheet as usize].wait(cell, idx);
        idx
    }

    /// The same for a formula entered into these very cells, as before there
    /// were formulas that spill: the result is fitted to them.
    pub fn set_fitted_array(
        &mut self,
        sheet: u32,
        cell: CellRef,
        expr: Arc<Expr>,
        table: Option<u32>,
        fills: Range,
    ) -> u32 {
        let idx = self.set_array(sheet, cell, expr, table, fills);
        self.formulas[idx as usize].fitted = true;
        idx
    }

    /// Puts an array formula of a file that stands in one cell there: of a
    /// result of several cells the cell shows the first.
    pub fn set_single_array(
        &mut self,
        sheet: u32,
        cell: CellRef,
        expr: Arc<Expr>,
        table: Option<u32>,
    ) -> u32 {
        self.set_one_cell(sheet, cell, expr, table, Single::First)
    }

    /// Puts a plain formula of a file into its cell. Such a formula never
    /// fills other cells; if its result has several values, Excel takes one
    /// by its place, and the result counts as unknown.
    pub fn set_plain(
        &mut self,
        sheet: u32,
        cell: CellRef,
        expr: Arc<Expr>,
        table: Option<u32>,
    ) -> u32 {
        self.set_one_cell(sheet, cell, expr, table, Single::Unknown)
    }

    fn set_one_cell(
        &mut self,
        sheet: u32,
        cell: CellRef,
        expr: Arc<Expr>,
        table: Option<u32>,
        single: Single,
    ) -> u32 {
        let idx = self.set_formula(sheet, cell, expr, table);
        let f = &mut self.formulas[idx as usize];
        f.single = single;
        f.may_spill = false;
        self.sheets[sheet as usize].wait_no_more(cell, idx);
        idx
    }

    /// The cells a formula was entered into: its own, or all that a fitted
    /// one fills.
    pub fn entered(&self, sheet: u32, cell: CellRef) -> Range {
        self.sheets[sheet as usize]
            .slot(cell.row, cell.col)
            .and_then(|s| self.formulas.get(s.formula? as usize))
            .filter(|f| f.fitted)
            .and_then(|f| f.fills)
            .unwrap_or(Range::cell(cell))
    }

    /// Says that a formula stands in a cell that is here as its value only.
    pub fn note_formula(&mut self, sheet: u32, cell: CellRef, expr: Option<Arc<Expr>>) {
        self.untold.insert((sheet, cell.row, cell.col), expr);
    }

    /// The formula of a cell. An error says that there may be one that is
    /// not known here.
    pub fn formula_at(&self, sheet: u32, cell: CellRef) -> R<Option<&Arc<Expr>>> {
        let untold = self.untold.get(&(sheet, cell.row, cell.col));
        if let Some(Some(e)) = untold {
            return Ok(Some(e));
        }
        let slot = self.sheets[sheet as usize].slot(cell.row, cell.col);
        let f = slot.and_then(|s| s.formula);
        let unknown = untold.is_some()
            || slot.is_some_and(|s| s.spill_of.is_some())
            || f.is_some_and(|f| self.formulas[f as usize].opaque);
        if unknown {
            return Err(Stop::Unknown(
                "Heseb does not know the formula of the cell it asks for".into(),
            ));
        }
        Ok(f.map(|f| &self.formulas[f as usize].expr))
    }

    /// Says that a cell is filled by a formula: its value is unknown as
    /// long as that of the formula is. A cell with content is left alone.
    pub fn set_filled(&mut self, sheet: u32, cell: CellRef, by: u32) {
        let s = &mut self.sheets[sheet as usize];
        if s.slot(cell.row, cell.col).is_none() {
            s.put(
                cell.row,
                cell.col,
                Slot {
                    value: Value::Empty,
                    formula: None,
                    spill_of: Some(by),
                },
            );
        }
    }

    /// Adds a table and gives its index.
    pub fn add_table(&mut self, t: TableInfo) -> u32 {
        let idx = self.tables.len() as u32;
        self.table_index.insert(t.name.to_lowercase(), idx);
        let mut columns = HashMap::with_capacity(t.columns.len());
        for (i, c) in t.columns.iter().enumerate() {
            columns.entry(c.to_lowercase()).or_insert(i as u32);
        }
        self.column_index.push(columns);
        self.tables.push(t);
        idx
    }

    /// The place of a column in a table, without regard to case.
    pub fn table_column(&self, table: u32, name: &str) -> Option<u32> {
        self.column_index
            .get(table as usize)?
            .get(&name.to_lowercase())
            .copied()
    }

    /// The index of a table by its name.
    pub fn table_by_name(&self, name: &str) -> Option<u32> {
        self.table_index.get(&name.to_lowercase()).copied()
    }

    /// The table whose data rows hold a cell.
    pub fn table_at(&self, sheet: u32, cell: CellRef) -> Option<u32> {
        self.tables
            .iter()
            .position(|t| t.sheet == sheet && t.range.contains(cell))
            .map(|i| i as u32)
    }

    /// Defines a name for the workbook or for one sheet.
    pub fn define_name(&mut self, name: &str, scope: Option<u32>, expr: Arc<Expr>) {
        let key = match scope {
            Some(s) => format!(
                "{}!{}",
                self.sheets[s as usize].name.to_lowercase(),
                name.to_lowercase()
            ),
            None => name.to_lowercase(),
        };
        self.spilling.borrow_mut().clear();
        self.names.insert(
            key,
            NameDef {
                name: name.to_owned(),
                expr,
                scope,
                known: true,
            },
        );
    }

    /// Says that a name exists but that nobody here knows what it gives.
    pub fn forget_name(&mut self, name: &str, scope: Option<u32>) {
        self.define_name(name, scope, Arc::new(Expr::Error(ErrKind::Name)));
        let sheet = scope.and_then(|s| self.sheets.get(s as usize));
        let key = match sheet {
            Some(s) => format!("{}!{}", s.name.to_lowercase(), name.to_lowercase()),
            None => name.to_lowercase(),
        };
        self.spilling.borrow_mut().clear();
        if let Some(def) = self.names.get_mut(&key) {
            def.known = false;
        }
    }

    /// Looks a name up as a formula on `sheet` sees it: the sheet's own
    /// names first, then those of the workbook. `Sheet!Name` names a sheet.
    pub fn name(&self, name: &str, sheet: u32) -> Option<&NameDef> {
        let lower = name.to_lowercase();
        if lower.contains('!') {
            return self.names.get(&lower);
        }
        let local = format!(
            "{}!{lower}",
            self.sheets.get(sheet as usize)?.name.to_lowercase()
        );
        self.names.get(&local).or_else(|| self.names.get(&lower))
    }

    /// The cells a name works out, such as `OFFSET($A$1,0,0,COUNTA($A:$A))`,
    /// after the calculation. `None` if it names none or nobody knows which.
    pub fn cells_of_name(&self, name: &str, sheet: u32) -> Option<AreaRef> {
        let def = self.name(name, sheet).filter(|d| d.known)?;
        let home = def.scope.unwrap_or(sheet);
        let mut cx = Cx::new(self, home, CellRef::new(0, 0), None);
        match cx.eval(&def.expr).ok()? {
            Value::Ref(a) => Some(a),
            _ => None,
        }
    }

    /// Whether what a name stands for, as `sheet` sees it, may fill several
    /// cells. Remembered, as a formula may use a name thousands of times.
    pub fn name_spills(&self, name: &str, def: &NameDef, sheet: u32) -> bool {
        let home = def.scope.unwrap_or(sheet);
        let key = (self.key_seen(name, sheet), home);
        if let Some(known) = self.spilling.borrow().get(&key) {
            return *known;
        }
        let spills = self.may_spill(&def.expr, home);
        self.spilling.borrow_mut().insert(key, spills);
        spills
    }

    /// The function by which a name, as `sheet` sees it, reaches out of the
    /// workbook.
    pub fn reaches_by(&self, name: &str, sheet: u32) -> Option<&'static str> {
        if self.reaching.is_empty() {
            return None;
        }
        self.reaching.get(&self.key_seen(name, sheet)).copied()
    }

    /// Whether Heseb cannot tell what a name, as `sheet` sees it, does.
    pub fn is_unclear(&self, name: &str, sheet: u32) -> bool {
        !self.unclear.is_empty() && self.unclear.contains(&self.key_seen(name, sheet))
    }

    /// The key of a name as `sheet` sees it.
    fn key_seen(&self, name: &str, sheet: u32) -> String {
        let mut key = name.to_lowercase();
        if !key.contains('!') {
            if let Some(s) = self.sheets.get(sheet as usize) {
                key = format!("{}!{key}", s.name.to_lowercase());
            }
        }
        if !self.names.contains_key(&key) {
            key = key.rsplit('!').next().unwrap_or_default().to_owned();
        }
        key
    }

    /// All defined names.
    pub fn names(&self) -> impl Iterator<Item = &NameDef> {
        self.names.values()
    }

    /// Counts work against the budget.
    pub fn tick(&self, n: u64) -> R<()> {
        let before = self.steps.get();
        let after = before.saturating_add(n);
        self.steps.set(after);
        if after > self.max_steps {
            return Err(Stop::Budget);
        }
        // Look at the clock about every hundred thousand steps.
        if before >> 17 != after >> 17 {
            if let Some(d) = self.deadline {
                if Instant::now() >= d {
                    return Err(Stop::Budget);
                }
            }
        }
        Ok(())
    }

    /// What was spent so far, to go on with in another engine.
    pub fn spent(&self) -> [u64; 2] {
        [self.steps.get(), self.asked.get()]
    }

    /// Goes on with what another engine spent.
    pub fn spend(&self, [steps, asked]: [u64; 2]) {
        self.steps.set(steps);
        self.asked.set(asked);
    }

    /// The steps taken so far.
    pub fn steps(&self) -> u64 {
        self.steps.get()
    }

    fn ready(&self, f: u32) -> R<()> {
        let fm = &self.formulas[f as usize];
        match fm.state {
            State::Done => match &fm.outcome {
                Outcome::Unknown(why) => Err(Stop::Unknown(why.clone())),
                _ => Ok(()),
            },
            _ => Err(Stop::Need(f)),
        }
    }

    /// Stops if a formula that may spill into `range` is not calculated yet.
    fn spills_ready(&self, sheet: u32, range: Range) -> R<()> {
        let s = &self.sheets[sheet as usize];
        let mut seen = 0u64;
        let mut seen_columns = 0u64;
        let columns = s.pending_spills.range(..=range.c2);
        let waiting = columns.flat_map(|(_, rows)| {
            seen_columns += 1;
            rows.range(..=(range.r2, u32::MAX))
        });
        let mut need = None;
        for &(_, f) in waiting {
            seen += 1;
            let fm = &self.formulas[f as usize];
            match (fm.state, fm.fills) {
                (State::New, _) => {
                    need = Some(f);
                    break;
                }
                // It waits for the formula that reads here. If it fills
                // these cells, the two need each other.
                (State::Running, Some(r)) if r.overlaps(&range) => {
                    need = Some(f);
                    break;
                }
                (State::Running, None) => {
                    self.early.borrow_mut().note(f, range);
                }
                _ => {}
            }
        }
        // Also if it stops here: it comes back and looks again.
        self.tick((seen + seen_columns) / 8)?;
        need.map_or(Ok(()), |f| Err(Stop::Need(f)))
    }

    /// The value of a cell after the calculation. `None` if it is not
    /// known.
    pub fn result(&self, sheet: u32, row: u32, col: u32) -> Option<Value> {
        let Some(slot) = self.sheets[sheet as usize].slot(row, col) else {
            let at = Range::cell(CellRef::new(row, col));
            let open = self.sheets[sheet as usize].first_unsized(&at).0;
            return open.is_none().then_some(Value::Empty);
        };
        let by = slot.formula.or(slot.spill_of);
        let known = by.is_none_or(|f| self.is_known(f));
        known.then(|| slot.value.clone())
    }

    fn is_known(&self, f: u32) -> bool {
        matches!(self.formulas[f as usize].outcome, Outcome::Value(_))
    }

    /// Whether every cell of an area is empty after the calculation, and no
    /// formula or pivot table may fill one. Also gives how many places were
    /// looked at.
    pub fn is_empty(&self, a: AreaRef) -> (bool, u64) {
        let Some(s) = self.sheets.get(a.sheet as usize) else {
            return (false, 1);
        };
        let mut work = 1;
        for (_, rows) in s.cols.range(a.range.c1..=a.range.c2) {
            work += 1;
            for (_, slot) in rows.range(a.range.r1..=a.range.r2) {
                work += 1;
                if slot.formula.is_some()
                    || slot.spill_of.is_some()
                    || !matches!(slot.value, Value::Empty)
                {
                    return (false, work);
                }
            }
        }
        let mut pivots = self.pivots.iter().flatten();
        if pivots.any(|p| p.room.sheet == a.sheet && p.room.range.overlaps(&a.range)) {
            return (false, work);
        }
        let (by, more) = s.first_unsized(&a.range);
        (by.is_none(), work + more)
    }

    /// The cell with a number closest to an empty area: up to three columns
    /// beside it, or three rows above or below it.
    /// `but` is a cell that is left out.
    pub fn close_to(&self, a: AreaRef, but: Option<(u32, CellRef)>) -> Option<(CellRef, &Value)> {
        let s = self.sheets.get(a.sheet as usize)?;
        let r = a.range;
        let of = |row: Option<u32>, col: Option<u32>| {
            let (row, col) = (row?, col?);
            let at = CellRef::new(row, col);
            let slot = s.slot(row, col).filter(|_| but != Some((a.sheet, at)))?;
            // A formula that gives 0 mostly reads the same empty cells.
            let says = match slot.value {
                Value::Num(n) => n != 0.0 || slot.formula.is_none(),
                _ => false,
            };
            says.then_some((at, &slot.value))
        };
        (1..=3).find_map(|n| {
            of(Some(r.r1), r.c1.checked_sub(n))
                .or_else(|| of(Some(r.r1), r.c2.checked_add(n)))
                .or_else(|| of(r.r1.checked_sub(n), Some(r.c1)))
                .or_else(|| of(r.r2.checked_add(n), Some(r.c1)))
        })
    }

    /// The formulas whose results are not known and may fill a cell of a
    /// range.
    pub fn may_be_filled_by(&self, sheet: u32, range: &Range) -> Vec<u32> {
        let mut all = Vec::new();
        self.sheets[sheet as usize].filled_by_unsized(range, &mut |f| {
            all.push(f);
            true
        });
        all
    }

    /// Stops where a result of unknown size may fill what is read.
    fn sure_of(&self, sheet: u32, range: &Range) -> R<()> {
        let s = &self.sheets[sheet as usize];
        if s.unsized_spills.is_empty() {
            return Ok(());
        }
        let (by, work) = s.first_unsized(range);
        self.tick(work)?;
        match by {
            Some(_) => Err(Stop::Unknown(
                "it reads cells that another formula, whose result is not known here, may fill"
                    .into(),
            )),
            None => Ok(()),
        }
    }

    /// Notes which cells a formula may fill whose result is not known. The
    /// size of the result, in rows and columns, may be.
    fn note_unsized(&mut self, f: u32, size: Option<(usize, usize)>) {
        let fm = &self.formulas[f as usize];
        if self.sizes_told || !fm.may_spill || fm.fitted {
            return;
        }
        let (cell, sheet) = (fm.cell, fm.sheet as usize);
        let (rows, cols) = size.unwrap_or((MAX_ROWS as usize, MAX_COLS as usize));
        let end = |from: u32, n: usize, max: u32| (from as usize + n.max(1)).min(max as usize) - 1;
        let mut r = Range {
            r1: cell.row,
            c1: cell.col,
            r2: end(cell.row, rows, MAX_ROWS) as u32,
            c2: end(cell.col, cols, MAX_COLS) as u32,
        };
        let s = &self.sheets[sheet];
        // Up to what stands below and beside it.
        if let Some(column) = s.cols.get(&cell.col) {
            let mut below = column.range(cell.row + 1..=r.r2.max(cell.row + 1));
            if let Some((row, _)) = below.find(|(_, slot)| SheetData::stands(slot)) {
                r.r2 = r.r2.min(row - 1);
            }
        }
        let mut beside = s.cols.range(cell.col + 1..=r.c2.max(cell.col + 1));
        if let Some((col, _)) =
            beside.find(|(_, rows)| rows.get(&cell.row).is_some_and(SheetData::stands))
        {
            r.c2 = r.c2.min(col - 1);
        }
        if r.area() > 1 {
            self.sheets[sheet].unsized_spills.push((f, r));
        }
    }

    /// The value of a cell during a calculation.
    pub fn cell(&self, sheet: u32, row: u32, col: u32) -> R<Value> {
        self.tick(1)?;
        let s = &self.sheets[sheet as usize];
        match s.slot(row, col) {
            Some(slot) => {
                if let Some(f) = slot.formula.or(slot.spill_of) {
                    self.ready(f)?;
                }
                Ok(slot.value.clone())
            }
            None => {
                if !s.pending_spills.is_empty() {
                    self.spills_ready(sheet, Range::cell(CellRef::new(row, col)))?;
                }
                self.sure_of(sheet, &Range::cell(CellRef::new(row, col)))?;
                Ok(Value::Empty)
            }
        }
    }

    /// Calls `f` for every cell with content in an area, column by column.
    pub fn visit(&self, a: AreaRef, f: &mut dyn FnMut(u32, u32, &Value) -> R<()>) -> R<()> {
        let s = &self.sheets[a.sheet as usize];
        if !s.pending_spills.is_empty() {
            self.spills_ready(a.sheet, a.range)?;
        }
        self.sure_of(a.sheet, &a.range)?;
        for (&col, rows) in s.cols.range(a.range.c1..=a.range.c2) {
            self.tick(1)?;
            for (&row, slot) in rows.range(a.range.r1..=a.range.r2) {
                self.tick(1)?;
                if let Some(fi) = slot.formula.or(slot.spill_of) {
                    self.ready(fi)?;
                }
                f(row, col, &slot.value)?;
            }
        }
        Ok(())
    }

    /// The values of an area as a grid of `rows` by `cols` places, starting
    /// at its first cell. Places outside the area or without content are empty.
    pub fn dense(&self, a: AreaRef, rows: usize, cols: usize) -> R<Array> {
        if rows.saturating_mul(cols) > MAX_ARRAY_CELLS {
            return Err(Stop::Unknown(format!(
                "a range of {rows} by {cols} cells is too large to calculate with"
            )));
        }
        self.tick((rows * cols) as u64 / 8 + 1)?;
        let mut out = Array::filled(rows.max(1), cols.max(1), Value::Empty);
        let window = Range {
            r1: a.range.r1,
            c1: a.range.c1,
            r2: a
                .range
                .r2
                .min(a.range.r1.saturating_add(rows.max(1) as u32 - 1)),
            c2: a
                .range
                .c2
                .min(a.range.c1.saturating_add(cols.max(1) as u32 - 1)),
        };
        let width = out.cols;
        self.visit(
            AreaRef {
                sheet: a.sheet,
                range: window,
            },
            &mut |r, c, v| {
                out.data[(r - a.range.r1) as usize * width + (c - a.range.c1) as usize] = v.clone();
                Ok(())
            },
        )?;
        Ok(out)
    }

    /// How many rows and columns of an area can hold content.
    pub fn extent(&self, a: AreaRef) -> (usize, usize) {
        match self.sheets[a.sheet as usize].clip(a.range) {
            Some(c) => (c.rows() as usize, c.cols() as usize),
            None => (0, 0),
        }
    }

    /// The values of an area as a grid. The rows below those in use are not
    /// written out but for the first.
    pub fn to_array(&self, a: AreaRef) -> R<Array> {
        let all = a.range.rows() as usize;
        let rows = all.min(self.extent(a).0 + 1);
        let mut out = self.dense(a, rows, a.range.cols() as usize)?;
        out.more = all - rows;
        Ok(out)
    }

    /// Calculates every formula. Afterwards each has an outcome, and cells
    /// hold their values.
    pub fn calculate(&mut self) {
        self.filled = 0;
        for s in &mut self.sheets {
            s.unsized_spills.clear();
        }
        for f in 0..self.formulas.len() as u32 {
            if self.formulas[f as usize].opaque {
                self.note_unsized(f, None);
            }
        }
        self.run_all();
    }

    fn run_all(&mut self) {
        for f in 0..self.formulas.len() as u32 {
            if self.formulas[f as usize].state == State::Done {
                continue;
            }
            self.run(f);
            if self.out_of_budget {
                break;
            }
        }
        if self.out_of_budget {
            for f in &mut self.formulas {
                if f.state != State::Done {
                    f.state = State::Done;
                    f.outcome = Outcome::Unknown("the calculation budget ran out".into());
                }
            }
            for s in &mut self.sheets {
                s.pending_spills.clear();
            }
        }
    }

    fn run(&mut self, start: u32) {
        let mut stack: Vec<u32> = vec![start];
        while let Some(&f) = stack.last() {
            match self.formulas[f as usize].state {
                State::Done => {
                    stack.pop();
                    continue;
                }
                State::New => {
                    self.formulas[f as usize].state = State::Running;
                    // What the formula names outright is calculated first.
                    match self.precedents(f) {
                        Ok(pre) => {
                            let mut pushed = false;
                            for p in pre {
                                match self.formulas[p as usize].state {
                                    State::Done => {}
                                    State::Running => self.circle(&stack, p),
                                    State::New => {
                                        stack.push(p);
                                        pushed = true;
                                    }
                                }
                            }
                            if pushed {
                                continue;
                            }
                        }
                        Err(_) => {
                            self.out_of_budget = true;
                            return;
                        }
                    }
                }
                State::Running => {}
            }
            let result = {
                let fm = &self.formulas[f as usize];
                if fm.circular && self.iterates {
                    Err(Stop::Unknown(
                        "it is part of a circle the workbook runs round".into(),
                    ))
                } else if fm.circular {
                    // Excel shows 0 in the cells of a circle.
                    Ok(Value::Num(0.0))
                } else {
                    let mut cx = Cx::new(self, fm.sheet, fm.cell, fm.table);
                    let expr = Arc::clone(&fm.expr);
                    written::take_unsure();
                    order::take_noted();
                    let count = date::Since1904::when(cx.eng.from_1904);
                    let out = cx.eval_top(&expr);
                    drop(count);
                    match out {
                        Ok(_) | Err(Stop::Err(_)) if written::take_unsure() => {
                            Err(Stop::Unknown(
                                "it reads a text that may be a date as a number, which depends on the region set in the system"
                                    .into(),
                            ))
                        }
                        Ok(_) | Err(Stop::Err(_)) if order::take_noted() => Err(Stop::Unknown(
                            "it compares texts with signs that Excel does not treat the same on every system"
                                .into(),
                        )),
                        out => out,
                    }
                }
            };
            match result {
                Ok(v) => {
                    self.commit(f, v);
                    stack.pop();
                }
                Err(Stop::Err(e)) => {
                    self.commit(f, Value::Err(e));
                    stack.pop();
                }
                Err(Stop::Unknown(why)) => {
                    self.finish(f, Outcome::Unknown(why));
                    stack.pop();
                }
                Err(Stop::Budget) => {
                    self.out_of_budget = true;
                    return;
                }
                Err(Stop::Need(g)) => match self.formulas[g as usize].state {
                    State::Running => {
                        self.circle(&stack, g);
                        // Calculated again, the formulas on the circle give 0.
                    }
                    State::Done => {}
                    State::New => stack.push(g),
                },
            }
        }
    }

    /// Notes the circle that closes at `at`, which is on the stack.
    fn circle(&mut self, stack: &[u32], at: u32) {
        let Some(pos) = stack.iter().position(|&x| x == at) else {
            return;
        };
        // Only formulas that are running lie on the path; others on the
        // stack wait for their turn beside it.
        let path: Vec<u32> = stack[pos..]
            .iter()
            .copied()
            .filter(|&x| self.formulas[x as usize].state == State::Running)
            .collect();
        for &x in &path {
            self.formulas[x as usize].circular = true;
        }
        if self.circles.len() < 100 {
            self.circles.push(Circle { formulas: path });
        }
    }

    fn finish(&mut self, f: u32, outcome: Outcome) {
        self.finish_sized(f, outcome, None);
    }

    /// The same where the size of a result is known that is not.
    fn finish_sized(&mut self, f: u32, outcome: Outcome, size: Option<(usize, usize)>) {
        if matches!(outcome, Outcome::Unknown(_)) {
            self.note_unsized(f, size);
        }
        let fm = &mut self.formulas[f as usize];
        fm.outcome = outcome;
        fm.state = State::Done;
        let (sheet, cell) = (fm.sheet, fm.cell);
        if fm.may_spill {
            self.sheets[sheet as usize].wait_no_more(cell, f);
        }
        // What an array formula fills is as unknown as the formula.
        if let (Some(r), Outcome::Unknown(_)) = (fm.fills, &fm.outcome) {
            for row in r.r1..=r.r2 {
                for col in r.c1..=r.c2 {
                    self.set_filled(sheet, CellRef::new(row, col), f);
                }
            }
        }
    }

    fn commit(&mut self, f: u32, v: Value) {
        let (sheet, cell, fills) = {
            let fm = &self.formulas[f as usize];
            (fm.sheet as usize, fm.cell, fm.fills)
        };
        let v = match fills {
            // Excel fills all the cells such a formula was entered into,
            // with one value or one line as often as needed and with #N/A
            // where there is nothing.
            Some(r) if self.formulas[f as usize].fitted => {
                let (rows, cols) = (r.rows() as usize, r.cols() as usize);
                let given = match v {
                    Value::Array(a) => a,
                    one => Arc::new(Array::new(1, 1, vec![one])),
                };
                let places = (0..rows).flat_map(|r| (0..cols).map(move |c| (r, c)));
                let data = places.map(|(r, c)| given.get_broadcast(r, c)).collect();
                Array::new(rows, cols, data).into_value()
            }
            _ => v,
        };
        const SIZE: &str = "its result does not fill the cells the file says";
        if let Some(r) = fills {
            let (rows, cols) = match &v {
                Value::Array(a) => (a.height() as u64, a.cols as u64),
                _ => (1, 1),
            };
            if (rows, cols) != (u64::from(r.rows()), u64::from(r.cols())) {
                let size = Some((rows as usize, cols as usize));
                self.finish_sized(f, Outcome::Unknown(SIZE.into()), size);
                return;
            }
        }
        let v = match (self.formulas[f as usize].single, v) {
            (Single::First, Value::Array(a)) => a.get(0, 0).clone(),
            (Single::Unknown, Value::Array(a)) if a.several() => {
                self.finish(
                    f,
                    Outcome::Unknown("Excel takes one of several values by its place".into()),
                );
                return;
            }
            // Below what is in use stands the same over and over.
            (_, Value::Array(a)) if a.more > 0 => {
                if a.more * a.cols > MAX_REPEATED {
                    self.finish_sized(
                        f,
                        Outcome::Unknown(
                            "its result goes on far below the rows in use; name only the rows that matter"
                                .into(),
                        ),
                        Some((a.height(), a.cols)),
                    );
                    return;
                }
                Value::Array(Arc::new(a.stretched(usize::MAX)))
            }
            (_, v) => v,
        };
        let scalar = |v: &Value| match v {
            // Excel knows no zero below zero.
            Value::Empty | Value::Num(0.0) => Value::Num(0.0),
            Value::Lambda(_) => Value::Err(ErrKind::Calc),
            Value::Array(_) | Value::Ref(_) | Value::Refs(_) | Value::Places(_) => {
                Value::Err(ErrKind::Value)
            }
            // No file can hold it.
            Value::Num(n) if !n.is_finite() => Value::Err(ErrKind::Num),
            other => other.clone(),
        };
        let first = match &v {
            Value::Array(a) if a.several() => {
                let range = Range {
                    r1: cell.row,
                    c1: cell.col,
                    r2: cell.row.saturating_add(a.rows as u32 - 1),
                    c2: cell.col.saturating_add(a.cols as u32 - 1),
                };
                let fits = range.r2 < MAX_ROWS && range.c2 < MAX_COLS && {
                    let s = &self.sheets[sheet];
                    let mut free = !s.meets_merged(&range);
                    'scan: for (&col, rows) in s.cols.range(range.c1..=range.c2) {
                        for (&row, _) in rows.range(range.r1..=range.r2) {
                            if (row, col) != (cell.row, cell.col) {
                                free = false;
                                break 'scan;
                            }
                        }
                    }
                    free
                };
                if fits {
                    let cells = a.data.len();
                    let other = self.sheets[sheet].first_unsized(&range).0;
                    let why = if other.is_some() {
                        Some(
                            "another formula, whose result is not known here, may fill the same cells",
                        )
                    } else if self.filled > self.max_filled {
                        Some("the formulas of the workbook fill more cells than it may have")
                    } else if self.tick(cells as u64).is_err() {
                        Some("the calculation budget ran out")
                    } else {
                        None
                    };
                    if let Some(why) = why {
                        let size = Some((a.rows, a.cols));
                        self.finish_sized(f, Outcome::Unknown(why.into()), size);
                        return;
                    }
                    self.filled += cells;
                    for r in 0..a.rows {
                        for c in 0..a.cols {
                            if r == 0 && c == 0 {
                                continue;
                            }
                            self.sheets[sheet].put(
                                cell.row + r as u32,
                                cell.col + c as u32,
                                Slot {
                                    value: scalar(a.get(r, c)),
                                    formula: None,
                                    spill_of: Some(f),
                                },
                            );
                        }
                    }
                    self.formulas[f as usize].spill = Some(range);
                    let read = self.early.borrow().overlaps(f, &range);
                    if read && self.circles.len() < 100 {
                        self.circles.push(Circle { formulas: vec![f] });
                    }
                    scalar(a.get(0, 0))
                } else {
                    Value::Err(ErrKind::Spill)
                }
            }
            Value::Array(a) => scalar(a.get(0, 0)),
            other => scalar(other),
        };
        if let Some(fills) = fills {
            // A single value stands in the cell of the formula alone.
            let spill = self.formulas[f as usize].spill;
            if spill.unwrap_or(Range::cell(cell)) != fills {
                self.finish(f, Outcome::Unknown(SIZE.into()));
                return;
            }
        }
        if let Some(slot) = self.sheets[sheet]
            .cols
            .get_mut(&cell.col)
            .and_then(|c| c.get_mut(&cell.row))
        {
            slot.value = first.clone();
        }
        self.finish(f, Outcome::Value(first));
    }

    /// Whether a formula gives another result when rows are hidden.
    pub fn minds_hidden_rows(&self) -> bool {
        let mut found = false;
        for e in self
            .formulas
            .iter()
            .map(|f| &f.expr)
            .chain(self.names.values().map(|n| &n.expr))
        {
            e.walk(|e| {
                found |= matches!(e, Expr::Call(n, _) if n == "SUBTOTAL" || n == "AGGREGATE");
            });
            if found {
                break;
            }
        }
        found
    }

    /// Whether a formula asks a pivot table for a number.
    pub fn asks_pivots(&self) -> bool {
        self.formulas.iter().any(|f| {
            let mut asks = false;
            f.expr
                .walk(|e| asks |= matches!(e, Expr::Call(n, _) if n == "GETPIVOTDATA"));
            asks
        })
    }

    /// Calculates everything again, within what is left of the budget.
    /// Formulas set with [`Engine::set_opaque`] stay unknown.
    pub fn recalculate(&mut self) {
        if self.out_of_budget {
            // Some of the results counted rows that are hidden by now, and
            // there is nothing left to put them right with.
            for f in self.formulas.iter_mut().filter(|f| !f.opaque) {
                f.outcome = Outcome::Unknown("the calculation budget ran out".into());
            }
            return;
        }
        *self.early.borrow_mut() = Early::default();
        for s in &mut self.sheets {
            for rows in s.cols.values_mut() {
                rows.retain(|_, slot| {
                    slot.spill_of
                        .is_none_or(|f| self.formulas[f as usize].opaque)
                });
            }
            s.pending_spills.clear();
        }
        self.circles.clear();
        for (i, f) in self.formulas.iter_mut().enumerate() {
            if f.opaque {
                continue;
            }
            f.outcome = Outcome::Pending;
            f.spill = None;
            f.circular = false;
            f.state = State::New;
            if f.may_spill {
                self.sheets[f.sheet as usize].wait(f.cell, i as u32);
            }
        }
        self.calculate();
    }

    /// Calculates some formulas anew, also those made unknown by
    /// [`Self::forget`]. Nothing else may read them, and what one of them
    /// fills may be read by any formula: then all are calculated, as with
    /// `all`.
    pub fn calculate_again(&mut self, some: &[u32], all: bool) {
        for &f in some {
            self.formulas[f as usize].opaque = false;
        }
        let spills = |f: &u32| self.formulas[*f as usize].may_spill;
        if all || self.out_of_budget || some.iter().any(spills) {
            self.recalculate();
            return;
        }
        for &f in some {
            let f = &mut self.formulas[f as usize];
            f.outcome = Outcome::Pending;
            f.circular = false;
            f.state = State::New;
        }
        self.run_all();
    }

    /// Makes formulas unknown, until they are calculated again.
    pub fn forget(&mut self, readers: &[u32], why: &str) {
        for &f in readers {
            let fm = &mut self.formulas[f as usize];
            fm.outcome = Outcome::Unknown(why.into());
            fm.state = State::Done;
            fm.opaque = true;
            fm.spill = None;
        }
        for &f in readers {
            self.note_unsized(f, None);
        }
        if !readers.is_empty() {
            for s in &mut self.sheets {
                for rows in s.cols.values_mut() {
                    rows.retain(|_, slot| {
                        slot.spill_of
                            .is_none_or(|f| readers.binary_search(&f).is_err())
                    });
                }
            }
        }
    }

    /// Every formula that reads any of these cells, directly or through
    /// other formulas, in rising order. In doubt a formula is among them.
    pub fn readers_of(&self, cells: &[(u32, Range)]) -> Vec<u32> {
        let steps = self.steps.replace(self.asked.get());
        let found = self.find_readers(cells);
        self.asked.set(self.steps.replace(steps));
        found.unwrap_or_else(|| (0..self.formulas.len() as u32).collect())
    }

    /// `None` if there is too much to look at.
    fn find_readers(&self, cells: &[(u32, Range)]) -> Option<Vec<u32>> {
        let mut found: Vec<bool> = vec![false; self.formulas.len()];
        let mut todo: Vec<u32> = Vec::new();
        let mut areas = Vec::new();
        // What each formula reads, in a tree over the rows of its sheet: a
        // node stands for its part of the rows, the leaves for one each.
        let mut tree: HashMap<(u32, u32), Vec<(u32, u32, u32)>> = HashMap::new();
        for (i, fm) in self.formulas.iter().enumerate() {
            areas.clear();
            let cx = Cx::new(self, fm.sheet, fm.cell, fm.table);
            let known = cx.static_areas(&fm.expr, false, &mut areas).is_ok();
            let reads = |a: &AreaRef| {
                cells
                    .iter()
                    .any(|(s, r)| *s == a.sheet && r.overlaps(&a.range))
            };
            if self.tick((areas.len() * cells.len()) as u64).is_err() {
                return None;
            }
            if !known || cx.wanders(&fm.expr) || areas.iter().any(reads) {
                found[i] = true;
                todo.push(i as u32);
                continue;
            }
            for a in &areas {
                let mut lo = a.range.r1 + MAX_ROWS;
                let mut hi = a.range.r2 + MAX_ROWS + 1;
                while lo < hi {
                    let mut put = |node| {
                        let here = tree.entry((a.sheet, node)).or_default();
                        here.push((a.range.c1, a.range.c2, i as u32));
                    };
                    if lo % 2 == 1 {
                        put(lo);
                        lo += 1;
                    }
                    if hi % 2 == 1 {
                        hi -= 1;
                        put(hi);
                    }
                    lo /= 2;
                    hi /= 2;
                }
            }
        }
        while let Some(f) = todo.pop() {
            let fm = &self.formulas[f as usize];
            let own = Range {
                r1: fm.cell.row,
                c1: fm.cell.col,
                r2: fm.cell.row,
                c2: fm.cell.col,
            };
            let fills = fm.spill.or(fm.fills).unwrap_or(own);
            for row in fills.r1..=fills.r2 {
                let mut node = row + MAX_ROWS;
                while node > 0 {
                    if let Some(here) = tree.get_mut(&(fm.sheet, node)) {
                        if self.tick(here.len() as u64).is_err() {
                            return None;
                        }
                        // Whoever is found is not looked for again.
                        here.retain(|&(c1, c2, r)| {
                            let hit = c1 <= fills.c2 && c2 >= fills.c1;
                            if hit && !found[r as usize] {
                                found[r as usize] = true;
                                todo.push(r);
                            }
                            !found[r as usize]
                        });
                    }
                    node /= 2;
                }
                if self.tick(1).is_err() {
                    return None;
                }
            }
        }
        let all = 0..self.formulas.len() as u32;
        Some(all.filter(|i| found[*i as usize]).collect())
    }

    /// The formulas a formula names outright.
    fn precedents(&self, f: u32) -> R<Vec<u32>> {
        let fm = &self.formulas[f as usize];
        let cx = Cx::new(self, fm.sheet, fm.cell, fm.table);
        let mut areas = Vec::new();
        cx.static_areas(&fm.expr, true, &mut areas)?;
        let mut out = Vec::new();
        for a in areas {
            let s = &self.sheets[a.sheet as usize];
            for (_, rows) in s.cols.range(a.range.c1..=a.range.c2) {
                self.tick(1)?;
                for (_, slot) in rows.range(a.range.r1..=a.range.r2) {
                    self.tick(1)?;
                    if let Some(p) = slot.formula {
                        out.push(p);
                    }
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        // The first to be calculated is pushed last.
        out.reverse();
        Ok(out)
    }
}
