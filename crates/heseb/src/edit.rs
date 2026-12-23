//! Existing workbooks, changed.
//!
//! A workbook or a template is read, some of its cells get new content,
//! and the file is written again. Whatever the instructions do not name
//! stays as it is, byte for byte: looks, charts, pictures, macros, and all
//! the parts Heseb does not know.
//!
//! Formulas are calculated again, so that the file shows right numbers
//! also where no calculator runs. Heseb trusts its own result for a
//! formula only if, before the change, it gave the value the file had
//! stored for it. A formula it cannot calculate, or does not calculate as
//! the file says, loses its stored result and is left to Excel, which
//! calculates everything when it opens the file. A formula the file has no
//! result for cannot be compared; Heseb calculates it and says so.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Read;
use std::sync::Arc;
use std::time::Instant;

use serde_json::{Value as Json, json};

use crate::addr::{CellRef, Range, quote_sheet};
use crate::book::{
    Book, BookKind, BookPivot, CellIx, CellKind, FormulaKind, ReadLimits, SheetIndex,
};
use crate::build::shift;
use crate::decode::{Cx, Decode, Defs, OneOrMany, decode_object, segment as esc, suggest};
use crate::files::Files;
use crate::formula::Value;
use crate::formula::ast::{Area, AreaKind, BinOp, Dialect, ErrKind, Expr, Printer, SheetRef, UnOp};
use crate::formula::check::{
    NameGraph, NameIn, calls_unknown, check, first_way_out, name_key, note_copy, note_text,
    outside_warning, sound,
};
use crate::formula::empty::{Empties, looked_at};
use crate::formula::engine::{Engine, NO_CLOCK, Outcome, TableInfo};
use crate::formula::eval::Cx as EvalCx;
use crate::formula::functions::{self, file_prefix};
use crate::formula::parse::{bound_names, parse_stored, parse_with};
use crate::formula::settle::settled;
use crate::formula::value::AreaRef;
use crate::model::{DataSet, TableFilter};
use crate::object;
use crate::style::{FormatContext, StyleProps, StyleSheet};
use crate::{Error, Handed, Limits, Problem, date};

mod add;
mod columns;
pub(crate) mod currency;
mod drawn;
mod fill;
mod filters;
mod graft;
mod grow;
mod insert;
mod layout;
mod looks;
pub mod patch;
mod pivots;
mod repeat;
mod rows;
mod shape;
mod slicers;
mod styles;
mod timelines;
mod unpivot;
mod ways;

pub use add::{EditAdd, EditRemove, Which};
pub use layout::{EditLayout, EditPrint, EditTableOver, OrNot};
pub use looks::{EditColumn, EditColumnSpec};
use patch::{Content, Write};
pub use repeat::EditRepeat;
pub use rows::{EditRows, InsertRows, RowPick};
pub use shape::{EditSheet, SheetStep};

object! {
    /// The new content of a cell, as an object: one of "value", "formula", "date", "time", "datetime", "duration" and "error". The other properties are its look, a link, a note or a comment; alone they leave the content as it is.
    pub struct EditCell {
        /// A text, a number, true or false.
        pub value: Option<Json>,
        /// A formula as in Excel in English, such as "=SUM(B2:B9)".
        pub formula: Option<String>,
        /// A date, such as "2026-01-31".
        pub date: Option<String>,
        /// A time of day, such as "14:30".
        pub time: Option<String>,
        /// A date with a time, such as "2026-01-31T14:30:00".
        pub datetime: Option<String>,
        /// A length of time, such as "36:15:00".
        pub duration: Option<String>,
        /// An error value, such as "#N/A".
        pub error: Option<String>,
        /// A link: an address, a place such as "#Budget!A1", or { "to": …, "tip": … }. It takes the place of the one the cell has.
        pub link: Option<crate::model::Link>,
        /// A note, in place of the one the cell has.
        pub note: Option<String>,
        /// A comment, with who wrote it and the answers, in place of the one the cell has.
        pub comment: Option<crate::model::Comment>,
        /// A named style from "styles", or several.
        pub style: OneOrMany<String>,
    }
    flatten(props: StyleProps)
}

/// The new content of a cell: null to empty it, a text, a number, true or
/// false, or an object.
#[derive(Debug, Clone, PartialEq)]
pub enum EditCellSpec {
    /// Nothing: the cell is emptied and keeps its look.
    Empty,
    /// A plain value.
    Value(Json),
    /// An object.
    Full(Box<EditCell>),
}

impl Decode for EditCellSpec {
    fn decode(v: &Json, cx: &mut Cx) -> Option<Self> {
        match v {
            Json::Null => Some(Self::Empty),
            Json::String(_) | Json::Bool(_) => Some(Self::Value(v.clone())),
            Json::Number(n) => {
                if n.as_f64().is_some_and(f64::is_finite) {
                    Some(Self::Value(v.clone()))
                } else {
                    cx.expected("a number a cell can hold", v);
                    None
                }
            }
            Json::Object(_) => decode_object::<EditCell>(v, cx).map(|c| Self::Full(Box::new(c))),
            Json::Array(_) => {
                cx.error("a cell cannot be an array", None);
                None
            }
        }
    }

    fn schema(defs: &mut Defs) -> Json {
        json!({
            "description": "The new content of a cell: null to empty it, a text, a number, true or false, or an object with a formula, a date or a look.",
            "anyOf": [{ "type": "null" }, { "type": "string" }, { "type": "number" }, { "type": "boolean" }, EditCell::schema(defs)]
        })
    }
}

/// A row added to a table: its cells in the order of the columns, or by the
/// names of the columns.
#[derive(Debug, Clone, PartialEq)]
pub enum EditRow {
    /// Cells in the order of the columns.
    List(Vec<EditCellSpec>),
    /// Cells by the name of the column.
    Map(BTreeMap<String, EditCellSpec>),
}

impl Decode for EditRow {
    fn decode(v: &Json, cx: &mut Cx) -> Option<Self> {
        match v {
            Json::Array(_) => Vec::<EditCellSpec>::decode(v, cx).map(Self::List),
            Json::Object(_) => BTreeMap::<String, EditCellSpec>::decode(v, cx).map(Self::Map),
            _ => {
                cx.expected("a row: an array of cells, or an object by column name", v);
                None
            }
        }
    }

    fn schema(defs: &mut Defs) -> Json {
        let c = EditCellSpec::schema(defs);
        json!({
            "description": "A row of a table: cells in the order of the columns, or an object by column name. Columns left out stay empty or take the formula of the column.",
            "anyOf": [{ "type": "array", "items": c }, { "type": "object", "additionalProperties": c }]
        })
    }
}

object! {
    /// What to change in a table.
    pub struct EditTable {
        /// Rows to add below the last row of data: [["Desk", 320], { "Item": "Chair", "Price": 140 }].
        pub add: Vec<EditRow>,
        /// The name of data to take the rows from, instead of "add". Its columns go to those of the same name.
        pub from: Option<String>,
        /// Where the data names its columns otherwise: the column of the table, and that of the data: { "Item": "article" }.
        pub fields: BTreeMap<String, String>,
        /// The row of data above which the new rows go, by number from 1 or by its content, instead of below the last one.
        pub before: Option<RowPick>,
        /// Rows of data to take out, with the whole rows of the sheet: [2, "5:7", { "Item": "Chair" }].
        pub remove: Vec<RowPick>,
        /// What the filter of the table shows, in place of what it showed: { "Region": { "only": ["East"] } }; true for buttons without conditions, false for none.
        pub filter: Option<TableFilter>,
    }
}

object! {
    /// What to change in an existing workbook.
    pub struct Edit {
        /// The version of the format: 1.
        pub heseb: u32,
        /// The workbook to change, by the name of a file handed over: "report.xlsx". It may be left out where the workbook itself is handed over, which then counts.
        pub edit: Option<String>,
        /// Changes of the sheets themselves, done first and in order: [{ "copy": "May", "as": "June" }, { "remove": "Draft" }]. Everything else names the sheets as they are called afterwards.
        pub sheets: Vec<EditSheet>,
        /// New content and looks for cells, by sheet and place: { "Invoice": { "B2": 42, "C5:C9": null, "A1:D1": { "bold": true, "fill": "#DDEBF7" } } }.
        pub cells: BTreeMap<String, BTreeMap<String, EditCellSpec>>,
        /// Widths and looks of columns, by sheet: { "Invoice": { "A": 20, "C:D": { "width": "auto", "bold": true, "format": "currency" } } }.
        pub columns: BTreeMap<String, BTreeMap<String, EditColumnSpec>>,
        /// Heights of rows in points, by sheet: { "Invoice": { "1": 30, "5:9": 18 } }.
        pub row_heights: BTreeMap<String, BTreeMap<String, f64>>,
        /// Styles by name, for the "style" of cells and columns. A style is an object of properties and may extend others with "extends".
        pub styles: BTreeMap<String, Json>,
        /// New content for the cells defined names stand for: { "TaxRate": 0.19 }.
        pub names: BTreeMap<String, EditCellSpec>,
        /// Rows to add to tables or to take out of them, by the name of the table: { "Sales": { "add": [["Desk", 320]], "remove": [2] } }.
        pub tables: BTreeMap<String, EditTable>,
        /// Rows of sheets to repeat for every entry of a list, to take out or to put in, by the name of the sheet: { "Invoice": [{ "at": "5", "in": "items", "as": "it" }, { "remove": "8:9" }, { "insert": 2, "before": 12 }] }. The cells of repeated rows are filled also without "fill".
        pub rows: BTreeMap<String, Vec<EditRows>>,
        /// Charts, pictures, boxes, shapes, rules for input, looks that depend on values and small charts to add, by sheet, done last: { "Sales": { "charts": [{ "type": "column", "data": "A1:B9", "at": "D2" }] } }.
        pub add: BTreeMap<String, EditAdd>,
        /// What to take out of sheets, done last but before "add": { "Sales": { "charts": ["Sales by month"], "notes": true, "validations": "B2:B9" } }.
        pub remove: BTreeMap<String, EditRemove>,
        /// How sheets are laid out, by sheet: merged cells, tables over cells that are there, what stays in place, the view, protection and print: { "Sales": { "freeze": "A2", "merge": ["A1:D1"], "print": { "orientation": "landscape" } } }.
        pub layout: BTreeMap<String, EditLayout>,
        /// Data by name, for tables that take their new rows "from" it.
        pub data: BTreeMap<String, DataSet>,
        /// Whether the placeholders in the texts of the cells of the workbook, such as {{customer}}, are filled with the data.
        pub fill: bool,
        /// The language of numbers and dates in filled texts, as a code such as "en" or "de".
        pub lang: Option<String>,
        /// The region as a code such as "US", "GB" or "CH".
        pub region: Option<String>,
        /// The currency of the named formats "currency" and "accounting": a code such as "EUR" or "USD", or a sign of your own.
        pub currency: Option<String>,
        /// The moment NOW() and TODAY() give, such as "2026-01-31T14:30:00". Without it formulas that ask for the time are left to Excel.
        pub now: Option<String>,
    }
    required(heseb)
}

/// The JSON Schema of the instructions for changing a workbook.
pub fn schema() -> Json {
    let mut defs = Defs::default();
    let root = Edit::schema(&mut defs);
    let mut defs = defs.into_map();
    crate::filling::schema(defs.get_mut("Edit").unwrap_or(&mut Json::Null));
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "Heseb: changes to an existing workbook",
        "description": crate::filling::ABOUT,
        "allOf": [root],
        "$defs": defs,
    })
}

/// A changed workbook.
#[derive(Debug, Clone, PartialEq)]
pub struct Edited {
    /// The bytes of the file.
    pub xlsx: Vec<u8>,
    /// What the author should know, though the file was written.
    pub warnings: Vec<Problem>,
    /// The cells that got new content.
    pub changed: usize,
    /// The cells that got another look.
    pub restyled: usize,
    /// The rows added to tables, and those put in for rows that are repeated.
    pub rows_added: usize,
    /// The rows taken out.
    pub rows_removed: usize,
    /// The formulas whose stored results were worked out again.
    pub recalculated: usize,
    /// The formulas Heseb calculated though the file had no result to
    /// compare with, so that nothing shows whether Excel agrees.
    pub unchecked: usize,
    /// The formulas Heseb does not calculate that keep their stored
    /// results, since nothing they read has changed.
    pub kept: usize,
    /// The formulas left without a stored result, for Excel to calculate.
    pub left_to_excel: usize,
    /// The currency of the formats `currency` and `accounting`, if the change
    /// asked for one without naming it and it was read from the workbook.
    pub currency: Option<String>,
}

/// The most cells of one array formula that Heseb follows one by one.
const MAX_ARRAY_FILL: u64 = 250_000;
/// The most cells of all array formulas together.
const MAX_ARRAY_CELLS: usize = 2_000_000;
/// The most array formulas that fill more than that.
const MAX_WIDE: usize = 1000;
/// The most work that grows with the file times the changes.
const MAX_WORK: u64 = 200_000_000;
/// The most cells one key such as "A1:C9" may name.
const MAX_RANGE: u64 = 100_000;
/// The longest text of a cell, counted as Excel does.
const MAX_TEXT: usize = 32_767;
/// The most bytes the new content may have in all cells together.
const MAX_NEW_BYTES: usize = 256 << 20;
/// The most parts all formulas of a workbook may have together. A formula
/// that many cells share takes little room in a file and much here.
const MAX_NODES: u64 = 12_000_000;

const ODD_ERROR: &str = "the cell holds an error Heseb does not know";

/// What kind of date a value is, for the look of its cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum DateKind {
    Date,
    Time,
    TimeSeconds,
    DateTime,
    Duration,
}

/// New content, before formulas are calculated.
#[derive(Debug, Clone)]
enum Body {
    Blank,
    Value(Value),
    Formula(Arc<Expr>),
}

#[derive(Debug, Clone)]
struct SetOp {
    body: Body,
    date: Option<DateKind>,
    path: Arc<str>,
    /// For a cell of a row added to a table: the look it takes.
    look: Option<Option<u32>>,
    /// What is laid over the look.
    props: Option<Arc<StyleProps>>,
    /// The cell a formula was carried on from.
    from: Option<Source>,
}

/// Where the formula of a new row of a table comes from.
#[derive(Debug, Clone, Copy)]
struct Source {
    /// The cell, if the formula stands in one.
    cell: Option<Key>,
    /// Whether it is calculated as an array formula.
    array: bool,
    /// What an array formula of a newer Excel says more of itself.
    more: Option<u32>,
}

type Key = (usize, u32, u32);

fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// Whether two values are the same but for the last digits, in which
/// calculators differ. This is for the comparison of Heseb with the file;
/// whether a change changed a result is asked with [`same_value`].
fn near_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Num(a), Value::Num(b)) => {
            a == b || (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1e-300)
        }
        _ => same_value(a, b),
    }
}

/// Whether two values are the same for a reader of the workbook.
fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Num(x), Value::Num(y)) => x == y,
        (Value::Empty, Value::Num(x)) | (Value::Num(x), Value::Empty) => *x == 0.0,
        (Value::Empty, Value::Text(t)) | (Value::Text(t), Value::Empty) => t.is_empty(),
        (Value::Empty, Value::Empty) => true,
        (Value::Text(x), Value::Text(y)) => x == y,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Err(x), Value::Err(y)) => x == y,
        _ => false,
    }
}

fn scalar(v: Value) -> Value {
    match v {
        Value::Num(_) | Value::Text(_) | Value::Bool(_) | Value::Err(_) => v,
        Value::Empty => Value::Num(0.0),
        _ => Value::Err(ErrKind::Value),
    }
}

struct Work<'a, 'l> {
    book: Book<'a>,
    limits: &'l Limits,
    sheets: Vec<Option<SheetIndex>>,
    problems: Vec<Problem>,
    warnings: Vec<Problem>,
    /// The formulas of rules that hold for more cells than before, by sheet.
    wider_rules: HashSet<(usize, String)>,
    ops: BTreeMap<Key, SetOp>,
    now: Option<f64>,
    /// The cells that array formulas and data tables fill, without the
    /// cells of the formulas themselves, each with the cell of its formula.
    members: HashMap<Key, Key>,
    /// The array formulas that fill several cells, and which.
    arrays: HashMap<Key, Range>,
    /// What is not followed: array formulas that fill very many cells, and
    /// data tables (true). Only the cells the file has are in `members`.
    wide: Vec<(usize, Range, bool)>,
    /// Work done so far that grows with the file times the changes.
    work: u64,
    /// The bytes of the new content so far.
    bytes: usize,
    /// The rows put into sheets to make room.
    inserted: Option<insert::Inserts>,
    /// The sheets as they were before their tables grew, as long as the
    /// formulas of the instructions are compared with theirs.
    before: HashMap<usize, SheetIndex>,
    /// Formulas of the instructions as they were given, where they have
    /// followed a table.
    said: HashMap<Key, Arc<Expr>>,
    /// The cells of new rows that were given a formula.
    fresh: BTreeSet<Key>,
    /// Filled texts with a look for each of their pieces, as the file writes
    /// them.
    rich: HashMap<Key, Rich>,
    /// The sheets that are copies.
    copied: Vec<usize>,
    /// The rows that filters of sheets hid which are gone.
    opened: Vec<(usize, Range)>,
    /// The slicers of copied sheets, to be made anew for the copies.
    slicers_again: Vec<(String, crate::model::Slicer)>,
    /// The timelines of copied sheets.
    timelines_again: Vec<(String, crate::model::Timeline)>,
    /// Columns of tables that get another name when all else is done.
    renamed: Vec<columns::Renamed>,
    /// Whether that is being done.
    renaming: bool,
    /// The tables whose filter is set by the same change, in small letters.
    refiltered: HashSet<String>,
    /// The styles of the instructions.
    named: StyleSheet,
    /// How named formats come out.
    fmt: FormatContext,
    /// The currency read from the workbook, which `fmt` has too.
    money: Option<currency::Money>,
}

/// A text whose pieces have looks of their own.
enum Rich {
    /// What stands in the `<is>` of the cell.
    Inline(String),
    /// The index of a text that cells share.
    Shared(usize),
}

/// The formulas that groups of cells of a sheet share: where each stands
/// and what it says. `None` for one that cannot be read, or if two formulas
/// claim the same group.
fn shared_formulas(sheet: &SheetIndex) -> HashMap<u32, (CellRef, Option<Expr>)> {
    let mut out: HashMap<u32, (CellRef, Option<Expr>)> = HashMap::new();
    for c in &sheet.cells {
        let Some(FormulaKind::SharedMaster { group, .. }) = c.formula.as_ref().map(|f| &f.kind)
        else {
            continue;
        };
        let text = c.formula.as_ref().map_or("", |f| f.text.as_str());
        out.entry(*group)
            .and_modify(|m| m.1 = None)
            .or_insert_with(|| (CellRef::new(c.row, c.col), parse_stored(text).ok()));
    }
    out
}

/// Whether every reference in an expression is fixed with `$`. In a defined
/// name one that is not means another cell for every cell that uses the
/// name.
fn fixed(e: &Expr) -> bool {
    let mut ok = true;
    e.walk(|e| {
        if let Expr::Ref(r) = e {
            let a = &r.area.abs;
            ok &= match r.area.kind {
                AreaKind::Cell => a[0] && a[1],
                AreaKind::Range => a.iter().all(|x| *x),
                AreaKind::Cols => a[0] && a[2],
                AreaKind::Rows => a[1] && a[3],
            };
        }
    });
    ok
}

/// The tables of a sheet, asked for cell by cell in rising order of rows.
struct TableSweep {
    /// By first row, the last one first.
    waiting: Vec<(Range, u32)>,
    here: Vec<(Range, u32)>,
    row: Option<u32>,
}

impl TableSweep {
    fn new(eng: &Engine, sheet: u32) -> Self {
        let mut waiting: Vec<(Range, u32)> = eng
            .tables
            .iter()
            .enumerate()
            .filter(|(_, t)| t.sheet == sheet)
            .map(|(i, t)| (t.range, i as u32))
            .collect();
        waiting.sort_by_key(|(r, i)| std::cmp::Reverse((r.r1, *i)));
        Self {
            waiting,
            here: Vec::new(),
            row: None,
        }
    }

    fn at(&mut self, cell: CellRef) -> Option<u32> {
        if self.row != Some(cell.row) {
            self.row = Some(cell.row);
            while let Some(t) = self.waiting.pop_if(|t| t.0.r1 <= cell.row) {
                self.here.push(t);
            }
            self.here.retain(|t| t.0.r2 >= cell.row);
        }
        self.here.iter().find(|t| t.0.contains(cell)).map(|t| t.1)
    }
}

/// The workbook loaded into the calculator.
struct Loaded {
    eng: Engine,
    /// The formula of the calculator for a cell.
    at: HashMap<Key, u32>,
    /// The formulas that are not calculated, as far as they can be read.
    exprs: HashMap<Key, Option<Arc<Expr>>>,
}

impl Work<'_, '_> {
    fn err(&mut self, path: &str, message: impl Into<String>, hint: Option<String>) {
        if self.problems.len() < 100 {
            self.problems.push(Problem {
                path: path.to_owned(),
                message: message.into(),
                hint,
            });
        }
    }

    fn warn(&mut self, path: &str, message: impl Into<String>, hint: Option<String>) {
        if self.warnings.len() < 100 {
            self.warnings.push(Problem {
                path: path.to_owned(),
                message: message.into(),
                hint,
            });
        }
    }

    fn place(&self, key: Key) -> String {
        format!(
            "{}!{}",
            crate::addr::quote_sheet(&self.book.sheets[key.0].name),
            CellRef::new(key.1, key.2)
        )
    }

    /// The new content a piece of JSON stands for.
    fn spec(&mut self, spec: &EditCellSpec, path: &str) -> Option<SetOp> {
        let path_arc: Arc<str> = Arc::from(path);
        let text = |w: &mut Self, s: &str| -> Option<Value> {
            let s = if s.contains('\r') {
                s.replace("\r\n", "\n").replace('\r', "\n")
            } else {
                s.to_owned()
            };
            if utf16_len(&s) > MAX_TEXT {
                w.err(
                    path,
                    format!(
                        "the text has {} characters; a cell holds {MAX_TEXT}",
                        utf16_len(&s)
                    ),
                    None,
                );
                return None;
            }
            Some(Value::text(s))
        };
        let plain = |w: &mut Self, v: &Json| -> Option<Body> {
            match v {
                Json::Null => Some(Body::Blank),
                Json::Bool(b) => Some(Body::Value(Value::Bool(*b))),
                Json::Number(n) => match n.as_f64().filter(|f| f.is_finite()) {
                    Some(f) => Some(Body::Value(Value::Num(f))),
                    None => {
                        w.err(path, "the number is too large for a cell", None);
                        None
                    }
                },
                Json::String(s) => {
                    let v = text(w, s)?;
                    if s.starts_with('=') && s.len() > 1 {
                        w.warn(
                            path,
                            format!(
                                "the text \"{}\" looks like a formula and stays text",
                                s.chars().take(40).collect::<String>()
                            ),
                            Some("to calculate it, write { \"formula\": \"=…\" }".into()),
                        );
                    }
                    Some(Body::Value(v))
                }
                _ => {
                    w.err(path, "a value is a text, a number, true or false", None);
                    None
                }
            }
        };
        match spec {
            EditCellSpec::Empty => Some(SetOp {
                body: Body::Blank,
                date: None,
                path: path_arc,
                look: None,
                props: None,
                from: None,
            }),
            EditCellSpec::Value(v) => {
                let body = plain(self, v)?;
                Some(SetOp {
                    body,
                    date: None,
                    path: path_arc,
                    look: None,
                    props: None,
                    from: None,
                })
            }
            EditCellSpec::Full(c) => {
                if c.marks() && !(path.starts_with("/cells/") || path.starts_with("/names/")) {
                    self.err(
                        path,
                        "links, notes and comments are given under \"cells\"",
                        Some("name the cell there, such as { \"cells\": { \"Sales\": { \"B9\": { \"note\": \"…\" } } } }".into()),
                    );
                }
                let props = self.look_of(&c.style.0, &c.props, path);
                if c.only_look() {
                    return Some(SetOp {
                        body: Body::Blank,
                        date: None,
                        path: path_arc,
                        look: None,
                        props,
                        from: None,
                    });
                }
                let given = [
                    c.value.is_some(),
                    c.formula.is_some(),
                    c.date.is_some(),
                    c.time.is_some(),
                    c.datetime.is_some(),
                    c.duration.is_some(),
                    c.error.is_some(),
                ]
                .iter()
                .filter(|g| **g)
                .count();
                if given != 1 {
                    self.err(
                        path,
                        "give exactly one of \"value\", \"formula\", \"date\", \"time\", \"datetime\", \"duration\" and \"error\"",
                        Some("to empty a cell, write null".into()),
                    );
                    return None;
                }
                let offset = if self.book.date1904 { 1462.0 } else { 0.0 };
                let (body, date) = if let Some(v) = &c.value {
                    (plain(self, v)?, None)
                } else if let Some(f) = &c.formula {
                    let body = f.trim_start();
                    let body = body.strip_prefix('=').unwrap_or(body);
                    if body.trim().is_empty() {
                        self.err(path, "the formula is empty", None);
                        return None;
                    }
                    if utf16_len(body) > crate::formula::parse::MAX_FORMULA_LEN {
                        self.err(
                            path,
                            format!(
                                "a formula has up to {} characters",
                                crate::formula::parse::MAX_FORMULA_LEN
                            ),
                            None,
                        );
                        return None;
                    }
                    let is_name = |n: &str| {
                        self.book
                            .names
                            .iter()
                            .any(|d| crate::formula::value::same_name(&d.name, n))
                    };
                    match parse_with(body, &is_name) {
                        Ok(e) => (Body::Formula(Arc::new(e)), None),
                        Err(e) => {
                            let shown: String = body.chars().take(80).collect();
                            self.err(
                                path,
                                format!(
                                    "the formula ={shown} cannot be read: {} (at character {})",
                                    e.message,
                                    e.pos + 1
                                ),
                                e.hint,
                            );
                            return None;
                        }
                    }
                } else if let Some(s) = &c.date {
                    match date::parse_iso(s).filter(|n| n.fract() == 0.0) {
                        Some(n) => (Body::Value(Value::Num(n - offset)), Some(DateKind::Date)),
                        None => {
                            self.err(
                                path,
                                format!("\"{s}\" is not a date Excel can hold"),
                                Some("write a date as \"2026-01-31\"".into()),
                            );
                            return None;
                        }
                    }
                } else if let Some(s) = &c.time {
                    match date::parse_time(s) {
                        Some(n) => (
                            Body::Value(Value::Num(n)),
                            Some(if s.matches(':').count() >= 2 {
                                DateKind::TimeSeconds
                            } else {
                                DateKind::Time
                            }),
                        ),
                        None => {
                            self.err(
                                path,
                                format!("\"{s}\" is not a time of day"),
                                Some("write a time as \"14:30\" or \"14:30:15\"".into()),
                            );
                            return None;
                        }
                    }
                } else if let Some(s) = &c.datetime {
                    match date::parse_iso(s) {
                        Some(n) => (
                            Body::Value(Value::Num(n - offset)),
                            Some(DateKind::DateTime),
                        ),
                        None => {
                            self.err(
                                path,
                                format!("\"{s}\" is not a date with a time"),
                                Some("write it as \"2026-01-31T14:30:00\"".into()),
                            );
                            return None;
                        }
                    }
                } else if let Some(s) = &c.duration {
                    match date::parse_duration(s) {
                        Some(n) => (Body::Value(Value::Num(n)), Some(DateKind::Duration)),
                        None => {
                            self.err(
                                path,
                                format!("\"{s}\" is not a length of time"),
                                Some("write it as \"36:15:00\"".into()),
                            );
                            return None;
                        }
                    }
                } else {
                    let s = c.error.as_deref().unwrap_or_default();
                    match ErrKind::parse(s.trim()).filter(|k| ErrKind::GIVEN.contains(k)) {
                        Some(k) => (Body::Value(Value::Err(k)), None),
                        None => {
                            let all: Vec<&str> =
                                ErrKind::GIVEN.iter().map(|k| k.as_str()).collect();
                            self.err(
                                path,
                                format!("\"{s}\" is not an error value"),
                                Some(format!("one of {}", all.join(", "))),
                            );
                            return None;
                        }
                    }
                };
                Some(SetOp {
                    body,
                    // A format of its own counts more than the usual one.
                    date: date.filter(|_| props.as_ref().is_none_or(|p| p.format.is_none())),
                    path: path_arc,
                    look: None,
                    props,
                    from: None,
                })
            }
        }
    }

    /// Notes new content for a cell, if that cell can take it.
    fn set(&mut self, key: Key, mut op: SetOp) {
        let path = Arc::clone(&op.path);
        let Some(sheet) = self.sheets[key.0].as_ref() else {
            let name = self.book.sheets[key.0].name.clone();
            self.err(&path, format!("\"{name}\" is not a sheet of cells"), None);
            return;
        };
        let at = CellRef::new(key.1, key.2);
        let work = self
            .work
            .saturating_add((sheet.merges.len() + self.wide.len() + self.book.tables.len()) as u64);
        if work > MAX_WORK {
            self.err(
                &path,
                "the changes name too many cells for a workbook with this many merged cells and tables",
                None,
            );
            return;
        }
        self.work = work;
        if let Some((_, r, table)) = self
            .wide
            .iter()
            .find(|(s, r, _)| *s == key.0 && r.contains(at))
        {
            let (a, b) = (r.first(), r.last());
            let place = self.place(key);
            let message = if *table {
                format!("{place} belongs to a data table ({a}:{b}), which Heseb does not change")
            } else {
                format!(
                    "{place} is one of the cells an array formula fills ({a}:{b}), too many for Heseb to change"
                )
            };
            self.err(&path, message, None);
            return;
        }
        // Excel repairs a file whose table and header cells disagree.
        let header =
            self.book.tables.iter().find(|t| {
                t.sheet == key.0 && t.header && t.range.r1 == key.1 && t.range.contains(at)
            });
        if let Some(t) = header {
            let name = t.columns.get((key.2 - t.range.c1) as usize);
            let same = matches!((&op.body, name), (Body::Value(Value::Text(new)), Some(old)) if **new == **old);
            if !same && !self.renaming {
                let old = name.map_or("", String::as_str);
                match columns::header_of(&op.body) {
                    Ok(name) => {
                        let table = t.name.clone();
                        op.body = Body::Value(Value::text(old));
                        op.date = None;
                        self.renamed.push(columns::Renamed {
                            table,
                            column: (key.2 - t.range.c1) as usize,
                            name,
                            path: Arc::clone(&path),
                        });
                    }
                    Err(why) => {
                        let message = format!("{}: {why}", self.place(key));
                        self.err(&path, message, None);
                        return;
                    }
                }
            }
        }
        if let Some(m) = sheet
            .merges
            .iter()
            .find(|m| m.contains(at) && (m.r1, m.c1) != (key.1, key.2))
        {
            let first = CellRef::new(m.r1, m.c1);
            let place = self.place(key);
            self.err(
                &path,
                format!("{place} lies inside merged cells and shows nothing of its own"),
                Some(format!("set {first}, the first cell of the merged range")),
            );
            return;
        }
        self.bytes = self.bytes.saturating_add(match &op.body {
            Body::Blank => 0,
            Body::Value(Value::Text(t)) => t.len(),
            Body::Value(_) => 16,
            Body::Formula(e) => {
                let mut bytes = 0usize;
                e.walk(|e| {
                    bytes += std::mem::size_of::<Expr>() + 16;
                    if let Expr::Str(s)
                    | Expr::Name(s)
                    | Expr::Optional(s)
                    | Expr::Func(s)
                    | Expr::Call(s, _) = e
                    {
                        bytes += s.len();
                    }
                });
                bytes
            }
        });
        if self.bytes > MAX_NEW_BYTES {
            self.err(
                &path,
                format!("the new content of all cells has more than {MAX_NEW_BYTES} bytes"),
                None,
            );
            return;
        }
        if self.ops.len() as u64 >= self.limits.cells {
            self.err(
                &path,
                format!("the changes name more than {} cells", self.limits.cells),
                None,
            );
            return;
        }
        if let Some(old) = self.ops.get(&key) {
            let place = self.place(key);
            let other = Arc::clone(&old.path);
            self.err(
                &path,
                format!("{place} is set twice, here and by {other}"),
                Some("name every cell once, also where a range or a name covers it".into()),
            );
            return;
        }
        self.ops.insert(key, op);
    }

    /// Notes which cells the array formulas and data tables of the file
    /// fill.
    fn index_arrays(&mut self) -> Result<(), String> {
        let mut members: HashMap<Key, Key> = HashMap::new();
        let mut work = 0u64;
        // An empty formula stands at times in the cells that another fills.
        for sheet in self.sheets.iter_mut().flatten() {
            for c in &mut sheet.cells {
                let empty = |f: &crate::book::FormulaIx| {
                    f.text.is_empty() && matches!(f.kind, FormulaKind::Normal)
                };
                if c.formula.as_deref().is_some_and(empty) {
                    c.formula = None;
                }
            }
        }
        for (si, sheet) in self.sheets.iter().enumerate() {
            let Some(sheet) = sheet else {
                continue;
            };
            let twice = || {
                format!(
                    "two formulas of the sheet \"{}\" fill the same cell",
                    self.book.sheets[si].name
                )
            };
            for c in &sheet.cells {
                let Some(f) = &c.formula else {
                    continue;
                };
                let at = CellRef::new(c.row, c.col);
                let (r, table) = match &f.kind {
                    FormulaKind::Array { range: Some(r) } if r.area() > 1 => (*r, false),
                    FormulaKind::DataTable { range } => (range.unwrap_or(Range::cell(at)), true),
                    _ => continue,
                };
                let owner = (si, c.row, c.col);
                if !table
                    && r.area() <= MAX_ARRAY_FILL
                    && members.len() + r.area() as usize <= MAX_ARRAY_CELLS
                    && r.contains(at)
                {
                    self.arrays.insert(owner, r);
                    for row in r.r1..=r.r2 {
                        for col in r.c1..=r.c2 {
                            if (row, col) != (c.row, c.col)
                                && members.insert((si, row, col), owner).is_some()
                            {
                                return Err(twice());
                            }
                        }
                    }
                    continue;
                }
                if self.wide.len() >= MAX_WIDE {
                    return Err(
                        "the workbook has more large array formulas and data tables than Heseb follows"
                            .into(),
                    );
                }
                self.wide.push((si, r, table));
                for row in sheet.rows_in(r) {
                    work += 1;
                    if work > MAX_WORK {
                        return Err("the array formulas of the workbook fill too many rows".into());
                    }
                    for m in sheet.cells_in(row, r.c1, r.c2) {
                        if m.formula.is_none()
                            && members.insert((si, m.row, m.col), owner).is_some()
                        {
                            return Err(twice());
                        }
                    }
                }
            }
            // A cell with a formula of its own is not filled by another.
            for c in sheet.cells.iter().filter(|c| c.formula.is_some()) {
                members.remove(&(si, c.row, c.col));
            }
        }
        self.members = members;
        Ok(())
    }

    /// The value a cell of the file holds.
    fn cached(&self, sheet: &SheetIndex, c: &CellIx) -> Value {
        let raw = c.value.map(|v| sheet.slice(v));
        match c.kind {
            CellKind::Number => raw
                .and_then(|v| v.trim().parse::<f64>().ok())
                .filter(|n| n.is_finite())
                .map_or(Value::Empty, Value::Num),
            CellKind::Shared => raw
                .and_then(|v| v.trim().parse::<usize>().ok())
                .and_then(|i| self.book.strings.get(i))
                .map_or(Value::Empty, |s| Value::text(&s.text)),
            CellKind::Str => raw.map_or(Value::Empty, |v| {
                Value::text(crate::book::unescape_x(&crate::xml::unescape(v)))
            }),
            CellKind::Inline => c.inline.as_deref().map_or(Value::Empty, Value::text),
            CellKind::Bool => raw.map_or(Value::Empty, |v| {
                Value::Bool(matches!(v.trim(), "1" | "true"))
            }),
            CellKind::Error => raw.map_or(Value::Empty, |v| {
                Value::Err(ErrKind::parse(v.trim()).unwrap_or(ErrKind::Value))
            }),
            CellKind::Date => raw.map_or(Value::Empty, |v| match date::parse_iso(v.trim()) {
                Some(n) if self.book.date1904 => Value::Num(n - date::FROM_1904),
                Some(n) => Value::Num(n),
                None => Value::text(v),
            }),
        }
    }

    /// Whether a cell holds an error value Heseb has no name for. What it
    /// does to the formulas that read it is not known.
    fn odd_error(&self, sheet: &SheetIndex, c: &CellIx) -> bool {
        c.kind == CellKind::Error
            && c.value
                .is_some_and(|v| ErrKind::parse(sheet.slice(v).trim()).is_none())
    }

    /// The rows of a sheet that are not shown, and whether a filter hides
    /// them.
    fn hidden_rows(&self, si: usize, sheet: &SheetIndex) -> HashMap<u32, bool> {
        let mut filters: Vec<(u32, u32)> = self
            .book
            .tables
            .iter()
            .filter(|t| t.sheet == si)
            .filter_map(|t| t.filter)
            .chain(sheet.filter)
            .map(|r| (r.r1, r.r2))
            .collect();
        filters.sort_unstable();
        let mut next = 0;
        let mut reach: Option<u32> = None;
        let mut out = HashMap::new();
        for r in sheet.rows.iter().filter(|r| r.hidden) {
            while let Some((_, to)) = filters.get(next).filter(|f| f.0 <= r.row) {
                reach = reach.max(Some(*to));
                next += 1;
            }
            out.insert(r.row, reach.is_some_and(|to| r.row <= to));
        }
        out
    }

    /// Puts the workbook into a calculator. With `changed`, the new
    /// content stands in place of the old, and formulas that Heseb cannot
    /// calculate or that are in `distrust` count as unknown. Without it
    /// they count as the value the file has for them, so that the formulas
    /// that read them can be compared as well.
    fn load(&mut self, changed: bool, distrust: &HashSet<Key>) -> Loaded {
        let mut eng = Engine::new();
        eng.closed = self.limits.closed;
        for s in &self.book.sheets {
            eng.add_sheet(&s.name);
        }
        for t in &self.book.tables {
            eng.add_table(TableInfo {
                name: t.name.clone(),
                sheet: t.sheet as u32,
                range: t.range,
                header: t.header,
                totals: t.totals,
                columns: t.columns.clone(),
            });
        }
        // A name that means another cell for every cell is not known here,
        // nor one that cannot be read. A formula that uses it is neither.
        let mut bodies: Vec<Option<Arc<Expr>>> = Vec::new();
        for n in &self.book.names {
            let scope = n.scope.map(|s| s as u32);
            let body = n.refers.trim();
            let body = body.strip_prefix('=').unwrap_or(body);
            let body = (body.len() <= crate::formula::parse::MAX_FORMULA_LEN)
                .then(|| parse_stored(body).ok())
                .flatten()
                .map(Arc::new);
            match &body {
                Some(e) if fixed(e) => eng.define_name(&n.name, scope, Arc::clone(e)),
                _ => eng.forget_name(&n.name, scope),
            }
            bodies.push(body);
        }
        // The same for a name that holds what Heseb does not know, or that
        // uses one of these.
        let names: Vec<NameIn> = (self.book.names.iter().zip(&bodies))
            .map(|(n, e)| NameIn {
                name: &n.name,
                sheet: n.scope.map(|s| self.book.sheets[s].name.as_str()),
                expr: e.as_deref(),
                text: &n.refers,
            })
            .collect();
        let graph = NameGraph::new(&names);
        let unknown = self.book.names.iter().zip(&bodies).enumerate();
        let unknown = unknown.filter(|(_, (n, e))| {
            let scope = n.scope.map_or(0, |s| s as u32);
            let known = |e: &Arc<Expr>| fixed(e) && sound(e, &eng, scope, CellRef::new(0, 0), None);
            !e.as_ref().is_some_and(known)
        });
        let unknown = graph.spread(unknown.map(|(i, _)| (i, ())).collect());
        for (n, _) in (self.book.names.iter().zip(unknown)).filter(|(_, u)| u.is_some()) {
            eng.forget_name(&n.name, n.scope.map(|s| s as u32));
        }
        if changed {
            let ways = names.iter().enumerate().filter_map(|(i, n)| {
                let what = match n.expr {
                    Some(e) => first_way_out(e, n.text, &|name| graph.knows(name, n.sheet)),
                    None => crate::book::calls_out(n.text),
                };
                Some((i, what?))
            });
            let ways = graph.spread(ways.collect());
            if eng.closed {
                let unclear = names.iter().enumerate().filter(|(_, n)| {
                    let is_name = |name: &str| graph.knows(name, n.sheet);
                    n.expr.is_none_or(|e| calls_unknown(e, n.text, &is_name))
                });
                let unclear = graph.spread(unclear.map(|(i, _)| (i, ())).collect());
                let unclear = names.iter().zip(unclear).filter(|(_, u)| u.is_some());
                eng.unclear = unclear.map(|(n, _)| name_key(n.name, n.sheet)).collect();
            }
            let ways = names.iter().zip(ways);
            eng.reaching = ways
                .filter_map(|(n, what)| Some((name_key(n.name, n.sheet), what?)))
                .collect();
        }
        eng.iterates = self.book.iterates;
        let mut at: HashMap<Key, u32> = HashMap::new();
        let mut exprs: HashMap<Key, Option<Arc<Expr>>> = HashMap::new();
        // How the workbook calculates, where Heseb does it otherwise.
        eng.from_1904 = self.book.date1904;
        let frozen = if self.book.as_shown {
            Some("the workbook calculates with the numbers as they are shown")
        } else {
            None
        };
        let mut nodes = 0u64;
        for (si, sheet) in self.sheets.iter().enumerate() {
            let Some(sheet) = sheet else {
                continue;
            };
            eng.sheets[si].hidden_rows = self.hidden_rows(si, sheet);
            let mut tables = TableSweep::new(&eng, si as u32);
            let masters = shared_formulas(sheet);
            for c in &sheet.cells {
                let key = (si, c.row, c.col);
                if changed && self.ops.contains_key(&key) {
                    continue;
                }
                let cell = CellRef::new(c.row, c.col);
                let Some(f) = &c.formula else {
                    if self.members.contains_key(&key) {
                        // Its formula fills it.
                    } else if self.odd_error(sheet, c) {
                        eng.set_opaque(si as u32, cell, ODD_ERROR);
                    } else {
                        eng.set_value(si as u32, cell, self.cached(sheet, c));
                    }
                    continue;
                };
                let expr = if nodes > MAX_NODES {
                    None
                } else {
                    match &f.kind {
                        FormulaKind::Normal | FormulaKind::Array { .. } => {
                            parse_stored(&f.text).ok()
                        }
                        FormulaKind::SharedMaster { group, .. } => {
                            masters.get(group).and_then(|m| m.1.clone())
                        }
                        FormulaKind::SharedUse { group } => {
                            masters.get(group).and_then(|(from, e)| {
                                shift(
                                    e.as_ref()?,
                                    i64::from(c.row) - i64::from(from.row),
                                    i64::from(c.col) - i64::from(from.col),
                                )
                            })
                        }
                        FormulaKind::DataTable { .. } => None,
                    }
                };
                if let Some(e) = &expr {
                    e.walk(|_| nodes += 1);
                }
                let table = tables.at(cell);
                let expr = expr.map(Arc::new);
                let fills = self.arrays.get(&key).copied();
                let wide = fills.is_none()
                    && matches!(&f.kind, FormulaKind::Array { range: Some(r) } if r.area() > 1);
                // What a plain formula takes of several values by its place.
                let plain = match (&expr, &f.kind) {
                    (None, _) | (_, FormulaKind::Array { .. }) => None,
                    (Some(e), _) => settled(&eng, e, si as u32),
                };
                let array = matches!(f.kind, FormulaKind::Array { .. });
                let why = match &expr {
                    None => Some("Heseb cannot read the formula"),
                    Some(_) if wide => Some("it fills more cells than Heseb follows"),
                    Some(_) if frozen.is_some() => frozen,
                    Some(_) if distrust.contains(&key) => {
                        Some("Heseb does not calculate it as the file says")
                    }
                    Some(e) if !sound(e, &eng, si as u32, cell, table) => {
                        Some("Heseb cannot calculate the formula")
                    }
                    Some(_) if !array && plain.is_none() => {
                        Some("Excel takes one of several values by its place")
                    }
                    Some(_) => None,
                };
                let idx = match (why, expr) {
                    (None, Some(e)) => match fills {
                        Some(r) if !c.dynamic => eng.set_fitted_array(si as u32, cell, e, table, r),
                        Some(r) => eng.set_array(si as u32, cell, e, table, r),
                        None => match &f.kind {
                            // Saved with one value, it may give more now.
                            FormulaKind::Array { .. } if c.dynamic => {
                                eng.set_array(si as u32, cell, e, table, Range::cell(cell))
                            }
                            FormulaKind::Array { .. } => {
                                eng.set_single_array(si as u32, cell, e, table)
                            }
                            _ => {
                                let plain = plain.unwrap_or_else(|| Arc::clone(&e));
                                if !Arc::ptr_eq(&plain, &e) {
                                    // Excel shows it with an @.
                                    eng.note_formula(si as u32, cell, None);
                                }
                                eng.set_plain(si as u32, cell, plain, table)
                            }
                        },
                    },
                    (why, expr) => {
                        exprs.insert(key, expr.clone());
                        if !changed && c.value.is_some() && !self.odd_error(sheet, c) {
                            eng.set_value(si as u32, cell, self.cached(sheet, c));
                            eng.note_formula(si as u32, cell, expr);
                            continue;
                        }
                        let idx = eng.set_opaque(si as u32, cell, why.unwrap_or_default());
                        if array && c.dynamic {
                            eng.may_fill(idx);
                        }
                        idx
                    }
                };
                at.insert(key, idx);
            }
        }
        // The cells filled by formulas that are not calculated.
        for (key, owner) in &self.members {
            if !exprs.contains_key(owner) || (changed && self.ops.contains_key(key)) {
                continue;
            }
            let cell = CellRef::new(key.1, key.2);
            if let Some(idx) = at.get(owner) {
                eng.set_filled(key.0 as u32, cell, *idx);
            } else if let Some(sheet) = self.sheets[key.0].as_ref() {
                if let Some(c) = sheet.cell(key.1, key.2) {
                    eng.set_value(key.0 as u32, cell, self.cached(sheet, c));
                }
            }
        }
        if changed {
            let ops: Vec<(Key, Body, Arc<str>, Option<Source>)> = self
                .ops
                .iter()
                .map(|(k, op)| (*k, op.body.clone(), Arc::clone(&op.path), op.from))
                .collect();
            for (key, body, path, from) in ops {
                if self.problems.len() >= 100 {
                    break;
                }
                let cell = CellRef::new(key.1, key.2);
                match body {
                    Body::Blank => {}
                    Body::Value(v) => eng.set_value(key.0 as u32, cell, v),
                    Body::Formula(e) => {
                        let table = eng.table_at(key.0 as u32, cell);
                        if let Some(from) = from {
                            // A copy is one more formula that asks outside.
                            for f in note_copy(&e, None, &eng, key.0 as u32) {
                                self.err(&path, f.message, f.hint);
                            }
                            // It stands in the file already, and is treated
                            // as it is there.
                            let si = key.0 as u32;
                            let plain = settled(&eng, &e, si);
                            let why = if frozen.is_some() {
                                frozen
                            } else if from.cell.is_some_and(|k| distrust.contains(&k)) {
                                Some("Heseb does not calculate it as the file says")
                            } else if !sound(&e, &eng, si, cell, table) {
                                Some("Heseb cannot calculate the formula")
                            } else if !from.array && plain.is_none() {
                                Some("Excel takes one of several values by its place")
                            } else {
                                None
                            };
                            let idx = match why {
                                Some(why) => eng.set_opaque(si, cell, why),
                                // As where it was carried on from.
                                None if from.more.is_some() => {
                                    eng.set_array(si, cell, e, table, Range::cell(cell))
                                }
                                None if from.array => eng.set_single_array(si, cell, e, table),
                                None => eng.set_plain(si, cell, plain.unwrap_or(e), table),
                            };
                            at.insert(key, idx);
                            continue;
                        }
                        let findings = check(&e, &eng, key.0 as u32, cell, table);
                        for f in findings {
                            let shown: String =
                                crate::formula::ast::display(&e).chars().take(60).collect();
                            self.err(
                                &path,
                                format!("the formula ={shown}: {}", f.message),
                                f.hint,
                            );
                        }
                        let idx = match frozen {
                            Some(why) => eng.set_opaque(key.0 as u32, cell, why),
                            None => eng.set_formula(key.0 as u32, cell, e, table),
                        };
                        at.insert(key, idx);
                    }
                }
            }
        }
        if changed {
            self.note_copied_sheets(&eng);
            // A rule that holds for more cells than before asks outside once
            // for each of them.
            for (si, text) in std::mem::take(&mut self.wider_rules) {
                let found = match parse_stored(&text) {
                    Ok(e) => note_copy(&e, Some(&text), &eng, si as u32),
                    Err(_) => note_text(&text, &eng),
                };
                let sheet = self.book.sheets[si].name.clone();
                for f in found {
                    let message = format!("a rule on the sheet \"{sheet}\": {}", f.message);
                    self.err("", message, f.hint);
                }
            }
        }
        if let Some((message, hint)) = outside_warning(&eng) {
            // First, so that no number of others hides it.
            if self.warnings.iter().all(|w| w.message != message) {
                let (path, hint) = (String::new(), Some(hint));
                self.warnings.insert(
                    0,
                    Problem {
                        path,
                        message,
                        hint,
                    },
                );
            }
        }
        // The file as it stands is calculated without a clock: what asks
        // for the time cannot give the value the file has stored.
        eng.now = if changed { self.now } else { None };
        eng.max_steps = self.limits.calc_steps;
        eng.max_filled = self.limits.cells as usize;
        // The file says which cells its results fill.
        eng.sizes_told = !changed;
        eng.deadline = self.limits.calc_time.map(|d| Instant::now() + d);
        if self.problems.is_empty() {
            eng.calculate();
        }
        Loaded { eng, at, exprs }
    }

    /// Each formula of a sheet that is a copy is one more that asks outside.
    fn note_copied_sheets(&mut self, eng: &Engine) {
        let mut found: Vec<(String, Option<String>)> = Vec::new();
        for si in std::mem::take(&mut self.copied) {
            let Some(sheet) = self.sheets[si].as_ref() else {
                continue;
            };
            let name = &self.book.sheets[si].name;
            let mut texts: HashSet<&str> = HashSet::new();
            for f in sheet.cells.iter().filter_map(|c| c.formula.as_ref()) {
                if found.len() >= 100 || f.text.is_empty() || !texts.insert(&f.text) {
                    continue;
                }
                let notes = match parse_stored(&f.text) {
                    Ok(e) => note_copy(&e, Some(&f.text), eng, si as u32),
                    Err(_) => note_text(&f.text, eng),
                };
                found.extend(notes.into_iter().map(|n| {
                    let message = format!("the copied sheet \"{name}\": {}", n.message);
                    (message, n.hint)
                }));
            }
        }
        for (message, hint) in found {
            self.err("/sheets", message, hint);
        }
    }

    /// Compares what the calculator gives for the file as it stands with
    /// what the file has stored. Gives the formulas that differ, and those
    /// that cannot be compared.
    fn compare(&self, before: &Loaded) -> (HashSet<Key>, HashSet<Key>) {
        let mut distrust = HashSet::new();
        let mut unchecked = HashSet::new();
        for (si, sheet) in self.sheets.iter().enumerate() {
            let Some(sheet) = sheet else {
                continue;
            };
            for c in sheet.cells.iter().filter(|c| c.formula.is_some()) {
                let key = (si, c.row, c.col);
                let Some(idx) = before.at.get(&key) else {
                    // Not calculated at all.
                    continue;
                };
                if c.value.is_none() {
                    unchecked.insert(key);
                    continue;
                }
                match &before.eng.formulas[*idx as usize].outcome {
                    Outcome::Value(v) => {
                        if self.odd_error(sheet, c)
                            || !near_value(&scalar(v.clone()), &self.cached(sheet, c))
                        {
                            distrust.insert(key);
                        }
                    }
                    Outcome::Unknown(why) if why.ends_with(NO_CLOCK) => {
                        unchecked.insert(key);
                    }
                    _ => {
                        distrust.insert(key);
                    }
                }
            }
        }
        // An array formula is trusted if all its cells are right.
        for (member, owner) in &self.members {
            if !before.at.contains_key(owner) || distrust.contains(owner) {
                continue;
            }
            let Some(sheet) = self.sheets[member.0].as_ref() else {
                continue;
            };
            let stored = sheet
                .cell(member.1, member.2)
                .map_or(Value::Empty, |c| self.cached(sheet, c));
            let same = match before.eng.cell(member.0 as u32, member.1, member.2) {
                Ok(v) => near_value(&scalar(v), &stored),
                Err(_) => unchecked.contains(owner),
            };
            if !same && !unchecked.contains(owner) {
                distrust.insert(*owner);
            }
        }
        (distrust, unchecked)
    }

    fn has_formulas(&self) -> bool {
        self.sheets
            .iter()
            .flatten()
            .any(|s| s.cells.iter().any(|c| c.formula.is_some()))
    }

    /// Calculates the file as it stands and compares. The cells are named
    /// by where they stand after the tables have grown.
    fn earlier(&mut self, growths: &[grow::Growth]) -> Earlier {
        let before = self.load(false, &HashSet::new());
        let (distrust, unsure) = self.compare(&before);
        let mut was: HashMap<Key, Value> = before
            .at
            .keys()
            .filter_map(|k| Some((*k, Work::outcome(&before, *k)?)))
            .collect();
        for (member, owner) in &self.members {
            if was.contains_key(owner) {
                if let Ok(v) = before.eng.cell(member.0 as u32, member.1, member.2) {
                    was.insert(*member, scalar(v));
                }
            }
        }
        let all = Earlier {
            distrust,
            unsure,
            was,
        };
        if growths.is_empty() {
            return all;
        }
        let moves = grow::Moves::new(growths);
        all.moved(|k| moves.after(k))
    }

    /// The value the calculator has for a formula, if it has one.
    fn outcome(loaded: &Loaded, key: Key) -> Option<Value> {
        let idx = *loaded.at.get(&key)?;
        match &loaded.eng.formulas[idx as usize].outcome {
            Outcome::Value(v) => Some(scalar(v.clone())),
            _ => None,
        }
    }
}

/// What the calculator and the file say of each formula before any change.
struct Earlier {
    /// The formulas Heseb does not calculate as the file says.
    distrust: HashSet<Key>,
    /// Those that cannot be compared.
    unsure: HashSet<Key>,
    /// What Heseb gave for each. A result counts as changed if Heseb gives
    /// another one now, however small the difference; next to the stored
    /// one it may differ in the last digits all the time.
    was: HashMap<Key, Value>,
}

impl Earlier {
    /// Without cells that are no longer there.
    fn without(mut self, gone: impl Fn(&Key) -> bool) -> Self {
        self.distrust.retain(|k| !gone(k));
        self.unsure.retain(|k| !gone(k));
        self.was.retain(|k, _| !gone(k));
        self
    }

    /// The same for cells that have moved.
    fn moved(self, to: impl Fn(Key) -> Key) -> Self {
        Self {
            distrust: self.distrust.into_iter().map(&to).collect(),
            unsure: self.unsure.into_iter().map(&to).collect(),
            was: self.was.into_iter().map(|(k, v)| (to(k), v)).collect(),
        }
    }
}

/// What is known of a formula that was in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    /// It gives what it gave.
    Clean,
    /// It gives something else, or nobody knows what.
    Dirty,
    /// Heseb cannot calculate it; whether its inputs changed is not yet
    /// looked up.
    Open,
    /// Being looked up.
    Busy,
}

/// A cell whose content may differ from the file.
#[derive(Debug, Clone, Copy)]
enum Hot {
    /// The changes set it.
    Changed,
    /// A formula, or a cell a formula fills.
    Formula(Key),
}

/// Finds out whether a formula reads anything that changed.
struct Reach<'x> {
    eng: &'x Engine,
    exprs: &'x HashMap<Key, Option<Arc<Expr>>>,
    at: &'x HashMap<Key, u32>,
    hot: Vec<BTreeMap<(u32, u32), Hot>>,
    marks: HashMap<Key, Mark>,
    budget: u64,
    /// Whether the changes say what time it is.
    clock: bool,
    /// The places of pivot tables that Excel will fill anew.
    anew: Vec<(usize, Range)>,
}

impl Reach<'_> {
    /// The cells a formula names, or false if they cannot all be told.
    fn reads(
        &mut self,
        expr: &Expr,
        sheet: usize,
        cell: CellRef,
        out: &mut Vec<(usize, Range)>,
    ) -> bool {
        let eng = self.eng;
        let clock = self.clock;
        // Each name is followed once, however often it occurs.
        let mut seen: HashSet<(usize, usize)> = HashSet::new();
        let mut todo: Vec<(&Expr, usize)> = vec![(expr, sheet)];
        while let Some((e, sheet)) = todo.pop() {
            let mut ok = true;
            let mut nodes = 0u64;
            let mut names: Vec<&str> = Vec::new();
            // Names that LET and LAMBDA give to values inside the formula.
            let mut inner: HashSet<String> = HashSet::new();
            e.walk(|e| {
                nodes += 1;
                inner.extend(bound_names(e).map(str::to_lowercase));
                match e {
                    Expr::Ref(r) => {
                        let s = match &r.sheet {
                            None => Some(sheet),
                            Some(SheetRef::One(n)) => eng.sheet_by_name(n).map(|s| s as usize),
                            Some(SheetRef::Span(..)) => None,
                        };
                        match s {
                            Some(s) if out.len() < 10_000 => out.push((s, r.area.range)),
                            _ => ok = false,
                        }
                    }
                    Expr::Name(n) => names.push(n.as_str()),
                    Expr::Table(t) => {
                        let idx = if t.table.is_empty() {
                            eng.table_at(sheet as u32, cell)
                        } else {
                            eng.table_by_name(&t.table)
                        };
                        // Only the cells meant: a column that reads its
                        // own row does not read itself.
                        let cx = EvalCx::new(eng, sheet as u32, cell, idx);
                        match cx.table_area(t) {
                            Ok(a) if out.len() < 10_000 => out.push((a.sheet as usize, a.range)),
                            _ => ok = false,
                        }
                    }
                    Expr::Func(name)
                        if matches!(name.as_str(), "INDIRECT" | "OFFSET" | "CELL" | "INFO")
                            || clock && matches!(name.as_str(), "TODAY" | "NOW") =>
                    {
                        ok = false;
                    }
                    // What these read is decided while they are calculated.
                    Expr::Binary(BinOp::Range, ..) | Expr::Unary(UnOp::Spill, _) => ok = false,
                    Expr::Call(name, args) => {
                        let upper = name.to_ascii_uppercase();
                        match upper.as_str() {
                            "INDIRECT" | "OFFSET" | "CELL" | "INFO" | "ANCHORARRAY" => ok = false,
                            "TODAY" | "NOW" if clock => ok = false,
                            // The range to add up takes the size of the range
                            // to look at, whatever size it is written with.
                            "SUMIF" | "AVERAGEIF" => {
                                if let (Some(a), Some(b)) = (args.first(), args.get(2)) {
                                    ok &= match (a.unparen(), b.unparen()) {
                                        (Expr::Ref(a), Expr::Ref(b)) => {
                                            let (a, b) = (a.area.range, b.area.range);
                                            a.rows() <= b.rows() && a.cols() <= b.cols()
                                        }
                                        (Expr::Table(_), Expr::Table(_)) => true,
                                        _ => false,
                                    };
                                }
                            }
                            // A name can hold a function.
                            _ if functions::lookup(&upper).is_none() => names.push(name.as_str()),
                            _ => {}
                        }
                    }
                    _ => {}
                }
            });
            if !ok || self.budget < nodes {
                return false;
            }
            self.budget -= nodes;
            for n in names {
                let Some(def) = eng.name(n, sheet as u32) else {
                    if inner.contains(&n.to_lowercase()) {
                        continue;
                    }
                    return false;
                };
                if !def.known {
                    return false;
                }
                let home = def.scope.map_or(sheet, |s| s as usize);
                if seen.insert((Arc::as_ptr(&def.expr) as usize, home)) {
                    todo.push((&def.expr, home));
                }
            }
        }
        true
    }

    /// Whether a formula that was in the file may give another result than
    /// the stored one. In doubt, yes.
    fn affected(&mut self, key: Key, depth: u32) -> bool {
        match self.marks.get(&key).copied() {
            Some(Mark::Clean) => return false,
            Some(Mark::Open) => {}
            _ => return true,
        }
        if depth > 64 {
            return true;
        }
        self.marks.insert(key, Mark::Busy);
        let verdict = self.reads_changed(key, depth);
        self.marks
            .insert(key, if verdict { Mark::Dirty } else { Mark::Clean });
        verdict
    }

    fn reads_changed(&mut self, key: Key, depth: u32) -> bool {
        let expr = match self.exprs.get(&key) {
            Some(e) => e.clone(),
            None => self
                .at
                .get(&key)
                .map(|i| Arc::clone(&self.eng.formulas[*i as usize].expr)),
        };
        let Some(expr) = expr else {
            return true;
        };
        let mut ranges = Vec::new();
        if !self.reads(&expr, key.0, CellRef::new(key.1, key.2), &mut ranges) {
            return true;
        }
        let mut next: Vec<Key> = Vec::new();
        for (sheet, r) in ranges {
            let Some(hot) = self.hot.get(sheet) else {
                return true;
            };
            if self.anew.iter().any(|(s, a)| *s == sheet && a.overlaps(&r)) {
                return true;
            }
            // A result whose size may have changed may fill these cells now.
            for f in self.eng.may_be_filled_by(sheet as u32, &r) {
                let fm = &self.eng.formulas[f as usize];
                let owner = (fm.sheet as usize, fm.cell.row, fm.cell.col);
                match self.marks.get(&owner) {
                    _ if owner == key => {}
                    Some(Mark::Open) => next.push(owner),
                    Some(Mark::Clean) | None => {}
                    Some(_) => return true,
                }
            }
            for (&(_, col), what) in hot.range((r.r1, 0)..=(r.r2, u32::MAX)) {
                if self.budget == 0 {
                    return true;
                }
                self.budget -= 1;
                if col < r.c1 || col > r.c2 {
                    continue;
                }
                match what {
                    Hot::Changed => return true,
                    Hot::Formula(k) if *k == key => {}
                    Hot::Formula(k) => match self.marks.get(k) {
                        Some(Mark::Clean) => {}
                        Some(Mark::Open) => next.push(*k),
                        _ => return true,
                    },
                }
            }
        }
        next.sort_unstable();
        next.dedup();
        next.into_iter().any(|k| self.affected(k, depth + 1))
    }

    /// Whether something in a range may differ from the file.
    fn changes_in(&mut self, sheet: usize, r: Range) -> bool {
        let Some(hot) = self.hot.get(sheet) else {
            return true;
        };
        let here: Vec<Hot> = hot
            .range((r.r1, 0)..=(r.r2, u32::MAX))
            .filter(|((_, col), _)| (r.c1..=r.c2).contains(col))
            .map(|(_, what)| *what)
            .collect();
        self.budget = self.budget.saturating_sub(here.len() as u64);
        here.into_iter().any(|what| match what {
            Hot::Changed => true,
            Hot::Formula(k) => self.affected(k, 0),
        })
    }
}

/// Reads the instructions.
fn read_edit(
    json: &str,
    data: Handed<'_>,
    limits: &Limits,
) -> Result<(Edit, Option<Json>, StyleSheet, bool), Error> {
    let bytes = json.len();
    if bytes > limits.input_bytes {
        return Err(Error::Invalid(vec![Problem {
            path: String::new(),
            message: format!(
                "the instructions have {bytes} bytes; the limit is {}",
                limits.input_bytes
            ),
            hint: None,
        }]));
    }
    let mut cx = Cx::new(64);
    let crate::Description { value, sets, words } =
        crate::read_description(json, data, limits, crate::filling::For::Changes, &mut cx)?;
    if value.get("sheets").is_some_and(Json::is_object) {
        return Err(Error::Invalid(vec![Problem {
            path: "/sheets".into(),
            message: "expected a list of steps, found an object".into(),
            hint: Some("write \"sheets\": [{ \"copy\": \"May\", \"as\": \"June\" }]; the content of a sheet goes under \"cells\": { \"May\": { \"B2\": 42 } }".into()),
        }]));
    }
    let edit = Edit::decode(&value, &mut cx);
    let none = BTreeMap::new();
    let named = edit.as_ref().map_or(&none, |e| &e.styles);
    let named = cx.key("styles", |cx| StyleSheet::decode(named, cx));
    if let Some(e) = &edit {
        twice_named(e, &mut cx);
    }
    let problems = cx.finish();
    match edit {
        Some(mut e) if problems.is_empty() => {
            e.data = sets;
            if e.heseb != crate::model::FORMAT_VERSION {
                return Err(Error::Invalid(vec![Problem {
                    path: "/heseb".into(),
                    message: format!(
                        "this is version {} of the format; this build reads version {}",
                        e.heseb,
                        crate::model::FORMAT_VERSION
                    ),
                    hint: Some("write \"heseb\": 1".into()),
                }]));
            }
            // Who says the language or the region means their currency.
            let silent = e.currency.is_none() && e.lang.is_none() && e.region.is_none();
            Ok((e, words, named, silent && currency::is_asked(&value)))
        }
        _ => Err(Error::Invalid(problems)),
    }
}

/// Sheets are named without regard to case, as in Excel: two keys that name
/// the same sheet would have one of them lost.
fn twice_named(e: &Edit, cx: &mut Cx) {
    fn check<V>(key: &str, map: &BTreeMap<String, V>, cx: &mut Cx) {
        let mut seen: HashMap<String, &str> = HashMap::new();
        for name in map.keys() {
            let low = name.trim().to_lowercase();
            if let Some(first) = seen.insert(low, name) {
                let path = format!("/{key}/{}", esc(name));
                cx.error_at(
                    &path,
                    format!("\"{first}\" and \"{name}\" name the same sheet"),
                    Some("put what is asked of it under one of them".into()),
                );
            }
        }
    }
    check("cells", &e.cells, cx);
    check("columns", &e.columns, cx);
    check("row_heights", &e.row_heights, cx);
    check("rows", &e.rows, cx);
    check("add", &e.add, cx);
    check("remove", &e.remove, cx);
    check("layout", &e.layout, cx);
}

fn read_limits(limits: &Limits) -> ReadLimits {
    let mut out = ReadLimits {
        sheets: limits.sheets,
        cells: limits.cells,
        ..ReadLimits::default()
    };
    let p = &mut out.package;
    p.file_bytes = limits.workbook_bytes;
    p.total_bytes = limits.unpacked_bytes;
    p.part_bytes = p.part_bytes.min(limits.unpacked_bytes);
    out
}

/// The bounds for a workbook of `len` bytes that Heseb has changed: the
/// changes may have made it larger than a file that is given.
fn roomy_limits(limits: &Limits, len: usize) -> ReadLimits {
    let mut bounds = read_limits(limits);
    let p = &mut bounds.package;
    p.file_bytes = p.file_bytes.max(len);
    p.part_bytes = p.part_bytes.saturating_mul(2);
    p.total_bytes = p.total_bytes.saturating_mul(2);
    p.parts = p.parts.saturating_mul(2);
    bounds.sheets = usize::MAX;
    bounds.cells = bounds.cells.saturating_mul(2);
    bounds.tables = usize::MAX;
    bounds.names = usize::MAX;
    bounds.strings = usize::MAX;
    bounds
}

/// Changes an existing workbook as the instructions say.
pub fn edit(xlsx: &[u8], json: &str, limits: &Limits) -> Result<Edited, Error> {
    edit_with_data(xlsx, json, None, limits)
}

/// Like [`edit`]; `data` is an object in JSON with more data by name. It is
/// laid over the data of the instructions: where both have a name, this one
/// counts.
pub fn edit_with_data(
    xlsx: &[u8],
    json: &str,
    data: Option<&str>,
    limits: &Limits,
) -> Result<Edited, Error> {
    let mut data = data.map(str::as_bytes);
    let data = data.as_mut().map(|d| d as &mut dyn Read);
    edit_with_data_from(xlsx, json, data, limits)
}

/// Like [`edit_with_data`]; the data is read row by row as it comes in, so
/// that its text is never in memory as a whole.
pub fn edit_with_data_from(
    xlsx: &[u8],
    json: &str,
    data: Option<&mut dyn Read>,
    limits: &Limits,
) -> Result<Edited, Error> {
    let tables = Vec::new();
    edit_with(xlsx, json, Handed { json: data, tables }, limits)
}

/// Like [`edit`], with all the data that is handed over: it is laid over the
/// data of the instructions, where both have a name.
pub fn edit_with(
    xlsx: &[u8],
    json: &str,
    data: Handed<'_>,
    limits: &Limits,
) -> Result<Edited, Error> {
    edit_with_files(xlsx, json, data, &Files::new(), limits)
}

/// Changes the workbook the instructions name themselves, as in
/// `"edit": "report.xlsx"`: it is one of `files`, beside the pictures. A file
/// there has at most [`crate::files::MAX_FILE_BYTES`]; a larger workbook goes
/// to [`edit_with_files`].
pub fn edit_named(
    json: &str,
    data: Handed<'_>,
    files: &Files,
    limits: &Limits,
) -> Result<Edited, Error> {
    change(None, json, data, files, limits)
}

/// The workbook among the files that the instructions name.
fn named_workbook<'f>(name: Option<&str>, files: &'f Files) -> Result<&'f [u8], Error> {
    let known: Vec<&str> = files.names().collect();
    let (path, message) = match name {
        Some(name) => match files.get(name) {
            Some(file) => return Ok(file),
            None => {
                let short: String = name.chars().take(60).collect();
                (
                    "/edit",
                    format!("no file named \"{short}\" was handed over"),
                )
            }
        },
        None => (
            "",
            "the changes do not say which workbook they are for".into(),
        ),
    };
    let hint = name.and_then(|n| suggest(n, &known)).unwrap_or_else(|| {
        if known.is_empty() {
            "hand the workbook over with the files, and name it: \"edit\": \"report.xlsx\"".into()
        } else {
            let some: Vec<&str> = known.iter().take(30).copied().collect();
            let more = if known.len() > some.len() {
                ", …"
            } else {
                ""
            };
            format!("the files handed over are: {}{more}", some.join(", "))
        }
    });
    Err(Error::Invalid(vec![Problem {
        path: path.into(),
        message,
        hint: Some(hint),
    }]))
}

/// Like [`edit_with`]; `files` are the pictures the instructions may name.
/// Heseb opens no files itself. `xlsx` is what is changed, also where the
/// instructions name a workbook with "edit".
pub fn edit_with_files(
    xlsx: &[u8],
    json: &str,
    data: Handed<'_>,
    files: &Files,
    limits: &Limits,
) -> Result<Edited, Error> {
    change(Some(xlsx), json, data, files, limits)
}

fn change(
    xlsx: Option<&[u8]>,
    json: &str,
    data: Handed<'_>,
    files: &Files,
    limits: &Limits,
) -> Result<Edited, Error> {
    let (mut edit, words, named, which) = read_edit(json, data, limits)?;
    let xlsx = match xlsx {
        Some(xlsx) => xlsx,
        None => named_workbook(edit.edit.as_deref(), files)?,
    };
    let pivots = pivots::Asked::of(&mut edit);
    let whole = Edit {
        remove: edit.remove.clone(),
        ..pivots.rest()
    };
    let mut filters = filters::Asked::of(&edit);
    let rest = pivots.rest();
    let last = pivots.is_empty() && filters.is_empty();
    let asked = crate::style::Asked::default();
    let first = run(
        xlsx,
        (edit, words, named),
        files,
        limits,
        &Step::First { last },
        &(
            if which {
                Currency::Asked
            } else {
                Currency::Said
            },
            asked.clone(),
        ),
    )?;
    let Ran {
        mut edited,
        mut tail,
        opened,
        slicers,
        timelines,
        renamed,
        money,
        unclear,
    } = first;
    let sign = money.as_ref().map(|m| m.sign.clone());
    let money = (money.map_or(Currency::Said, Currency::Found), asked);
    filters.opened = opened;
    let mut steps = Vec::new();
    let mut copies = Vec::new();
    if !slicers.is_empty() || !timelines.is_empty() {
        let all = pivots::Asked::copies(&whole, slicers, timelines);
        if !all.is_empty() {
            copies = all.singly();
            steps.push(Step::Pivots(all));
        }
    }
    if !filters.is_empty() {
        steps.push(Step::Filters(filters));
    }
    // Pivot tables and slicers come last, over the finished cells.
    if !pivots.is_empty() {
        steps.push(Step::Pivots(pivots));
    }
    // What the change says of the columns calls them as the file does.
    if !renamed.is_empty() {
        steps.push(Step::Columns(renamed));
    }
    let copied = !copies.is_empty();
    let mut queue: std::collections::VecDeque<(Step, Option<String>)> =
        steps.into_iter().map(|s| (s, None)).collect();
    if copied && let Some(first) = queue.front_mut() {
        first.1 = Some(String::new());
    }
    while let Some((step, copy)) = queue.pop_front() {
        let rest = (rest.clone(), None, StyleSheet::default());
        let then = match (run(&edited.xlsx, rest, files, limits, &step, &money), copy) {
            (Err(Error::Invalid(p)), Some(name)) => {
                if name.is_empty() && copies.len() > 1 {
                    // One of them cannot be made: the others can.
                    for c in std::mem::take(&mut copies).into_iter().rev() {
                        let name = c.named();
                        queue.push_front((Step::Pivots(c), Some(name)));
                    }
                    continue;
                }
                let name = match copies.first() {
                    Some(c) if name.is_empty() => c.named(),
                    _ => name,
                };
                let why = p.first().map_or("", |p| p.message.as_str());
                edited.warnings.push(Problem {
                    path: "/sheets".into(),
                    message: format!(
                        "the slicer or timeline for {name} is not on the copy of its sheet: {why}"
                    ),
                    hint: Some("insert it there in Excel".into()),
                });
                continue;
            }
            (then, _) => then?,
        };
        edited.xlsx = then.edited.xlsx;
        edited.changed += then.edited.changed;
        edited.recalculated += then.edited.recalculated;
        edited.kept = then.edited.kept;
        edited.left_to_excel = then.edited.left_to_excel;
        edited.warnings.extend(then.edited.warnings);
        tail = then.tail;
    }
    if money.1.get() {
        edited.currency = sign;
        edited.warnings.extend(unclear);
    }
    edited.warnings.extend(tail);
    // Several steps may find the same.
    let mut said = HashSet::new();
    let once = |w: &Problem| said.insert((w.path.clone(), w.message.clone()));
    edited.warnings.retain(once);
    let found = ways::judge(&edited.xlsx, limits)?;
    edited.warnings.splice(0..0, found);
    Ok(edited)
}

/// What is done at a time.
enum Step {
    /// Everything but the following, and whether that is all.
    First { last: bool },
    /// Filters with conditions.
    Filters(filters::Asked),
    /// Pivot tables and slicers.
    Pivots(pivots::Asked),
    /// New names for columns of tables.
    Columns(Vec<columns::Renamed>),
}

/// Where the currency of named formats comes from.
enum Currency {
    /// The change says it, or needs none.
    Said,
    /// The workbook is asked.
    Asked,
    /// The workbook was asked.
    Found(currency::Money),
}

/// A changed workbook, and what is to be said last.
struct Ran {
    edited: Edited,
    tail: Vec<Problem>,
    /// The rows that filters hid which are gone.
    opened: Vec<(usize, Range)>,
    /// The slicers and timelines of copied sheets.
    slicers: Vec<(String, crate::model::Slicer)>,
    timelines: Vec<(String, crate::model::Timeline)>,
    /// The columns of tables that get another name.
    renamed: Vec<columns::Renamed>,
    /// The currency read from the workbook.
    money: Option<currency::Money>,
    /// What is to be said if a currency is needed and could not be read.
    unclear: Option<Problem>,
}

fn run(
    xlsx: &[u8],
    (mut edit, words, named): (Edit, Option<Json>, StyleSheet),
    files: &Files,
    limits: &Limits,
    step: &Step,
    (currency, asked): &(Currency, crate::style::Asked),
) -> Result<Ran, Error> {
    let mut fmt = FormatContext::new(
        edit.lang.as_deref(),
        edit.region.as_deref(),
        edit.currency.as_deref(),
    );
    fmt.asked = asked.clone();
    let mut bounds = read_limits(limits);
    if !matches!(step, Step::First { .. }) {
        bounds = roomy_limits(limits, xlsx.len());
    }
    let book = Book::open(xlsx, &bounds).map_err(Error::Input)?;
    let mut w = Work {
        sheets: Vec::new(),
        book,
        limits,
        problems: Vec::new(),
        warnings: Vec::new(),
        wider_rules: HashSet::new(),
        ops: BTreeMap::new(),
        now: None,
        members: HashMap::new(),
        arrays: HashMap::new(),
        wide: Vec::new(),
        work: 0,
        bytes: 0,
        inserted: None,
        before: HashMap::new(),
        said: HashMap::new(),
        fresh: BTreeSet::new(),
        rich: HashMap::new(),
        copied: Vec::new(),
        opened: Vec::new(),
        slicers_again: Vec::new(),
        timelines_again: Vec::new(),
        renamed: Vec::new(),
        renaming: matches!(step, Step::Columns(_)),
        refiltered: (edit.tables.iter())
            .filter(|t| t.1.filter.is_some())
            .map(|t| t.0.trim().to_lowercase())
            .collect(),
        named,
        fmt,
        money: None,
    };
    if let Some(now) = &edit.now {
        match date::parse_iso(now) {
            Some(n) if w.book.date1904 => w.now = Some(n - date::FROM_1904),
            Some(n) => w.now = Some(n),
            None => w.err(
                "/now",
                format!("\"{now}\" is not a moment"),
                Some("write it as \"2026-01-31T14:30:00\"".into()),
            ),
        }
    }

    for si in 0..w.book.sheets.len() {
        if !w.book.sheets[si].cells {
            w.sheets.push(None);
            continue;
        }
        let sheet = w.book.sheet(si).map_err(Error::Input)?;
        if !sheet.ordered {
            return Err(Error::Input(format!(
                "the sheet \"{}\" cannot be changed: its rows or cells are not in rising order, which a workbook file requires",
                w.book.sheets[si].name
            )));
        }
        w.sheets.push(Some(sheet));
    }
    w.index_arrays().map_err(Error::Input)?;

    let mut style_book = styles::StyleBook::new();
    if let Currency::Found(m) = currency {
        m.lay_over(&mut w.fmt);
        w.money = Some(m.clone());
    }
    let made = match step {
        Step::Pivots(asked) => {
            let made = w.pivot_tables(asked, files, &mut style_book);
            let made = made.map_err(Error::Input)?;
            if !w.problems.is_empty() {
                return Err(Error::Invalid(w.problems));
            }
            made
        }
        _ => None,
    };
    let mut filtered = (None, HashSet::new(), HashSet::new());
    if let Step::Filters(asked) = step {
        // Sums of what is seen are compared with the file as it was.
        filtered.0 = w.has_formulas().then(|| w.earlier(&[]));
        let done = w.filter_rows(asked, &edit, &mut style_book);
        (filtered.1, filtered.2) = done.map_err(Error::Input)?;
        if !w.problems.is_empty() {
            return Err(Error::Invalid(w.problems));
        }
    }

    if let Step::Columns(list) = step {
        filtered.0 = w.rename_columns(list).map_err(Error::Input)?;
        if !w.problems.is_empty() {
            return Err(Error::Invalid(w.problems));
        }
    }

    let mut filler = None;
    if let Some(words) = &words {
        match medu_template::Filler::new(words, None, &crate::filling::bounds(limits)) {
            Ok(f) => filler = Some(f),
            Err(e) => w.wrong(e),
        }
    }

    // ----- the sheets themselves -----
    let names = filler.as_mut().filter(|_| edit.fill);
    let shaped = w.shape(&edit.sheets, names).map_err(Error::Input)?;
    if !w.problems.is_empty() {
        return Err(Error::Invalid(w.problems));
    }
    // Sheets that go have no say in the currency.
    let mut unclear = None;
    if matches!(currency, Currency::Asked) {
        match w.find_currency(&mut style_book).map_err(Error::Input)? {
            Ok(m) => {
                m.lay_over(&mut w.fmt);
                w.money = Some(m);
            }
            Err(p) => unclear = Some(p),
        }
    }
    let is_shaped = shaped.is_some();
    let (mut earlier, mut stirred, mut broken) = match shaped {
        Some(s) => {
            w.copied = s.copied;
            (s.earlier, s.stirred, s.broken)
        }
        None => (filtered.0, filtered.1, Vec::new()),
    };

    let cleared = w.unpivot(&edit).map_err(Error::Input)?;
    if !w.problems.is_empty() {
        return Err(Error::Invalid(w.problems));
    }

    // ----- names -----
    let mut in_names = 0usize;
    if let Some(f) = filler.as_mut().filter(|_| edit.fill) {
        let (count, users) = w.fill_names(f, &mut earlier).map_err(Error::Input)?;
        in_names = count;
        stirred.extend(users);
        if !w.problems.is_empty() {
            return Err(Error::Invalid(w.problems));
        }
    }

    // ----- looks -----
    w.dress_links(&mut edit);
    let mut dressed = (w.dress(&edit, &mut style_book, &mut earlier)).map_err(Error::Input)?;
    dressed.sheets.extend(filtered.2);
    stirred.extend(dressed.stirred.iter().copied());
    if !w.problems.is_empty() {
        return Err(Error::Invalid(w.problems));
    }

    // ----- tables that grow -----
    //
    // The tables are made longer first, with their new rows empty. The file
    // is compared with its stored results before that, as it was.
    w.rows_from_data(&mut edit);
    let edit = edit;
    let repeats = match &mut filler {
        Some(f) => w.repeats(&edit.rows, f).map_err(Error::Input)?,
        None => Vec::new(),
    };
    let repeated = w.repeated(&repeats);
    let plan = (w.plan_rows(&edit.rows, &edit.tables, &repeated)).map_err(Error::Input)?;
    let mut growths = w.growths(&edit.tables, &plan);
    growths.extend(repeated);
    let mut lost: Vec<Key> = Vec::new();
    if w.problems.is_empty() {
        let inserts = w.inserts(&growths, &plan).map_err(Error::Input)?;
        if let Some(ins) = inserts.filter(|_| w.problems.is_empty()) {
            if w.has_formulas() {
                let known = earlier.take().unwrap_or_else(|| w.earlier(&[]));
                let known = known.without(|k| ins.gone(k.0, k.1).is_some());
                earlier = Some(known.moved(|k| ins.key(k)));
            }
            stirred.retain(|k| ins.gone(k.0, k.1).is_none());
            stirred = stirred.into_iter().map(|k| ins.key(k)).collect();
            broken.retain(|(k, _)| ins.gone(k.0, k.1).is_none());
            stirred.extend(w.insert(&ins).map_err(Error::Input)?);
            lost = ins.broken.take();
            w.inserted = Some(ins);
            growths = w.growths(&edit.tables, &rows::Rows::default());
            growths.extend(w.repeated(&repeats));
        }
    }
    if w.problems.is_empty() {
        w.room(&growths).map_err(Error::Input)?;
    }
    if w.problems.is_empty() && growths.iter().any(|g| g.by > 0) {
        if let Some(e) = earlier.take() {
            let moves = grow::Moves::new(&growths);
            earlier = Some(e.moved(|k| moves.after(k)));
        } else if w.has_formulas() {
            earlier = Some(w.earlier(&growths));
        }
        // Any content may be a formula.
        let keep = !edit.cells.is_empty()
            || !edit.names.is_empty()
            || edit.tables.values().any(|t| !t.add.is_empty())
            || !edit.rows.is_empty();
        w.grow(&growths, keep).map_err(Error::Input)?;
        w.copy_rows(&growths).map_err(Error::Input)?;
    } else if !w.problems.is_empty() {
        growths.clear();
    }
    let growths = growths;
    let follow = grow::Follow::growing(&w.book, &growths, w.work);

    // ----- names -----
    let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, n) in w.book.names.iter().enumerate() {
        by_name.entry(n.name.to_lowercase()).or_default().push(i);
    }
    for (name, spec) in &edit.names {
        if w.problems.len() >= 100 {
            break;
        }
        let path = format!("/names/{}", esc(name));
        let hits = by_name
            .get(&name.trim().to_lowercase())
            .cloned()
            .unwrap_or_default();
        let pick = hits
            .iter()
            .copied()
            .find(|&i| w.book.names[i].scope.is_none())
            .or_else(|| (hits.len() == 1).then(|| hits[0]));
        let Some(pick) = pick else {
            if hits.is_empty() {
                let all: Vec<&str> = w
                    .book
                    .names
                    .iter()
                    .map(|n| n.name.as_str())
                    .filter(|n| !n.starts_with("_xlnm."))
                    .collect();
                let hint = suggest(name, &all).or_else(|| {
                    (!all.is_empty()).then(|| {
                        format!(
                            "the workbook has the names {}",
                            all.iter().take(30).copied().collect::<Vec<_>>().join(", ")
                        )
                    })
                });
                w.err(&path, format!("the workbook has no name \"{name}\""), hint);
            } else {
                w.err(
                    &path,
                    format!("several sheets have a name \"{name}\" of their own"),
                    Some("set the cell under \"cells\"".into()),
                );
            }
            continue;
        };
        let def = w.book.names[pick].clone();
        let body = def.refers.trim();
        let body = body.strip_prefix('=').unwrap_or(body);
        let refers = parse_stored(body).ok();
        if refers.as_ref().is_some_and(|e| !fixed(e)) {
            w.err(
                &path,
                format!(
                    "the name \"{name}\" means another cell for every cell that uses it: {}",
                    def.refers
                ),
                Some("set the cell under \"cells\"".into()),
            );
            continue;
        }
        match cells_meant(&w.book, &def) {
            Some(_) if spec.only_look() => {}
            Some((si, range)) if range.area() == 1 => {
                if let Some(mut op) = w.spec(spec, &path) {
                    op.props = None;
                    if let Some(ins) = &w.inserted {
                        op = ins.adopt(op, si);
                    }
                    w.set((si, range.r1, range.c1), op);
                }
            }
            Some(_) => w.err(
                &path,
                format!(
                    "the name \"{name}\" stands for several cells: {}",
                    def.refers
                ),
                Some("set them one by one under \"cells\"".into()),
            ),
            None => w.err(
                &path,
                format!(
                    "the name \"{name}\" does not stand for a cell: {}",
                    def.refers
                ),
                None,
            ),
        }
    }

    // ----- cells -----
    for (sheet_name, cells) in &edit.cells {
        let sheet_path = format!("/cells/{}", esc(sheet_name));
        let Some(si) = w.book.sheet_by_name(sheet_name) else {
            let names: Vec<&str> = w.book.sheets.iter().map(|s| s.name.as_str()).collect();
            let hint = suggest(sheet_name, &names)
                .or_else(|| Some(format!("the workbook has the sheets {}", names.join(", "))));
            w.err(
                &sheet_path,
                format!("the workbook has no sheet \"{sheet_name}\""),
                hint,
            );
            continue;
        };
        for (place, spec) in cells {
            if w.problems.len() >= 100 {
                break;
            }
            let path = format!("{sheet_path}/{}", esc(place));
            let Some(range) = Range::parse(place.trim()) else {
                w.err(
                    &path,
                    format!("\"{place}\" is not a cell or a range"),
                    Some("write a cell such as \"B3\" or a range such as \"B3:D9\"".into()),
                );
                continue;
            };
            if range.area() > MAX_RANGE {
                w.err(
                    &path,
                    format!(
                        "\"{place}\" names {} cells; up to {MAX_RANGE} at a time",
                        range.area()
                    ),
                    None,
                );
                continue;
            }
            if spec.only_look() {
                continue;
            }
            let Some(mut op) = w.spec(spec, &path) else {
                continue;
            };
            // The cells have their looks already.
            op.props = None;
            let op = op;
            let before = w.problems.len();
            'cells: for row in range.r1..=range.r2 {
                // Places are those of the file as it was handed in.
                let now = w.inserted.as_ref().map_or(row, |i| i.row(si, row));
                let gone = |i: &insert::Inserts| i.gone(si, row).is_some();
                if w.inserted.as_ref().is_some_and(gone) {
                    let message = format!("row {} is taken out", row + 1);
                    let hint = "places are those of the file as it is; leave these cells out";
                    w.err(&path, message, Some(hint.into()));
                    break 'cells;
                }
                for col in range.c1..=range.c2 {
                    // One mistake says enough about a range.
                    if w.problems.len() > before {
                        break 'cells;
                    }
                    if let Some(g) = growths.iter().find(|g| g.claims(si, now, col)) {
                        let at = CellRef::new(row, col);
                        if g.repeats {
                            w.err(
                                &path,
                                format!("{at} stands in rows that are repeated"),
                                Some(
                                    "write the content into the template, or fill it from the data"
                                        .into(),
                                ),
                            );
                            break 'cells;
                        }
                        let table = w.book.tables[g.table].name.clone();
                        w.err(
                            &path,
                            format!("{at} is taken by the rows added to the table \"{table}\""),
                            Some("give the content of new rows under \"tables\"".into()),
                        );
                        break 'cells;
                    }
                    let mut one = op.clone();
                    if let Body::Formula(e) = &op.body {
                        // A formula is moved along a range as when it is
                        // filled down or across.
                        match shift(e, i64::from(row - range.r1), i64::from(col - range.c1)) {
                            Some(moved) => one.body = Body::Formula(Arc::new(moved)),
                            None => {
                                w.err(
                                    &path,
                                    "moved along the range, the formula would point outside the sheet",
                                    None,
                                );
                                break 'cells;
                            }
                        }
                    }
                    if let Some(ins) = &w.inserted {
                        one = ins.adopt(one, si);
                    }
                    w.set((si, now, col), one);
                }
            }
        }
    }
    let marks = w.marks_asked(&edit);
    w.set_rows(&edit.rows, &plan, &growths);
    let places = match &mut filler {
        Some(f) if edit.fill => w
            .fill_texts(f, &growths, &mut style_book, in_names)
            .map_err(Error::Input)?,
        _ => {
            w.fill_labels(None, &growths).map_err(Error::Input)?;
            0
        }
    };
    w.adopt(&follow, false);
    let mut rows_added = 0usize;
    for g in growths.iter().filter(|g| !g.repeats) {
        let change = &edit.tables[&g.key];
        let rows = &change.add;
        rows_added += rows.len();
        w.fill(g, rows, change.from.as_deref(), false, &mut style_book)
            .map_err(Error::Input)?;
    }
    for g in w.rows_between(&plan) {
        let change = &edit.tables[&g.key];
        w.fill(
            &g,
            &change.add,
            change.from.as_deref(),
            true,
            &mut style_book,
        )
        .map_err(Error::Input)?;
    }
    rows_added += plan.new.iter().map(|n| n.by as usize).sum::<usize>();
    let rows_removed = (plan.gone.values().flatten())
        .map(|g| (g.1 - g.0 + 1) as usize)
        .sum::<usize>();
    w.adopt(&follow, true);
    if let (Some(f), false) = (&mut filler, repeats.is_empty()) {
        rows_added += growths
            .iter()
            .filter(|g| g.repeats)
            .map(|g| g.by as usize)
            .sum::<usize>();
        w.fill_rows(&repeats, &growths, f, &mut style_book)
            .map_err(Error::Input)?;
    }
    if !lost.is_empty() {
        let moves = grow::Moves::new(&growths);
        let tables = edit.tables.values().any(|t| !t.remove.is_empty());
        let path = if tables { "/tables" } else { "/rows" };
        w.tell_lost(path, &lost, &|k| moves.after(k));
    }
    if !cleared.is_empty() {
        let moves = grow::Moves::new(&growths);
        for k in cleared {
            let now = match &w.inserted {
                Some(i) if i.gone(k.0, k.1).is_some() => continue,
                Some(i) => i.key(k),
                None => k,
            };
            let op = SetOp {
                body: Body::Blank,
                date: None,
                path: Arc::from("/remove"),
                look: None,
                props: None,
                from: None,
            };
            w.ops.entry(moves.after(now)).or_insert(op);
        }
    }
    if !broken.is_empty() {
        let moves = grow::Moves::new(&growths);
        let inserted = w.inserted.take();
        w.tell_broken(&broken, &|k| {
            moves.after(inserted.as_ref().map_or(k, |i| i.key(k)))
        });
        w.inserted = inserted;
    }
    if !w.problems.is_empty() {
        return Err(Error::Invalid(w.problems));
    }
    w.tell(&follow);
    if follow.work.get() > MAX_WORK {
        let message = "the formulas in the changes are too many to follow tables that grow";
        return Err(Error::Input(message.into()));
    }
    let joins = !(marks.is_empty() && edit.add.is_empty() && edit.remove.is_empty());
    let joins = joins || !edit.layout.is_empty();
    let alone = matches!(step, Step::First { last: true });
    if alone && w.ops.is_empty() && !w.book.pkg.changed() && !joins {
        w.warn(
            "",
            "the instructions change nothing; the workbook is written as it was",
            None,
        );
    }

    // Cells inside array formulas, and formulas other cells share.
    let mut explicit: BTreeMap<Key, String> = BTreeMap::new();
    {
        // An array formula fills its cells together: the first change that
        // touches each.
        let mut touched: BTreeMap<Key, (Key, Arc<str>)> = BTreeMap::new();
        let mut broken: BTreeMap<(usize, u32), (Key, Arc<str>)> = BTreeMap::new();
        for (key, op) in &w.ops {
            let owner = if w.arrays.contains_key(key) {
                Some(*key)
            } else {
                w.members.get(key).copied()
            };
            if let Some(owner) = owner {
                touched
                    .entry(owner)
                    .or_insert_with(|| (*key, Arc::clone(&op.path)));
                continue;
            }
            let formula = w.sheets[key.0]
                .as_ref()
                .and_then(|s| s.cell(key.1, key.2))
                .and_then(|c| c.formula.as_ref());
            if let Some(FormulaKind::SharedMaster { group, .. }) = formula.map(|f| &f.kind) {
                broken
                    .entry((key.0, *group))
                    .or_insert_with(|| (*key, Arc::clone(&op.path)));
            }
        }
        for (owner, (key, path)) in touched {
            let r = w.arrays[&owner];
            let all = (r.r1..=r.r2)
                .all(|row| (r.c1..=r.c2).all(|col| w.ops.contains_key(&(owner.0, row, col))));
            if !all {
                let place = w.place(key);
                let first = CellRef::new(owner.1, owner.2);
                w.err(
                    &path,
                    format!(
                        "{place} is one of the cells the array formula in {first} fills ({}:{})",
                        r.first(),
                        r.last()
                    ),
                    Some("change all the cells of the array formula together, or none".into()),
                );
            }
        }
        // Cells that used the formula of a changed cell get it written out.
        let printer = Printer {
            dialect: Dialect::File,
            this_table: None,
            prefix: &file_prefix,
        };
        let mut unreadable: BTreeMap<(usize, u32), (Key, Arc<str>)> = BTreeMap::new();
        let mut printed = 0usize;
        let broken_sheets: HashSet<usize> = broken.keys().map(|(s, _)| *s).collect();
        for (si, sheet) in w.sheets.iter().enumerate() {
            let Some(sheet) = sheet else {
                continue;
            };
            if !broken_sheets.contains(&si) {
                continue;
            }
            let masters = shared_formulas(sheet);
            for c in &sheet.cells {
                let Some(FormulaKind::SharedUse { group }) = c.formula.as_ref().map(|f| &f.kind)
                else {
                    continue;
                };
                let (Some((from, expr)), Some(cause)) =
                    (masters.get(group), broken.get(&(si, *group)))
                else {
                    continue;
                };
                if w.ops.contains_key(&(si, c.row, c.col)) {
                    continue;
                }
                let moved = expr.as_ref().and_then(|e| {
                    shift(
                        e,
                        i64::from(c.row) - i64::from(from.row),
                        i64::from(c.col) - i64::from(from.col),
                    )
                });
                match moved {
                    Some(e) => {
                        let text = printer.print(&e);
                        printed += text.len();
                        if printed > MAX_NEW_BYTES {
                            return Err(Error::Input(
                                "the formulas that cells of the workbook share are too long to give each cell its own"
                                    .into(),
                            ));
                        }
                        explicit.insert((si, c.row, c.col), text);
                    }
                    None => {
                        unreadable.insert((si, *group), cause.clone());
                    }
                }
            }
        }
        for (key, path) in unreadable.into_values() {
            let place = w.place(key);
            w.err(
                &path,
                format!("other cells share the formula of {place}, and Heseb cannot read that formula to give each its own"),
                None,
            );
        }
    }
    if !w.problems.is_empty() {
        return Err(Error::Invalid(w.problems));
    }

    // ----- calculation -----
    //
    // First as the file stands, to see which formulas Heseb calculates as
    // the file says. Then with the changes.
    let has_formulas =
        w.has_formulas() || w.ops.values().any(|op| matches!(op.body, Body::Formula(_)));
    let mut writes: Vec<BTreeMap<(u32, u32), Write>> = vec![BTreeMap::new(); w.sheets.len()];
    let mut recalculated = 0usize;
    let mut unchecked = 0usize;
    let mut kept = 0usize;
    let mut left: Vec<Key> = Vec::new();
    let mut results: HashMap<Key, (Option<Value>, bool)> = HashMap::new();
    let calculates = has_formulas && (!w.ops.is_empty() || !stirred.is_empty());
    if !calculates && (is_shaped && has_formulas || !w.wider_rules.is_empty()) {
        // There is nothing to calculate, but rules are looked at there.
        w.load(true, &HashSet::new());
        if !w.problems.is_empty() {
            return Err(Error::Invalid(w.problems));
        }
    }
    // Pivot tables over cells that change are filled anew by Excel.
    let mut stale: Vec<BookPivot> = Vec::new();
    let rows_moved = |w: &Work<'_, '_>, sheet: usize| {
        let on = |i: &insert::Inserts| i.on(sheet);
        w.inserted.as_ref().is_some_and(on)
    };
    let counts_new = |w: &Work<'_, '_>, sheet: usize, r: Range| {
        let here = |k: &Key| k.0 == sheet && r.contains(CellRef::new(k.1, k.2));
        rows_moved(w, sheet) || w.ops.keys().any(here)
    };
    if !calculates && w.book.pkg.changed() | !w.ops.is_empty() {
        stale = w.book.pivots().map_err(Error::Input)?;
        stale.retain(|p| {
            p.source_in(&w.book)
                .is_some_and(|(s, r)| counts_new(&w, s, r))
        });
    }
    let mut loaded: Option<Loaded> = None;
    if calculates {
        let Earlier {
            distrust,
            unsure,
            was,
        } = earlier.unwrap_or_else(|| w.earlier(&[]));
        let unchanged = |key: &Key, new: &Value, stored: &Value| {
            same_value(was.get(key).unwrap_or(stored), new)
        };
        let mut after = w.load(true, &distrust);
        // Excel fills pivot tables anew when it opens the file. Where their
        // source may change, nobody knows what they show then.
        let mut pivots = w.book.pivots().map_err(Error::Input)?;
        pivots.retain(|p| {
            let Some((sheet, r)) = p.source_in(&w.book) else {
                return p.on_opening;
            };
            let changed = counts_new(&w, sheet, r);
            let formulas = w.sheets[sheet].as_ref().is_some_and(|s| {
                s.cells
                    .iter()
                    .any(|c| c.formula.is_some() && r.contains(CellRef::new(c.row, c.col)))
            });
            changed || formulas
        });
        let rooms = made.iter().flat_map(|m| &m.rooms);
        if !pivots.is_empty() || made.is_some() {
            let places: Vec<(u32, Range)> = (pivots.iter().map(|p| (p.sheet as u32, p.place)))
                .chain(rooms.map(|r| (r.0 as u32, r.1)))
                .collect();
            let readers = after.eng.readers_of(&places);
            after.eng.forget(
                &readers,
                "it reads a pivot table that Excel fills anew when it opens the file",
            );
        }
        let after = after;
        if !w.problems.is_empty() {
            return Err(Error::Invalid(w.problems));
        }
        if !after.eng.circles.is_empty() && !w.book.iterates {
            // Only a circle the changes made is a mistake of the changes.
            let on_circle: HashSet<u32> = after
                .eng
                .circles
                .iter()
                .flat_map(|c| c.formulas.iter().copied())
                .collect();
            let mine: Vec<(Key, Arc<str>)> = w
                .ops
                .iter()
                .filter(|(k, op)| {
                    op.from.is_none() && after.at.get(*k).is_some_and(|i| on_circle.contains(i))
                })
                .map(|(k, op)| (*k, Arc::clone(&op.path)))
                .collect();
            for (key, path) in mine {
                let place = w.place(key);
                w.err(
                    &path,
                    format!("the formula in {place} needs its own result, through other cells or outright"),
                    Some("a formula cannot use its own result".into()),
                );
            }
            if !w.problems.is_empty() {
                return Err(Error::Invalid(w.problems));
            }
        }
        // New formulas.
        let mut unsure_size: Vec<(String, String)> = Vec::new();
        for (key, op) in &w.ops {
            if !matches!(op.body, Body::Formula(_)) {
                continue;
            }
            let idx = after.at[key];
            let f = &after.eng.formulas[idx as usize];
            let Body::Formula(expr) = &op.body else {
                continue;
            };
            let result = Work::outcome(&after, *key);
            if let Some(from) = op.from {
                // Nothing shows whether Excel agrees, if nothing did where
                // it was carried on from.
                unchecked +=
                    usize::from(result.is_some() && from.cell.is_none_or(|k| unsure.contains(&k)));
                results.insert(*key, (result, from.array));
                continue;
            }
            let many = after.eng.may_spill(expr, key.0 as u32);
            let array = f.dynamic() || many || after.eng.needs_array(expr, key.0 as u32);
            if many && result.is_none() {
                let path = op.path.to_string();
                let message = format!(
                    "Heseb cannot calculate the formula in {} and cannot tell whether it fills several cells; it is written to fill one",
                    w.place(*key)
                );
                unsure_size.push((path, message));
            }
            let blocked = f.dynamic() && result == Some(Value::Err(ErrKind::Spill));
            results.insert(*key, (result, array));
            if f.spill.is_some() || blocked {
                let path = Arc::clone(&op.path);
                let place = w.place(*key);
                w.problems.push(Problem {
                    path: path.to_string(),
                    message: format!("the formula in {place} fills several cells; in an existing workbook Heseb sets formulas that fill one cell"),
                    hint: Some("take one value out of the result, for example with INDEX".into()),
                });
            }
        }
        if !w.problems.is_empty() {
            return Err(Error::Invalid(w.problems));
        }
        // New formulas that point to cells in which nothing stands.
        let filled_by_pivots: Vec<(usize, Range)> = (pivots.iter().map(|p| (p.sheet, p.place)))
            .chain(made.iter().flat_map(|m| &m.rooms).copied())
            .collect();
        let any = |op: &SetOp| matches!(op.body, Body::Formula(_)) && op.from.is_none();
        let inputs = match w.ops.values().any(any) {
            true => w.inputs(),
            false => Vec::new(),
        };
        let (sheets, book) = (&w.sheets, &mut w.book);
        let mut looks: Vec<Option<Vec<Option<u32>>>> = vec![None; sheets.len()];
        let mut open = |a: AreaRef| {
            let si = a.sheet as usize;
            let here = |p: &(usize, Range)| p.0 == si && p.1.overlaps(&a.range);
            if filled_by_pivots.iter().chain(&inputs).any(here) {
                return (true, (filled_by_pivots.len() + inputs.len()) as u64);
            }
            let cells = looked_at(a);
            let unlocked = sheets
                .get(si)
                .and_then(Option::as_ref)
                .is_some_and(|sheet| {
                    let cols = looks[si].get_or_insert_with(|| column_looks(sheet));
                    cells.iter().any(|at| {
                        let look = match sheet.cell(at.row, at.col) {
                            Some(c) => c.style,
                            None => default_look(sheet, cols, at.row, at.col),
                        };
                        style_book.is_unlocked(book, look)
                    })
                });
            let work = filled_by_pivots.len() + inputs.len() + cells.len();
            (unlocked, work as u64)
        };
        let mut found = Empties::new(&after.eng, &mut open, true);
        if w.ops.values().any(any) {
            for f in &after.eng.formulas {
                found.learn(&f.expr, f.sheet, f.cell);
            }
        }
        for (key, op) in &w.ops {
            if let (Body::Formula(expr), None) = (&op.body, op.from) {
                found.formula(expr, key.0 as u32, CellRef::new(key.1, key.2), &op.path);
            }
        }
        for p in found.warnings() {
            w.warn(&p.path, p.message, p.hint);
        }
        for (path, message) in unsure_size {
            w.warn(
                &path,
                message,
                Some("take one value out of the result, for example with INDEX".into()),
            );
        }
        if after.eng.out_of_budget {
            w.warn(
                "",
                "the workbook is too large to calculate within the bounds; formulas that could not be finished are left to Excel",
                None,
            );
        }
        // The formulas that were there: what each gives now, and what the
        // file has stored for it.
        struct Item {
            key: Key,
            new: Option<Value>,
            stored: Option<Value>,
            /// Whether it is a data table.
            table: bool,
        }
        let mut items: Vec<Item> = Vec::new();
        for (si, sheet) in w.sheets.iter().enumerate() {
            let Some(sheet) = sheet else {
                continue;
            };
            for c in &sheet.cells {
                let key = (si, c.row, c.col);
                if w.ops.contains_key(&key) {
                    continue;
                }
                let Some(f) = &c.formula else {
                    continue;
                };
                let new = Work::outcome(&after, key);
                unchecked += usize::from(new.is_some() && unsure.contains(&key));
                items.push(Item {
                    key,
                    new,
                    stored: c.value.map(|_| w.cached(sheet, c)),
                    table: matches!(f.kind, FormulaKind::DataTable { .. }),
                });
            }
        }
        // A formula Heseb cannot calculate keeps its stored result if
        // nothing it reads has changed.
        let mut reach = Reach {
            eng: &after.eng,
            exprs: &after.exprs,
            at: &after.at,
            hot: vec![BTreeMap::new(); w.sheets.len()],
            marks: HashMap::with_capacity(items.len()),
            clock: w.now.is_some(),
            anew: made.iter().flat_map(|m| m.rooms.clone()).collect(),
            budget: w.limits.cells.saturating_mul(8).max(1_000_000),
        };
        let moves = grow::Moves::new(&growths);
        let stirred: HashSet<Key> = stirred.iter().map(|k| moves.after(*k)).collect();
        for item in &items {
            let mark = match (&item.new, &item.stored) {
                (Some(n), Some(s)) if unchanged(&item.key, n, s) => Mark::Clean,
                (Some(_), _) => Mark::Dirty,
                // A data table tries out other inputs; what it gives can
                // change while everything it names gives the same.
                (None, Some(_))
                    if !item.table && !moves.came(item.key) && !stirred.contains(&item.key) =>
                {
                    Mark::Open
                }
                (None, _) => Mark::Dirty,
            };
            reach.marks.insert(item.key, mark);
            if mark != Mark::Clean {
                reach.hot[item.key.0].insert((item.key.1, item.key.2), Hot::Formula(item.key));
            }
        }
        // The cells that array formulas fill: what each held, and what it
        // holds now if that is known.
        let mut filled: HashMap<Key, Vec<Key>> = HashMap::new();
        for (member, owner) in &w.members {
            if w.ops.contains_key(member) {
                continue;
            }
            let Some(sheet) = w.sheets[member.0].as_ref() else {
                continue;
            };
            let old = sheet
                .cell(member.1, member.2)
                .map_or(Value::Empty, |c| w.cached(sheet, c));
            if Work::outcome(&after, *owner).is_none() {
                if !matches!(old, Value::Empty) {
                    filled.entry(*owner).or_default().push(*member);
                }
                reach.hot[member.0].insert((member.1, member.2), Hot::Formula(*owner));
                continue;
            }
            let new = after
                .eng
                .cell(member.0 as u32, member.1, member.2)
                .map_or(Value::Err(ErrKind::Value), scalar);
            if !unchanged(member, &new, &old) {
                reach.hot[member.0].insert((member.1, member.2), Hot::Changed);
                writes[member.0].insert(
                    (member.1, member.2),
                    Write::Set {
                        content: Content::Value(new),
                        style: None,
                    },
                );
            }
        }
        for key in w.ops.keys() {
            reach.hot[key.0].insert((key.1, key.2), Hot::Changed);
        }
        // Totals stand in another row now.
        for g in &growths {
            for (row, col) in g.totals_now() {
                reach.hot[g.sheet].insert((row, col), Hot::Changed);
            }
        }
        // One pivot table may be the source of another.
        let open = reach.marks.iter().filter(|(_, m)| matches!(m, Mark::Open));
        let open: Vec<Key> = open.map(|(k, _)| *k).collect();
        loop {
            let before = pivots.len();
            pivots.retain(|p| {
                let filled = match p.source_in(&w.book) {
                    Some((sheet, r)) => {
                        rows_moved(&w, sheet)
                            || reach.changes_in(sheet, r)
                            || reach
                                .anew
                                .iter()
                                .any(|(s, a)| *s == sheet && a.overlaps(&r))
                    }
                    None => true,
                };
                if filled {
                    stale.push(p.clone());
                    reach.anew.push((p.sheet, p.place));
                    // What was taken for the same may not be.
                    for k in &open {
                        if matches!(reach.marks.get(k), Some(Mark::Clean)) {
                            reach.marks.insert(*k, Mark::Open);
                        }
                    }
                }
                !filled
            });
            if pivots.len() == before {
                break;
            }
        }
        for item in &items {
            let (si, row, col) = item.key;
            let text = explicit.get(&item.key);
            let keep = item.new.is_none() && item.stored.is_some() && !reach.affected(item.key, 0);
            if keep {
                kept += 1;
                if let Some(t) = text {
                    writes[si].insert((row, col), Write::Own(t.clone()));
                }
                continue;
            }
            match (&item.new, &item.stored) {
                (Some(n), Some(s)) if unchanged(&item.key, n, s) => {
                    if let Some(t) = text {
                        writes[si].insert((row, col), Write::Explicit(t.clone(), Some(s.clone())));
                    }
                }
                (Some(n), _) => {
                    recalculated += 1;
                    writes[si].insert(
                        (row, col),
                        match text {
                            Some(t) => Write::Explicit(t.clone(), Some(n.clone())),
                            None => Write::Cached(Some(n.clone())),
                        },
                    );
                }
                (None, stored) => {
                    left.push(item.key);
                    if let Some(t) = text {
                        writes[si].insert((row, col), Write::Explicit(t.clone(), None));
                    } else if stored.is_some() {
                        writes[si].insert((row, col), Write::Cached(None));
                    }
                }
            }
            // The other cells it fills are as unknown.
            if item.new.is_none() {
                for m in filled.remove(&item.key).unwrap_or_default() {
                    writes[m.0].insert(
                        (m.1, m.2),
                        Write::Set {
                            content: Content::Blank,
                            style: None,
                        },
                    );
                }
            }
        }
        loaded = Some(after);
    }
    // Names may work out the cells of charts.
    if loaded.is_none() && w.book.names.iter().any(|n| n.refers.contains('(')) {
        loaded = Some(w.load(true, &HashSet::new()));
    }

    // ----- the new content itself -----
    let changed = w.ops.len() + places;
    let ops = std::mem::take(&mut w.ops);
    let mut columns: Vec<Option<Vec<Option<u32>>>> = vec![None; w.sheets.len()];
    for (key, op) in ops {
        // A cell that is new takes the look of its row or its column, as
        // it does when somebody types into it.
        let (exists, old_style) = match w.sheets[key.0].as_ref() {
            _ if op.look.is_some() => (true, op.look.flatten()),
            Some(sheet) => match sheet.cell(key.1, key.2) {
                Some(c) => (true, c.style),
                None => {
                    let cols = columns[key.0].get_or_insert_with(|| column_looks(sheet));
                    (false, default_look(sheet, cols, key.1, key.2))
                }
            },
            None => (true, None),
        };
        let style = match op.date {
            Some(kind) => style_book
                .date_style(&mut w.book, old_style, kind)
                .map_err(Error::Input)?,
            None => None,
        };
        let content = match op.body {
            Body::Blank => Content::Blank,
            Body::Value(v) => match w.rich.remove(&key) {
                Some(Rich::Inline(xml)) => Content::Rich(xml),
                Some(Rich::Shared(i)) => Content::Shared(i),
                None => Content::Value(v),
            },
            Body::Formula(e) => {
                let table = w
                    .book
                    .tables
                    .iter()
                    .find(|t| t.sheet == key.0 && t.range.contains(CellRef::new(key.1, key.2)))
                    .map(|t| t.name.clone());
                let printer = Printer {
                    dialect: Dialect::File,
                    this_table: table.as_deref(),
                    prefix: &file_prefix,
                };
                let (result, dynamic) = results.remove(&key).unwrap_or((None, false));
                if result.is_none() {
                    left.push(key);
                }
                Content::Formula {
                    text: printer.print(&e),
                    result,
                    array: dynamic,
                    more: op.from.and_then(|f| f.more),
                }
            }
        };
        let dressed = match &op.props {
            Some(p) => Some(
                (style_book.changed(&mut w.book, style.or(old_style), p)).map_err(Error::Input)?,
            ),
            None => None,
        };
        let style = match (&content, exists) {
            _ if dressed.is_some() => dressed,
            (Content::Blank, false) => None,
            (_, false) => style.or(old_style),
            _ => style.or(op.look.flatten()),
        };
        writes[key.0].insert((key.1, key.2), Write::Set { content, style });
    }

    // ----- writing -----
    let mut written: HashSet<usize> = HashSet::new();
    for (si, sheet_writes) in writes.iter().enumerate() {
        if sheet_writes.is_empty() {
            continue;
        }
        let Some(sheet) = w.sheets[si].as_ref() else {
            continue;
        };
        let name = w.book.sheets[si].name.clone();
        let text = patch::rewrite_sheet(sheet, sheet_writes)
            .map_err(|e| Error::Input(format!("the sheet \"{name}\" cannot be changed: {e}")))?;
        let part = w.book.sheets[si].part.clone();
        w.book.pkg.write(&part, text.into_bytes());
        written.insert(si);
    }
    // In a fixed order, so that the file is always the same.
    for si in &written.union(&dressed.sheets).collect::<BTreeSet<_>>() {
        w.settle_percents(**si, &mut style_book)
            .map_err(Error::Input)?;
    }
    for (si, auto) in &dressed.auto {
        w.fit(*si, auto, &mut style_book).map_err(Error::Input)?;
        written.insert(*si);
    }
    w.fill_anew(&stale).map_err(Error::Input)?;
    if w.book.pkg.changed() {
        let touched = |si: usize, row: u32, col: u32| {
            dressed.sheets.contains(&si) || writes[si].contains_key(&(row, col))
        };
        let names: Vec<String> = w.book.sheets.iter().map(|s| s.name.clone()).collect();
        let worked = |name: &str, sheet: Option<usize>| {
            let a = loaded
                .as_ref()?
                .eng
                .cells_of_name(name, sheet.unwrap_or(0) as u32)?;
            let mut area = Area::cell(0, 0);
            area.kind = AreaKind::Range;
            area.range = a.range;
            area.abs = [true; 4];
            let sheet = quote_sheet(names.get(a.sheet as usize)?);
            Some(format!("{sheet}!{area}"))
        };
        w.draw(&written, &touched, &worked, &mut style_book)
            .map_err(Error::Input)?;
    }
    let rules = if joins {
        let written = written.iter().chain(&dressed.sheets).copied().collect();
        let added = w.add(&edit, &marks, files, &written, &mut style_book);
        let rules = added.map_err(Error::Input)?;
        if w.problems.is_empty() {
            w.lay_out(&edit, &written, files).map_err(Error::Input)?;
        }
        rules
    } else {
        String::new()
    };
    if let Some(made) = &made {
        w.put_pivots(made, &mut style_book).map_err(Error::Input)?;
    }
    if !w.problems.is_empty() {
        return Err(Error::Invalid(w.problems));
    }
    if style_book.plain {
        w.warn(
            "",
            "the workbook has no list of looks to add to: new dates show as plain numbers",
            None,
        );
    }
    style_book.finish(&mut w.book).map_err(Error::Input)?;
    if !rules.is_empty() {
        let Some(part) = w.book.styles_part.clone() else {
            let message = "the workbook has no list of looks that those of rules could join";
            return Err(Error::Input(message.into()));
        };
        let text = w.book.pkg.read_text(&part).map_err(Error::Input)?;
        let text = graft::join_looks(&text, &rules)
            .map_err(|e| Error::Input(format!("the part {part} cannot be read: {e}")))?;
        w.book.pkg.write(&part, text.into_bytes());
    }
    let touched = w.book.pkg.changed();
    if touched {
        finish_workbook(&mut w.book, has_formulas).map_err(Error::Input)?;
    }
    if unchecked > 0 {
        w.warn(
            "",
            format!("{unchecked} formula(s) could not be compared with results of the file, which has none or took them from the clock; they hold what Heseb calculated"),
            None,
        );
    }
    let before = w.warnings.len();
    if kept > 0 {
        w.warn(
            "",
            format!("{kept} formula(s) that Heseb does not calculate keep the results the file had: nothing they read has changed"),
            None,
        );
    }
    left.sort_unstable();
    left.dedup();
    if !left.is_empty() {
        let shown: Vec<String> = left.iter().take(8).map(|k| w.place(*k)).collect();
        let more = if left.len() > shown.len() {
            format!(" and {} more", left.len() - shown.len())
        } else {
            String::new()
        };
        w.warn(
            "",
            format!(
                "{} formula(s) carry no stored result and are calculated by Excel when it opens the file: {}{more}",
                left.len(),
                shown.join(", ")
            ),
            Some("programs that do not calculate show these cells empty".into()),
        );
    }
    let xlsx = w.book.pkg.finish().map_err(Error::Output)?;
    let tail = w.warnings.split_off(before.min(w.warnings.len()));
    let edited = Edited {
        xlsx,
        warnings: w.warnings,
        changed,
        restyled: dressed.cells,
        rows_added,
        rows_removed,
        recalculated,
        unchecked,
        kept,
        left_to_excel: left.len(),
        currency: None,
    };
    Ok(Ran {
        edited,
        tail,
        opened: w.opened,
        slicers: w.slicers_again,
        timelines: w.timelines_again,
        renamed: w.renamed,
        money: w.money,
        unclear,
    })
}

/// The cells a defined name stands for, if it names some and nothing else.
fn cells_meant(book: &Book<'_>, def: &crate::book::BookName) -> Option<(usize, Range)> {
    let body = def.refers.trim();
    let e = parse_stored(body.strip_prefix('=').unwrap_or(body)).ok()?;
    let Expr::Ref(r) = e.unparen() else {
        return None;
    };
    if !fixed(&e) {
        return None;
    }
    let sheet = match &r.sheet {
        Some(SheetRef::One(s)) => book.sheet_by_name(s),
        None => def.scope,
        Some(SheetRef::Span(..)) => None,
    };
    Some((sheet?, r.area.range))
}

/// The looks the columns of a sheet give their cells, by column.
fn column_looks(sheet: &SheetIndex) -> Vec<Option<u32>> {
    let mut out = vec![None; crate::addr::MAX_COLS as usize];
    // Columns are listed once each; a list that says more is not followed
    // to its end.
    let mut room = 4 * out.len();
    let mut r = crate::xml::Reader::new(&sheet.text);
    while let Ok(Some((t, _))) = r.next_token() {
        if let crate::xml::Token::Start { name, attrs, .. } = t {
            match crate::xml::local(name) {
                "sheetData" => break,
                "col" => {
                    let num = |n: &str| {
                        crate::xml::attr(attrs, n).and_then(|v| v.trim().parse::<usize>().ok())
                    };
                    let (Some(min), Some(max), Some(style)) =
                        (num("min"), num("max"), num("style"))
                    else {
                        continue;
                    };
                    let max = max.min(out.len());
                    if min >= 1 && min <= max && max - min < room {
                        room -= max - min + 1;
                        for c in &mut out[min - 1..max] {
                            *c = c.or(u32::try_from(style).ok());
                        }
                    }
                }
                _ => {}
            }
        }
    }
    out
}

/// The look a new cell takes: that of its row, else that of its column.
fn default_look(sheet: &SheetIndex, cols: &[Option<u32>], row: u32, col: u32) -> Option<u32> {
    let index = sheet.rows.binary_search_by_key(&row, |r| r.row).ok();
    let of_row = index.and_then(|i| {
        let attrs = sheet.slice(sheet.rows[i].attrs);
        let custom = crate::xml::attr(attrs, "customFormat")
            .is_some_and(|v| matches!(v.trim(), "1" | "true"));
        if custom {
            crate::xml::attr(attrs, "s").and_then(|v| v.trim().parse::<u32>().ok())
        } else {
            None
        }
    });
    of_row
        .or_else(|| cols.get(col as usize).copied().flatten())
        .filter(|s| *s != 0)
}

/// What the workbook as a whole needs after a change: Excel is told to
/// calculate everything on opening, the list with the order of calculation
/// goes, since it may name cells that hold no formula any more, and a
/// template becomes a workbook.
fn finish_workbook(book: &mut Book<'_>, has_formulas: bool) -> Result<(), String> {
    let part = book.workbook_part.clone();
    let bad = |e: crate::xml::XmlError| format!("the part {part} cannot be read: {e}");
    if has_formulas {
        let text = book.pkg.read_text(&part)?;
        let new = match patch::set_attributes(&text, 1, "calcPr", &[("fullCalcOnLoad", "1")])
            .map_err(bad)?
        {
            Some(t) => Some(t),
            None => {
                // No such element yet: it goes after the names, or after
                // what comes before them.
                let mut r = crate::xml::Reader::new(&text);
                let mut after: Option<usize> = None;
                let mut prefix = String::new();
                while let Some((t, span)) = r.next_token().map_err(bad)? {
                    if let crate::xml::Token::Start { name, empty, .. } = t {
                        let depth = r.depth() - usize::from(!empty);
                        if depth == 0 {
                            prefix = name
                                .rsplit_once(':')
                                .map_or_else(String::new, |(p, _)| format!("{p}:"));
                        }
                        if depth == 1
                            && matches!(
                                crate::xml::local(name),
                                "sheets" | "functionGroups" | "externalReferences" | "definedNames"
                            )
                        {
                            after = Some(if empty {
                                span.end
                            } else {
                                r.skip_element().map_err(bad)?.1
                            });
                        }
                    }
                }
                after.map(|at| {
                    format!(
                        "{}<{prefix}calcPr fullCalcOnLoad=\"1\"/>{}",
                        &text[..at],
                        &text[at..]
                    )
                })
            }
        };
        if let Some(new) = new {
            book.pkg.write(&part, new.into_bytes());
        }
    }
    if let Some(chain) = book.chain_part.take() {
        book.pkg.remove(&chain);
        let rels = crate::package::rels_of(&part);
        if book.pkg.has(&rels) {
            let text = book.pkg.read_text(&rels)?;
            let new = patch::remove_elements(&text, &mut |name, attrs| {
                name == "Relationship"
                    && crate::xml::attr(attrs, "Type").is_some_and(|t| t.ends_with("/calcChain"))
            })
            .map_err(|e| format!("the part {rels} cannot be read: {e}"))?;
            if let Some(new) = new {
                book.pkg.write(&rels, new.into_bytes());
            }
        }
        let types = "[Content_Types].xml";
        let text = book.pkg.read_text(types)?;
        let new = patch::remove_elements(&text, &mut |name, attrs| {
            name == "Override"
                && crate::xml::attr(attrs, "PartName")
                    .is_some_and(|p| p.trim_start_matches('/').eq_ignore_ascii_case(&chain))
        })
        .map_err(|e| format!("the part {types} cannot be read: {e}"))?;
        if let Some(new) = new {
            book.pkg.write(types, new.into_bytes());
        }
    }
    // A filled template is a workbook.
    let becomes = match book.kind {
        BookKind::Template => Some((
            "application/vnd.openxmlformats-officedocument.spreadsheetml.template.main+xml",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml",
        )),
        BookKind::MacroTemplate => Some((
            "application/vnd.ms-excel.template.macroEnabled.main+xml",
            "application/vnd.ms-excel.sheet.macroEnabled.main+xml",
        )),
        _ => None,
    };
    if let Some((from, to)) = becomes {
        let types = "[Content_Types].xml";
        let text = book.pkg.read_text(types)?;
        if let Some(at) = text.find(from) {
            let new = format!("{}{to}{}", &text[..at], &text[at + from.len()..]);
            book.pkg.write(types, new.into_bytes());
        }
    }
    Ok(())
}

/// What an existing workbook holds, as JSON: its sheets, names and tables. A program reads this before it writes instructions.
pub fn inspect(xlsx: &[u8], limits: &Limits) -> Result<Json, Error> {
    let mut book = Book::open(xlsx, &read_limits(limits)).map_err(Error::Input)?;
    let own = book.names_like_functions();
    let mut outside = book.outside().map_err(Error::Input)?;
    let mut sheets = Vec::new();
    for si in 0..book.sheets.len() {
        let entry = book.sheets[si].clone();
        if !entry.cells {
            sheets.push(json!({ "name": entry.name, "kind": "other", "state": entry.state }));
            continue;
        }
        let sheet = book.sheet(si).map_err(Error::Input)?;
        let mut used: Option<Range> = None;
        let mut formulas = 0usize;
        for c in &sheet.cells {
            if let Some(f) = &c.formula {
                crate::book::calls_in_cell(&f.text, &own, &mut outside);
            }
            if c.value.is_none() && c.formula.is_none() && c.inline.is_none() {
                continue;
            }
            let at = Range::cell(CellRef::new(c.row, c.col));
            used = Some(match used {
                Some(u) => Range {
                    r1: u.r1.min(at.r1),
                    c1: u.c1.min(at.c1),
                    r2: u.r2.max(at.r2),
                    c2: u.c2.max(at.c2),
                },
                None => at,
            });
            formulas += usize::from(c.formula.is_some());
        }
        let used = used.map(|u| {
            if u.area() == 1 {
                CellRef::new(u.r1, u.c1).to_string()
            } else {
                format!("{}:{}", CellRef::new(u.r1, u.c1), CellRef::new(u.r2, u.c2))
            }
        });
        let mut one = json!({
            "name": entry.name,
            "kind": "cells",
            "state": entry.state,
            "used": used,
            "cells": sheet.cells.len(),
            "formulas": formulas,
            "merged": sheet.merges.len(),
        });
        let more = graft::listed(&mut book.pkg, &entry.part, &sheet.text).map_err(Error::Input)?;
        if let Some(map) = one.as_object_mut() {
            map.extend(more);
        }
        sheets.push(one);
    }
    // Every part is read once more for this.
    let mut again = Book::open(xlsx, &roomy_limits(limits, xlsx.len())).map_err(Error::Input)?;
    let ways = ways::look(&mut again, false);
    ways.add_to(&mut outside);
    let (outside_at, outside_more) = ways.listed();
    let names: Vec<Json> = book
        .names
        .iter()
        // Those with "_xlchart." are notes of Excel to itself.
        .filter(|n| !n.name.starts_with("_xlnm.") && !n.name.starts_with("_xlchart."))
        .map(|n| {
            json!({
                "name": n.name,
                "refers": n.refers,
                "sheet": n.scope.map(|s| book.sheets[s].name.clone()),
            })
        })
        .collect();
    let tables: Vec<Json> = book
        .tables
        .iter()
        .map(|t| {
            json!({
                "name": t.name,
                "sheet": book.sheets[t.sheet].name,
                "range": format!("{}:{}", CellRef::new(t.range.r1, t.range.c1), CellRef::new(t.range.r2, t.range.c2)),
                "header": t.header,
                "totals": t.totals,
                "columns": t.columns,
            })
        })
        .collect();
    Ok(json!({
        "kind": match book.kind {
            BookKind::Workbook => "workbook",
            BookKind::Template => "template",
            BookKind::Macros => "workbook with macros",
            BookKind::MacroTemplate => "template with macros",
        },
        "dates_from_1904": book.date1904,
        "sheets": sheets,
        "names": names,
        "tables": tables,
        "outside": outside,
        "outside_at": outside_at,
        "outside_not_listed": outside_more,
    }))
}
