//! From the model to a plan: where every cell stands, how it looks and what
//! every formula gives.
//!
//! The plan is what a writer turns into a file. Nothing in it needs to be
//! looked up or worked out again: styles are resolved, references are
//! checked, formulas carry their results.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value as Json;

use crate::addr::{
    CellRef, MAX_COLS, MAX_ROWS, Range, col_name, parse_col, parse_row, quote_sheet,
};
use crate::color::Color;
use crate::date;
use crate::decode::{Cx, MAX_PROBLEMS, Problem, segment as esc, suggest};
use crate::formula::ast::{
    AreaKind, Dialect, ErrKind, Expr, Printer, SheetRef, TableItem, TableRef,
};
use crate::formula::check::{check, outside_warning};
use crate::formula::engine::{DEFAULT_MAX_STEPS, Engine, Outcome, TableInfo};
use crate::formula::functions::file_prefix;
use crate::formula::parse::parse_with;
use crate::formula::{Value, parse};
use crate::model::{
    Axis, AxisSide, Cell, CellSpec, Chart, ChartKind, ColumnSpec, Columns, DataSet, Freeze, Hidden,
    Info, Labels, Legend, LegendPosition, Link, Run, Sheet, SortSpec, Stacking, Table, TableFilter,
    TableRow, TotalFn, Trendline, Width, Workbook,
};
use crate::numfmt;
use crate::style::{FormatContext, Rotation, StyleProps, StyleSheet, UnderlineSpec, is_percent};

mod comments;
mod drawings;
mod empties;
mod extras;
mod filter;
mod headings;
pub(crate) mod newer;
mod pages;
mod percents;
mod pivot;
mod pivot_calc;
mod pivot_fill;
mod pivot_group;
mod pivot_settle;
mod pivot_time;
mod slicers;
pub use comments::{MAX_COMMENTS, MAX_NOTE, PlanComment, Said};
pub use drawings::{DEGREE, Dash, PlanImage, PlanShape, PlanTextBox};
pub use extras::{
    Compare, CondRule, ICON_SETS, PROTECT_WORDS, PlanConditional, PlanPrint, PlanProtect,
    PlanSparkline, PlanValidation, ValidationRule,
};
pub use filter::{FilterOp, FilterRule, FilterValue, PlanFilter};
pub use newer::PlanNewChart;
pub use pivot::{
    Against, PivotLabel, PivotLine, PivotLineKind, PivotShape, PlanPivot, PlanPivotValue, PlanShow,
};
pub use pivot_calc::PlanCalc;
pub use pivot_group::{GroupBy, PlanGroup};
pub use pivot_time::PlanTimed;
pub(crate) use pivot_time::year_start;
pub use slicers::{PlanSlicer, SlicerOf};

/// The bounds a workbook has to stay within.
#[derive(Debug, Clone)]
pub struct Limits {
    /// The largest JSON text, in bytes.
    pub input_bytes: usize,
    /// The largest existing workbook that is read, in bytes.
    pub workbook_bytes: usize,
    /// The most bytes of all parts of an existing workbook, unpacked
    /// together; a single part may not be larger either.
    pub unpacked_bytes: u64,
    /// The largest JSON text with data handed over beside it, in bytes. The
    /// data may hold twice as many values as there may be cells.
    pub data_bytes: u64,
    /// The largest description with placeholders together with its data, in
    /// bytes. They are needed in memory as a whole.
    pub template_bytes: usize,
    /// The most sheets.
    pub sheets: usize,
    /// The most cells with content or a look of their own, in all sheets.
    pub cells: u64,
    /// The most merged ranges in a sheet.
    pub merges: usize,
    /// The most tables in the workbook.
    pub tables: usize,
    /// The most charts in the workbook.
    pub charts: usize,
    /// The most series in a chart.
    pub series: usize,
    /// The most pictures and text boxes in the workbook.
    pub drawings: usize,
    /// The most pivot tables in the workbook.
    pub pivots: usize,
    /// The most bytes of all pictures placed, counted once per place.
    pub picture_bytes: usize,
    /// The most defined names.
    pub names: usize,
    /// The most different looks of cells.
    pub styles: usize,
    /// The most steps the calculation may take.
    pub calc_steps: u64,
    /// The longest the calculation may take. Without it only the steps
    /// count, and the same input always gives the same result.
    pub calc_time: Option<Duration>,
    /// The most bytes of all texts, notes, comments and formulas in the
    /// cells, where each cell of a range counts.
    pub text_bytes: u64,
    /// Whether new formulas may not reach out of the workbook: `WEBSERVICE`,
    /// `IMAGE` and their like, and `HYPERLINK` to anything but pages, mail
    /// and places in the workbook. Without it they are allowed, and a
    /// warning names them. An existing workbook that holds anything
    /// that reaches out or runs something, wherever in the file, is not
    /// changed; without this there is a warning for each.
    pub closed: bool,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            input_bytes: 64 << 20,
            workbook_bytes: 256 << 20,
            unpacked_bytes: 2 << 30,
            data_bytes: 512 << 20,
            template_bytes: 32 << 20,
            sheets: 1000,
            cells: 4_000_000,
            merges: 50_000,
            tables: 1000,
            charts: 500,
            series: 255,
            drawings: 2000,
            pivots: 200,
            picture_bytes: 256 << 20,
            names: 5000,
            styles: 4000,
            calc_steps: DEFAULT_MAX_STEPS,
            calc_time: None,
            text_bytes: 512 << 20,
            closed: false,
        }
    }
}

/// The longest text a cell holds, counted as Excel does.
pub const MAX_CELL_TEXT: usize = 32_767;
/// The most rows or columns before a split of the window.
pub const MAX_SPLIT: u32 = 1000;
/// The longest address of a link.
pub const MAX_LINK: usize = 2079;
/// The widest column fitted to its content, in characters.
pub const MAX_AUTO_WIDTH: f64 = 60.0;

/// What a cell holds.
#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    /// Nothing; the cell only has a look.
    Blank,
    /// A number. Dates and times are numbers with a date format.
    Number(f64),
    /// A text.
    Text(String),
    /// True or false.
    Bool(bool),
    /// An error value.
    Error(ErrKind),
    /// Text in pieces with their own fonts.
    Rich(Vec<Run>),
    /// A formula.
    Formula(Box<PlanFormula>),
    /// A value that the dynamic array formula of another cell put here.
    Spilled(Value),
}

/// A formula with what it gives.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanFormula {
    /// The formula.
    pub expr: Arc<Expr>,
    /// The formula as it is stored in the file, without a leading `=`.
    pub text: String,
    /// What it gives; for a result of several cells, the first. `None` if
    /// Heseb could not calculate it.
    pub result: Option<Value>,
    /// Whether it is stored as a dynamic array formula.
    pub dynamic: bool,
    /// The cells its result fills, its own included.
    pub spill: Option<Range>,
}

/// A cell of the plan.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanCell {
    /// What it holds.
    pub content: Content,
    /// Its look, as an index into [`Plan::styles`].
    pub style: u32,
    /// Its link and its note.
    pub extra: Option<Arc<Extra>>,
}

/// What a cell carries besides its content.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Extra {
    /// A link.
    pub link: Option<PlanLink>,
    /// A note.
    pub note: Option<String>,
    /// A comment.
    pub comment: Option<PlanComment>,
}

/// A checked link.
#[derive(Debug, Clone, PartialEq)]
pub enum PlanLink {
    /// An address on the web or a mail address.
    Url {
        /// The address.
        url: String,
        /// The text shown on hover.
        tip: Option<String>,
    },
    /// A place in the workbook, as `Sheet!A1`.
    Place {
        /// The place.
        to: String,
        /// The text shown on hover.
        tip: Option<String>,
    },
}

/// A column of a sheet.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlanColumn {
    /// The width in characters; `None` leaves Excel's default.
    pub width: Option<f64>,
    /// Whether it is hidden.
    pub hidden: bool,
    /// The outline level.
    pub level: u8,
    /// Whether its group is collapsed.
    pub collapsed: bool,
    /// The look of its empty cells.
    pub style: u32,
}

/// A row of a sheet.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlanRow {
    /// The height in points; `None` leaves it to Excel.
    pub height: Option<f64>,
    /// Whether it is hidden.
    pub hidden: bool,
    /// The outline level.
    pub level: u8,
    /// Whether its group is collapsed.
    pub collapsed: bool,
    /// The look of its empty cells.
    pub style: u32,
}

/// The colours and fonts of the workbook as a whole.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PlanTheme {
    /// The name.
    pub name: Option<String>,
    /// The colours that differ from Excel's, by the name of their element
    /// in the file, such as `dk1` or `accent1`, as red, green and blue.
    pub colors: Vec<(&'static str, [u8; 3])>,
    /// The font of titles.
    pub heading: Option<String>,
    /// The font of everything else.
    pub body: Option<String>,
}

impl PlanTheme {
    /// Whether anything differs from Excel's own.
    pub fn is_set(&self) -> bool {
        self.name.is_some()
            || !self.colors.is_empty()
            || self.heading.is_some()
            || self.body.is_some()
    }
}

/// A column of a table.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanTableColumn {
    /// The header.
    pub name: String,
    /// The formula of every row, as stored in the file.
    pub formula: Option<String>,
    /// The function of the totals row.
    pub total: Option<TotalFn>,
    /// The text of the totals row.
    pub total_label: Option<String>,
    /// The formula of the totals row, as stored in the file.
    pub total_formula: Option<String>,
}

/// A table.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanTable {
    /// The name.
    pub name: String,
    /// All its cells: header, data and totals.
    pub range: Range,
    /// Whether it has a header row.
    pub header: bool,
    /// Whether it has a totals row.
    pub totals: bool,
    /// The columns.
    pub columns: Vec<PlanTableColumn>,
    /// The look as Excel names it, such as `TableStyleMedium2`; `None` for
    /// no look.
    pub style: Option<String>,
    /// Whether rows are striped.
    pub banded_rows: bool,
    /// Whether columns are striped.
    pub banded_columns: bool,
    /// Whether the first column stands out.
    pub first_column: bool,
    /// Whether the last column stands out.
    pub last_column: bool,
    /// Whether the header has filter buttons.
    pub filter: bool,
    /// What the filter lets through, by column of the table, from 0.
    pub rules: Vec<(u32, FilterRule)>,
    /// The columns of the table the rows were sorted by, and whether from
    /// the largest to the smallest.
    pub sort: Vec<(u32, bool)>,
}

/// Cells a chart reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChartRange {
    /// The sheet, as an index.
    pub sheet: usize,
    /// The cells.
    pub range: Range,
}

/// The name of a series.
#[derive(Debug, Clone, PartialEq)]
pub enum SeriesName {
    /// A text.
    Text(String),
    /// A cell that holds it.
    Cell(ChartRange),
}

/// The places the labels of a kind of chart can stand at.
pub(crate) fn label_places(kind: ChartKind, stacked: Stacking) -> &'static [&'static str] {
    match kind {
        ChartKind::Column | ChartKind::Bar => {
            if stacked == Stacking::None {
                &["center", "inside-end", "inside-base", "outside-end"]
            } else {
                &["center", "inside-end", "inside-base"]
            }
        }
        ChartKind::Line | ChartKind::Scatter | ChartKind::Bubble | ChartKind::Stock => {
            &["center", "above", "below", "left", "right"]
        }
        ChartKind::Pie => &["center", "inside-end", "outside-end", "best-fit"],
        ChartKind::Waterfall | ChartKind::Histogram | ChartKind::Pareto => {
            &["center", "inside-end", "inside-base", "outside-end"]
        }
        ChartKind::Funnel => &["center", "inside-end", "inside-base"],
        ChartKind::BoxPlot => &["above", "below", "left", "right"],
        ChartKind::Area
        | ChartKind::Doughnut
        | ChartKind::Radar
        | ChartKind::Treemap
        | ChartKind::Sunburst => &[],
    }
}

/// A series of a chart.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanSeries {
    /// The name in the legend.
    pub name: Option<SeriesName>,
    /// The values.
    pub values: ChartRange,
    /// The categories, or the x values.
    pub categories: Option<ChartRange>,
    /// The sizes of the bubbles. Set in bubble charts, and only there.
    pub sizes: Option<ChartRange>,
    /// The kind, when it differs from the chart's.
    pub kind: Option<ChartKind>,
    /// Whether it belongs to the second axis.
    pub secondary: bool,
    /// The colour.
    pub color: Option<Color>,
    /// The width of the line in points.
    pub line_width: Option<f64>,
    /// Whether the line is smoothed.
    pub smooth: Option<bool>,
    /// Whether points are marked.
    pub markers: Option<bool>,
    /// The labels at its points.
    pub labels: Option<Labels>,
    /// A trend line.
    pub trendline: Option<Trendline>,
}

/// A chart.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanChart {
    /// The kind.
    pub kind: ChartKind,
    /// The cell of its top left corner.
    pub at: CellRef,
    /// The width in pixels.
    pub width: f64,
    /// The height in pixels.
    pub height: f64,
    /// The title.
    pub title: Option<String>,
    /// The series.
    pub series: Vec<PlanSeries>,
    /// How series are stacked.
    pub stacked: Stacking,
    /// The axis of categories.
    pub x_axis: Axis,
    /// The axis of values.
    pub y_axis: Axis,
    /// The second axis of values.
    pub y2_axis: Axis,
    /// Where the legend stands.
    pub legend: LegendPosition,
    /// The labels of all series.
    pub labels: Option<Labels>,
    /// A built-in look.
    pub style: Option<u8>,
    /// The colours of the series in turn.
    pub colors: Vec<Color>,
    /// The size of bubbles in per cent, and whether those with a negative
    /// size are drawn.
    pub bubbles: (u16, bool),
    /// The hole of a doughnut in per cent.
    pub hole: Option<u8>,
    /// The gap between groups in per cent.
    pub gap: Option<u16>,
    /// The overlap within a group in per cent.
    pub overlap: Option<i32>,
    /// Whether lines are smoothed.
    pub smooth: Option<bool>,
    /// Whether points are marked.
    pub markers: Option<bool>,
    /// A description.
    pub alt: Option<String>,
}

/// A sheet of the plan.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlanSheet {
    /// The name.
    pub name: String,
    /// The cells by row and column, from 0.
    pub cells: crate::sorted::Sorted<(u32, u32), PlanCell>,
    /// The columns that differ from the default.
    pub columns: BTreeMap<u32, PlanColumn>,
    /// The rows that differ from the default.
    pub rows: BTreeMap<u32, PlanRow>,
    /// The merged ranges. None overlaps another.
    pub merges: Vec<Range>,
    /// The tables.
    pub tables: Vec<PlanTable>,
    /// The charts.
    pub charts: Vec<PlanChart>,
    /// The charts of the kinds that came in 2016.
    pub new_charts: Vec<PlanNewChart>,
    /// The pictures.
    pub images: Vec<PlanImage>,
    /// The text boxes.
    pub text_boxes: Vec<PlanTextBox>,
    /// The shapes and lines.
    pub shapes: Vec<PlanShape>,
    /// The slicers.
    pub slicers: Vec<PlanSlicer>,
    /// The pivot tables.
    pub pivots: Vec<PlanPivot>,
    /// What stays in place while the rest scrolls.
    pub freeze: Freeze,
    /// Where the window is split.
    pub split: Freeze,
    /// The zoom in per cent.
    pub zoom: Option<u16>,
    /// Whether grid lines show on screen.
    pub gridlines: bool,
    /// Whether zeros show.
    pub show_zeros: bool,
    /// The colour of the tab.
    pub tab_color: Option<Color>,
    /// Whether it is hidden.
    pub hidden: Hidden,
    /// Whether it runs from right to left.
    pub right_to_left: bool,
    /// Rules for what may be typed.
    pub validations: Vec<PlanValidation>,
    /// Looks that depend on values.
    pub conditional: Vec<PlanConditional>,
    /// Small charts in cells.
    pub sparklines: Vec<PlanSparkline>,
    /// A range with filter buttons, and what they let through. The rows
    /// they hide are marked hidden in `rows`.
    pub filter: Option<PlanFilter>,
    /// How the sheet is printed.
    pub print: PlanPrint,
    /// The protection of the sheet.
    pub protect: Option<PlanProtect>,
    /// The number of rows in use.
    pub used_rows: u32,
    /// The number of columns in use.
    pub used_cols: u32,
}

/// A defined name.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanName {
    /// The name.
    pub name: String,
    /// The sheet it belongs to, or the whole workbook.
    pub scope: Option<usize>,
    /// What it stands for, as stored in the file, without a leading `=`.
    pub formula: String,
    /// A comment.
    pub comment: Option<String>,
}

/// A workbook ready to be written.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    /// The information about it.
    pub info: Info,
    /// The moment it was made, as an Excel serial, if given.
    pub created: Option<f64>,
    /// The conventions of its language.
    pub fmt: FormatContext,
    /// The look of cells without one: the style named "default".
    pub base: StyleProps,
    /// The colours and fonts of the workbook as a whole.
    pub theme: PlanTheme,
    /// The sheets.
    pub sheets: Vec<PlanSheet>,
    /// The looks of cells. Number formats are format codes. The first is
    /// the look of a cell nothing was said about.
    pub styles: Vec<StyleProps>,
    /// The defined names.
    pub names: Vec<PlanName>,
    /// The sheet shown first.
    pub active: usize,
    /// Whether every formula was calculated.
    pub calculated: bool,
    /// What the author should know, though the workbook can be written.
    pub warnings: Vec<Problem>,
}

/// The entries of a map.
fn pairs_of(m: &HashMap<u32, u32>) -> Vec<(u32, u32)> {
    m.iter().map(|(k, v)| (*k, *v)).collect()
}

/// The length of a text as Excel counts it.
pub(crate) fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// Whether XML can hold the character.
fn allowed_char(c: char) -> bool {
    !(matches!(c, '\u{0}'..='\u{8}' | '\u{B}' | '\u{C}' | '\u{E}'..='\u{1F}' | '\u{FFFE}' | '\u{FFFF}'))
}

/// A formula that waits for names and tables to be known.
struct Pending {
    sheet: usize,
    cell: CellRef,
    table: Option<u32>,
    path: Arc<str>,
    /// Whether this one is checked; copies of a filled formula are not.
    check: bool,
}

/// What a cell description comes to before it is placed.
struct Draft {
    content: Content,
    /// The format a date or a time gets if none is set.
    default_format: Option<&'static str>,
    /// The look said at the cell itself.
    own: u32,
    extra: Option<Arc<Extra>>,
    colspan: u32,
    rowspan: u32,
    /// A formula not placed yet.
    formula: Option<Expr>,
}

struct TableColumnPlan {
    name: String,
    field: String,
    formula: Option<Expr>,
    style: u32,
    date: bool,
}

struct Builder<'a> {
    wb: &'a Workbook,
    limits: &'a Limits,
    cx: &'a mut Cx,
    warnings: Vec<Problem>,
    warnings_dropped: usize,
    named: StyleSheet,
    fmt: FormatContext,
    styles: Vec<StyleProps>,
    style_ids: HashMap<String, u32>,
    merges: HashMap<(u32, u32), u32>,
    eng: Engine,
    sheets: Vec<PlanSheet>,
    /// The look underneath all cells of each sheet.
    sheet_style: Vec<u32>,
    col_style: Vec<HashMap<u32, u32>>,
    row_style: Vec<HashMap<u32, u32>>,
    /// Columns whose width was set by hand, or that are fitted.
    col_width: Vec<HashMap<u32, Width>>,
    pending: Vec<Pending>,
    cells: u64,
    cells_full: bool,
    /// The bytes of the texts and formulas in all cells.
    text: u64,
    names: Vec<PlanName>,
    taken_names: HashSet<String>,
    /// The names of slicers, in small letters.
    taken_slicers: HashSet<String>,
    /// What slicers remember, by the sheet of their table and what they filter.
    slicer_caches: HashMap<(usize, SlicerOf), String>,
    tables: usize,
    charts: usize,
    drawings: usize,
    picture_bytes: usize,
    row_work: u64,
    /// The bytes of the labels that pivot tables read.
    pivot_text: u64,
    /// The steps taken to add up pivot tables.
    pivot_work: u64,
    /// The checked pivot tables of each sheet, until they are placed.
    planned: Option<Vec<Vec<(usize, PlanPivot)>>>,
    /// Those that were worked out while formulas were calculated, by name.
    pivot_fills: BTreeMap<String, pivot_settle::Filled>,
    /// Those that read another one that is not worked out: where they
    /// start, and what is wrong with them if it never is.
    pivot_waits: Vec<pivot_settle::Waiting>,
    /// The formulas that read a pivot table that is not worked out.
    pivot_readers: HashSet<u32>,
    /// The labels filters of pivot tables ask for in vain.
    pivot_lacks: Vec<pivot::Missing>,
    pivots: usize,
    /// The names of pivot tables an existing workbook has.
    host_pivots: BTreeMap<String, String>,
    /// Whether what is described joins an existing workbook.
    joins: bool,
    /// The slicers that filter pivot tables of an existing workbook.
    ready: HashMap<(usize, usize), (SlicerOf, String)>,
    /// The timelines that do.
    ready_timed: HashMap<(usize, usize), (SlicerOf, String)>,
    /// Cells of an existing workbook whose values nobody knows.
    unknown: HashSet<(usize, u32, u32)>,
    sorting: &'a mut Sorting,
    late: Vec<Late>,
    files: &'a crate::files::Files,
    /// Pictures without what does not belong to their pixels, by name.
    bare: HashMap<String, crate::files::FileBytes>,
    stripped: bool,
    link_style: u32,
    /// Whether the decimals of the format `percent` are settled, and the looks
    /// that have it.
    percents_set: bool,
    percents: HashSet<u32>,
}

/// What rows are sorted by that only the calculation tells. The workbook is
/// built once to learn it, and once more in the right order.
#[derive(Default)]
struct Sorting {
    /// For each table, by its path, the values of each row as it is given.
    learned: BTreeMap<String, Vec<Vec<Value>>>,
    /// The same after the rows were put in order by what was learned.
    found: BTreeMap<String, Vec<Vec<Value>>>,
    /// The steps of calculation all passes took.
    steps: [u64; 2],
    /// When they have to end.
    until: Option<Instant>,
    /// The steps all passes took to add up pivot tables.
    pivot_work: u64,
}

/// A table sorted by columns that are calculated.
struct Late {
    path: String,
    sheet: usize,
    /// The columns of the sheet.
    cols: Vec<u32>,
    /// The first row of its data.
    first: u32,
    /// Which row of the input stands in each place.
    order: Vec<u32>,
}

/// An existing workbook, as what joins it sees it. Its sheets are those of
/// the description, in the same order.
#[derive(Default)]
pub(crate) struct Host {
    pub(crate) tables: Vec<crate::formula::engine::TableInfo>,
    /// Names with the sheet they belong to; one without a formula that can be
    /// read stands for nothing known.
    pub(crate) names: Vec<(String, Option<u32>, Option<Arc<Expr>>)>,
    pub(crate) sheets: Vec<HostSheet>,
    pub(crate) from_1904: bool,
    /// The names of its pivot tables by their small letters, and those of its
    /// slicers in small letters.
    pub(crate) pivots: BTreeMap<String, String>,
    pub(crate) slicers: HashSet<String>,
    /// The names of what its slicers and timelines remember, in small
    /// letters, which no new one may have.
    pub(crate) remembered: HashSet<String>,
    /// What its slicers of tables remember, by the sheet and the column.
    pub(crate) caches: Vec<((usize, SlicerOf), String)>,
    /// The slicers that filter pivot tables it has, by their sheet and place,
    /// with the header of the column.
    pub(crate) ready: HashMap<(usize, usize), (SlicerOf, String)>,
    /// The same for timelines.
    pub(crate) ready_timed: HashMap<(usize, usize), (SlicerOf, String)>,
    /// Its currency, where nobody named one.
    pub(crate) money: Option<crate::edit::currency::Money>,
    /// Marked when a format with a currency is written.
    pub(crate) asked: crate::style::Asked,
}

/// A cell of an existing workbook that is read.
pub(crate) struct HostCell {
    pub(crate) row: u32,
    pub(crate) col: u32,
    /// `None` if nobody knows it.
    pub(crate) value: Option<Value>,
    pub(crate) format: Option<String>,
}

/// A sheet of an existing workbook.
#[derive(Default)]
pub(crate) struct HostSheet {
    /// The number of rows and columns in use.
    pub(crate) used: (u32, u32),
    pub(crate) columns: BTreeMap<u32, PlanColumn>,
    pub(crate) rows: BTreeMap<u32, PlanRow>,
    /// The cells pivot tables sum up.
    pub(crate) cells: Vec<HostCell>,
    /// The tables slicers may filter.
    pub(crate) tables: Vec<PlanTable>,
}

/// Builds the plan of a workbook. Problems go to `cx`; with any problem
/// there is no plan.
pub fn build(
    wb: &Workbook,
    limits: &Limits,
    files: &crate::files::Files,
    cx: &mut Cx,
) -> Option<Plan> {
    build_on(wb, limits, files, cx, None)
}

/// Like [`build`], for what joins an existing workbook.
pub(crate) fn build_on(
    wb: &Workbook,
    limits: &Limits,
    files: &crate::files::Files,
    cx: &mut Cx,
    host: Option<Host>,
) -> Option<Plan> {
    let before = cx.count();
    if wb.heseb != crate::model::FORMAT_VERSION {
        cx.error_at(
            "/heseb",
            format!(
                "this is version {} of the format; this build reads version {}",
                wb.heseb,
                crate::model::FORMAT_VERSION
            ),
            Some("write \"heseb\": 1".into()),
        );
        return None;
    }
    let mut fmt = FormatContext::new(
        wb.lang.as_deref(),
        wb.region.as_deref(),
        wb.currency.as_deref(),
    );
    if let Some(h) = &host {
        fmt.asked = h.asked.clone();
        if let Some(m) = &h.money {
            m.lay_over(&mut fmt);
        }
    }
    let named = cx.key("styles", |cx| StyleSheet::decode(&wb.styles, cx));
    let mut host = host;
    let mut sorting = Sorting::default();
    for pass in 0.. {
        let plan = build_once(
            wb,
            limits,
            files,
            cx,
            host.take(),
            &named,
            fmt.clone(),
            &mut sorting,
        );
        let found = std::mem::take(&mut sorting.found);
        if cx.count() > before {
            return None;
        }
        if found == sorting.learned {
            return plan;
        }
        if pass == 3 {
            // Every order gives another one.
            for path in found.keys() {
                cx.error_at(
                    &format!("{path}/sort"),
                    "the calculated columns the rows are sorted by change with the order of the rows",
                    Some("sort by columns that use only cells of their own row".into()),
                );
            }
            return None;
        }
        sorting.learned = found;
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn build_once(
    wb: &Workbook,
    limits: &Limits,
    files: &crate::files::Files,
    cx: &mut Cx,
    host: Option<Host>,
    named: &StyleSheet,
    fmt: FormatContext,
    sorting: &mut Sorting,
) -> Option<Plan> {
    let before = cx.count();
    let mut b = Builder {
        wb,
        limits,
        cx,
        sorting,
        late: Vec::new(),
        warnings: Vec::new(),
        warnings_dropped: 0,
        named: named.clone(),
        fmt,
        styles: vec![StyleProps::default()],
        style_ids: HashMap::new(),
        merges: HashMap::new(),
        eng: Engine::new(),
        sheets: Vec::new(),
        sheet_style: Vec::new(),
        col_style: Vec::new(),
        row_style: Vec::new(),
        col_width: Vec::new(),
        pending: Vec::new(),
        cells: 0,
        cells_full: false,
        text: 0,
        names: Vec::new(),
        taken_names: HashSet::new(),
        taken_slicers: HashSet::new(),
        slicer_caches: HashMap::new(),
        tables: 0,
        charts: 0,
        drawings: 0,
        picture_bytes: 0,
        row_work: 0,
        pivot_text: 0,
        pivot_work: 0,
        planned: None,
        pivot_fills: BTreeMap::new(),
        pivot_waits: Vec::new(),
        pivot_readers: HashSet::new(),
        pivot_lacks: Vec::new(),
        pivots: 0,
        host_pivots: BTreeMap::new(),
        joins: host.is_some(),
        unknown: HashSet::new(),
        ready: HashMap::new(),
        ready_timed: HashMap::new(),
        files,
        bare: HashMap::new(),
        stripped: false,
        link_style: 0,
        percents_set: false,
        percents: HashSet::new(),
    };
    b.style_ids
        .insert(format!("{:?}", StyleProps::default()), 0);
    b.eng.closed = limits.closed;
    let alone = host.is_none();
    let mut plan = b.run(host);
    if let Some(plan) = plan.as_mut().filter(|_| alone) {
        for p in newer::find_totals(plan) {
            cx.error_at(&p.path, p.message, p.hint);
        }
    }
    if cx.count() > before { None } else { plan }
}

impl Builder<'_> {
    fn err(&mut self, path: &str, message: impl Into<String>, hint: Option<String>) {
        self.cx.error_at(path, message, hint);
    }

    fn warn(&mut self, path: &str, message: impl Into<String>, hint: Option<String>) {
        if self.warnings.len() >= MAX_PROBLEMS {
            self.warnings_dropped += 1;
            return;
        }
        self.warnings.push(Problem {
            path: path.to_owned(),
            message: message.into(),
            hint,
        });
    }

    /// Warns of each word that was given where it changes nothing.
    fn idle(&mut self, path: &str, words: &[(&str, bool)], why: &str, hint: Option<&str>) {
        for (word, _) in words.iter().filter(|w| w.1) {
            self.warn(
                &format!("{path}/{word}"),
                format!("{why}; \"{word}\" changes nothing"),
                hint.map(str::to_owned),
            );
        }
    }

    fn idle_collapsed(&mut self, path: &str, collapsed: bool, level: u8) {
        self.idle(
            path,
            &[("collapsed", collapsed && level == 0)],
            "this belongs to no group",
            Some("a group is made of neighbours that each say \"level\": 1 or more"),
        );
    }

    // ----- styles -----

    /// The theme, checked.
    fn theme(&mut self) -> PlanTheme {
        let t = &self.wb.theme;
        let c = &t.colors;
        let mut out = PlanTheme::default();
        // In the order of the file.
        for (key, element, value) in [
            ("text", "dk1", c.text),
            ("background", "lt1", c.background),
            ("text2", "dk2", c.text2),
            ("background2", "lt2", c.background2),
            ("accent1", "accent1", c.accent1),
            ("accent2", "accent2", c.accent2),
            ("accent3", "accent3", c.accent3),
            ("accent4", "accent4", c.accent4),
            ("accent5", "accent5", c.accent5),
            ("accent6", "accent6", c.accent6),
            ("link", "hlink", c.link),
        ] {
            match value {
                Some(Color::Rgb(r, g, b)) => out.colors.push((element, [r, g, b])),
                Some(Color::Theme(..) | Color::Tint(..)) => self.err(
                    &format!("/theme/colors/{key}"),
                    "a colour of the theme cannot be another colour of the theme",
                    Some("write a colour such as \"#1a2b3c\"".into()),
                ),
                None => {}
            }
        }
        for (path, what, value, max) in [
            ("/theme/name", "the name of a theme", &t.name, 100),
            (
                "/theme/fonts/heading",
                "the name of a font",
                &t.fonts.heading,
                31,
            ),
            ("/theme/fonts/body", "the name of a font", &t.fonts.body, 31),
        ] {
            if let Some(v) = value {
                let n = utf16_len(v);
                if v.trim().is_empty()
                    || n > max
                    || !v.chars().all(|c| allowed_char(c) && !c.is_control())
                    || matches!(v.to_ascii_lowercase().as_str(), "heading" | "body") && max == 31
                {
                    self.err(
                        path,
                        format!("\"{v}\" is not {what}: it has 1 to {max} characters on one line"),
                        None,
                    );
                }
            }
        }
        out.name = t.name.clone();
        out.heading = t.fonts.heading.clone();
        out.body = t.fonts.body.clone();
        out
    }

    /// The index of a look. Names of number formats become format codes.
    fn intern(&mut self, mut props: StyleProps, path: &str) -> u32 {
        if !self.percents_set && props.format.as_deref().is_some_and(is_percent) {
            // Its decimals follow the values, see `settle_percents`.
            props.format = Some("percent".into());
        } else if let Some(f) = &props.format {
            let code = self.fmt.resolve(f);
            if let Err(e) = numfmt::validate(&code) {
                self.err(
                    &format!("{path}/format"),
                    format!("\"{f}\" is not a number format: {e}"),
                    Some(format!(
                        "use a name ({}) or a format code such as \"#,##0.00\" or \"yyyy-mm-dd\"",
                        crate::style::FORMAT_NAMES.join(", ")
                    )),
                );
                props.format = None;
            } else {
                props.format = Some(code);
            }
        }
        if let Some(font) = &props.font {
            if font.is_empty()
                || utf16_len(font) > 31
                || !font.chars().all(|c| allowed_char(c) && c != '\n')
            {
                self.err(
                    &format!("{path}/font"),
                    "a font name has 1 to 31 characters",
                    None,
                );
                props.font = None;
            } else if font.eq_ignore_ascii_case("heading") || font.eq_ignore_ascii_case("body") {
                props.font = Some(font.to_ascii_lowercase());
            }
        }
        let key = format!("{props:?}");
        if let Some(&id) = self.style_ids.get(&key) {
            return id;
        }
        if self.styles.len() >= self.limits.styles {
            self.err(
                path,
                format!(
                    "the workbook has more than {} different looks of cells",
                    self.limits.styles
                ),
                Some(
                    "use fewer different combinations of fonts, colours, borders and formats"
                        .into(),
                ),
            );
            return 0;
        }
        let id = self.styles.len() as u32;
        self.styles.push(props);
        self.style_ids.insert(key, id);
        id
    }

    /// The look `under` with `over` on top, if there is one already.
    fn merged(&self, under: u32, over: u32) -> Option<u32> {
        if over == 0 || under == over {
            Some(under)
        } else if under == 0 {
            Some(over)
        } else {
            self.merges.get(&(under, over)).copied()
        }
    }

    /// The look `under` with `over` on top.
    fn merge(&mut self, under: u32, over: u32) -> u32 {
        if let Some(id) = self.merged(under, over) {
            return id;
        }
        let props = self.styles[under as usize].merged(&self.styles[over as usize]);
        let from = match self.styles[over as usize].format {
            Some(_) => over,
            None => under,
        };
        if self.percents.contains(&from) && self.styles.len() < self.limits.styles {
            // It is settled with the others, so nothing else may share it.
            let id = self.styles.len() as u32;
            self.styles.push(props);
            self.percents.insert(id);
            self.merges.insert((under, over), id);
            return id;
        }
        // Formats are codes already and were checked; the path is not used.
        let id = self.intern(props, "");
        self.merges.insert((under, over), id);
        id
    }

    /// The look of named styles with properties on top.
    fn look(&mut self, names: &[String], props: &StyleProps, path: &str) -> u32 {
        if names.is_empty() && props.is_empty() {
            return 0;
        }
        let mut out = StyleProps::default();
        for (i, name) in names.iter().enumerate() {
            match self.named.get(name) {
                Some(p) => out = out.merged(p),
                None => {
                    let hint = suggest(name, &self.named.names());
                    let at = if names.len() == 1 {
                        format!("{path}/style")
                    } else {
                        format!("{path}/style/{i}")
                    };
                    self.err(&at, format!("there is no style named \"{name}\""), hint);
                }
            }
        }
        out = out.merged(props);
        self.intern(out, path)
    }

    /// The look a cell has before anything is said at the cell itself.
    fn context(&mut self, si: usize, row: u32, col: u32) -> u32 {
        let mut s = self.sheet_style[si];
        if let Some(&c) = self.col_style[si].get(&col) {
            s = self.merge(s, c);
        }
        if let Some(&r) = self.row_style[si].get(&row) {
            s = self.merge(s, r);
        }
        s
    }

    /// Gives the empty cells where a row and a column with a look cross both
    /// looks. Excel shows that of the row alone.
    fn crossings(&mut self) {
        const MOST: usize = 200_000;
        let cross = |s: usize| self.row_style[s].len() * self.col_style[s].len();
        let all: usize = (0..self.sheets.len()).map(cross).sum();
        let mut empty: Vec<(usize, u32, u32)> = Vec::new();
        // The looks this makes.
        let mut new: HashSet<(u32, u32, u32)> = HashSet::new();
        if all <= MOST {
            for si in 0..self.sheets.len() {
                let mut rows: Vec<(u32, u32)> = pairs_of(&self.row_style[si]);
                let mut cols: Vec<(u32, u32)> = pairs_of(&self.col_style[si]);
                // In a fixed order, so that the file is always the same.
                rows.sort_unstable();
                cols.sort_unstable();
                let sheet = self.sheet_style[si];
                for &(r, row) in &rows {
                    for &(c, col) in &cols {
                        if self.sheets[si].cells.get(&(r, c)).is_some() {
                            continue;
                        }
                        empty.push((si, r, c));
                        let under = self.merged(sheet, col);
                        if under.is_none() {
                            new.insert((sheet, col, 0));
                        }
                        if under.and_then(|u| self.merged(u, row)).is_none() {
                            new.insert((sheet, col, row));
                        }
                    }
                }
            }
        }
        if all > MOST || self.styles.len() + new.len() > self.limits.styles {
            self.warn(
                "",
                format!("rows and columns with a look cross in more than {MOST} cells, or have too many looks; where these are empty they show the look of the row alone"),
                Some("give the look to the cells, such as \"A1:D20\" under \"cells\"".into()),
            );
            return;
        }
        for (si, r, c) in empty {
            let style = self.context(si, r, c);
            let of_row = self.sheets[si].rows.get(&r).map_or(0, |r| r.style);
            if style != of_row {
                self.sheets[si].cells.insert(
                    (r, c),
                    PlanCell {
                        content: Content::Blank,
                        style,
                        extra: None,
                    },
                );
            }
        }
    }

    fn with_format(&mut self, style: u32, name: &'static str) -> u32 {
        if self.styles[style as usize].format.is_some() {
            return style;
        }
        let f = self.intern(
            StyleProps {
                format: Some(name.into()),
                ..StyleProps::default()
            },
            "",
        );
        self.merge(style, f)
    }

    // ----- text -----

    /// A text a cell can hold: without characters a file cannot store.
    fn clean(&mut self, s: &str, path: &str) -> Option<String> {
        let mut out = if s.contains('\r') {
            s.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            s.to_owned()
        };
        if !out.chars().all(allowed_char) {
            out.retain(allowed_char);
            if !self.stripped {
                self.stripped = true;
                self.warn(
                    path,
                    "control characters that a workbook cannot hold were left out of the text",
                    None,
                );
            }
        }
        if utf16_len(&out) > MAX_CELL_TEXT {
            self.err(
                path,
                format!(
                    "the text has {} characters; a cell holds {MAX_CELL_TEXT}",
                    utf16_len(&out)
                ),
                None,
            );
            return None;
        }
        Some(out)
    }

    // ----- cells -----

    fn parse_formula(&mut self, src: &str, path: &str) -> Option<Expr> {
        let body = src.trim_start();
        let body = body.strip_prefix('=').unwrap_or(body);
        if body.trim().is_empty() {
            self.err(path, "the formula is empty", None);
            return None;
        }
        // `N` alone is the function only where no name is called so.
        let is_name = |n: &str| {
            self.wb
                .names
                .keys()
                .any(|k| crate::formula::value::same_name(k, n))
        };
        match parse_with(body, &is_name) {
            Ok(e) => Some(e),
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
                None
            }
        }
    }

    fn scalar(&mut self, v: &Json, path: &str) -> Content {
        match v {
            Json::Null => Content::Blank,
            Json::Bool(b) => Content::Bool(*b),
            Json::Number(n) => match n.as_f64() {
                Some(f) if f.is_finite() => Content::Number(f),
                _ => {
                    self.err(path, "the number is too large for a cell", None);
                    Content::Blank
                }
            },
            Json::String(s) => {
                let Some(text) = self.clean(s, path) else {
                    return Content::Blank;
                };
                if text.starts_with('=')
                    && text.len() > 1
                    && text.len() <= 8192
                    && parse(&text[1..]).is_ok()
                {
                    self.warn(
                        path,
                        format!(
                            "the text \"{}\" looks like a formula and stays text",
                            ellipsis(&text, 40)
                        ),
                        Some("to calculate it, write { \"formula\": \"=…\" }".into()),
                    );
                }
                Content::Text(text)
            }
            _ => {
                self.err(path, "a value is a text, a number, true or false", None);
                Content::Blank
            }
        }
    }

    fn link(&mut self, link: &Link, si: usize, path: &str) -> Option<PlanLink> {
        let tip = match &link.tip {
            Some(t) if utf16_len(t) > 255 => {
                self.err(
                    &format!("{path}/tip"),
                    "the tip of a link has up to 255 characters",
                    None,
                );
                None
            }
            Some(t) => self.clean(t, path),
            None => None,
        };
        let to = link.to.trim();
        if let Some(place) = to.strip_prefix('#') {
            let target = match parse(place).ok().as_ref().map(Expr::unparen) {
                Some(Expr::Ref(r)) => {
                    let sheet = match &r.sheet {
                        None => Some(self.sheets[si].name.clone()),
                        Some(SheetRef::One(name)) => {
                            match self.eng.sheet_by_name(name) {
                                Some(i) => Some(self.sheets[i as usize].name.clone()),
                                None => {
                                    let names: Vec<&str> =
                                        self.sheets.iter().map(|s| s.name.as_str()).collect();
                                    let hint = suggest(name, &names);
                                    self.err(path, format!("the link leads to a sheet \"{name}\" that does not exist"), hint);
                                    return None;
                                }
                            }
                        }
                        Some(SheetRef::Span(..)) => None,
                    };
                    sheet
                        .filter(|_| matches!(r.area.kind, AreaKind::Cell | AreaKind::Range))
                        .map(|s| {
                            let first = r.area.range.first();
                            let last = r.area.range.last();
                            let cells = if first == last {
                                format!("{}{}", col_name(first.col), first.row + 1)
                            } else {
                                format!(
                                    "{}{}:{}{}",
                                    col_name(first.col),
                                    first.row + 1,
                                    col_name(last.col),
                                    last.row + 1
                                )
                            };
                            format!("{}!{cells}", quote_sheet(&s))
                        })
                }
                Some(Expr::Name(n))
                    if self
                        .wb
                        .names
                        .keys()
                        .any(|k| crate::formula::value::same_name(k, n))
                        || self.eng.name(n, si as u32).is_some() =>
                {
                    Some(n.clone())
                }
                _ => None,
            };
            return match target {
                Some(to) => Some(PlanLink::Place { to, tip }),
                None => {
                    self.err(
                        path,
                        format!("\"{to}\" is not a place in the workbook"),
                        Some("write a cell with its sheet, such as \"#Budget!A1\"".into()),
                    );
                    None
                }
            };
        }
        let lower = to.to_ascii_lowercase();
        let ok_scheme = ["https://", "http://", "mailto:"]
            .iter()
            .any(|s| lower.starts_with(s) && lower.len() > s.len());
        if !ok_scheme {
            self.err(
                path,
                format!("a link starts with https://, http:// or mailto:, or with # for a place in the workbook; found \"{}\"", ellipsis(to, 40)),
                None,
            );
            return None;
        }
        if utf16_len(to) > MAX_LINK || to.chars().any(|c| c.is_control() || c.is_whitespace()) {
            self.err(
                path,
                format!("the address of a link has up to {MAX_LINK} characters and no spaces"),
                Some("write a space in an address as %20".into()),
            );
            return None;
        }
        Some(PlanLink::Url {
            url: to.to_owned(),
            tip,
        })
    }

    /// Reads a cell description.
    fn draft(&mut self, spec: &CellSpec, si: usize, path: &str) -> Draft {
        let mut d = Draft {
            content: Content::Blank,
            default_format: None,
            own: 0,
            extra: None,
            colspan: 1,
            rowspan: 1,
            formula: None,
        };
        let cell: &Cell = match spec {
            CellSpec::Empty => return d,
            CellSpec::Value(v) => {
                d.content = self.scalar(v, path);
                return d;
            }
            CellSpec::Full(c) => c,
        };
        let given: Vec<&str> = [
            ("value", cell.value.as_ref().is_some_and(|v| !v.is_null())),
            ("formula", cell.formula.is_some()),
            ("date", cell.date.is_some()),
            ("time", cell.time.is_some()),
            ("datetime", cell.datetime.is_some()),
            ("duration", cell.duration.is_some()),
            ("error", cell.error.is_some()),
            ("rich", cell.rich.is_some()),
        ]
        .iter()
        .filter(|(_, on)| *on)
        .map(|(n, _)| *n)
        .collect();
        if given.len() > 1 {
            self.err(
                path,
                format!(
                    "a cell has one content, but this one has {}",
                    given.join(" and ")
                ),
                Some("keep one of them".into()),
            );
        }
        if let Some(v) = &cell.value {
            d.content = self.scalar(v, &format!("{path}/value"));
        } else if let Some(f) = &cell.formula {
            let p = format!("{path}/formula");
            if utf16_len(f) > crate::formula::parse::MAX_FORMULA_LEN {
                self.err(
                    &p,
                    format!(
                        "a formula has up to {} characters",
                        crate::formula::parse::MAX_FORMULA_LEN
                    ),
                    None,
                );
            } else {
                d.formula = self.parse_formula(f, &p);
            }
        } else if let Some(s) = &cell.date {
            match date::parse_iso(s).filter(|n| n.fract() == 0.0) {
                Some(n) => {
                    d.content = Content::Number(n);
                    d.default_format = Some("date");
                }
                None => self.err(
                    &format!("{path}/date"),
                    format!("\"{s}\" is not a date Excel can hold"),
                    Some("write a date as \"2026-01-31\"; Excel knows dates from 1900-01-01 to 9999-12-31".into()),
                ),
            }
        } else if let Some(s) = &cell.time {
            match date::parse_time(s) {
                Some(n) => {
                    d.content = Content::Number(n);
                    d.default_format = Some(if s.matches(':').count() >= 2 {
                        "time-seconds"
                    } else {
                        "time"
                    });
                }
                None => self.err(
                    &format!("{path}/time"),
                    format!("\"{s}\" is not a time of day"),
                    Some("write a time as \"14:30\" or \"14:30:15\"".into()),
                ),
            }
        } else if let Some(s) = &cell.datetime {
            match date::parse_iso(s) {
                Some(n) => {
                    d.content = Content::Number(n);
                    d.default_format = Some("datetime");
                }
                None => self.err(
                    &format!("{path}/datetime"),
                    format!("\"{s}\" is not a date with a time"),
                    Some("write it as \"2026-01-31T14:30\"".into()),
                ),
            }
        } else if let Some(s) = &cell.duration {
            match date::parse_duration(s) {
                Some(n) => {
                    d.content = Content::Number(n);
                    d.default_format = Some("duration");
                }
                None => self.err(
                    &format!("{path}/duration"),
                    format!("\"{s}\" is not a length of time"),
                    Some(
                        "write it as \"1:30\", \"36:00:00\", \"90m\", \"1.5h\" or \"PT1H30M\""
                            .into(),
                    ),
                ),
            }
        } else if let Some(s) = &cell.error {
            match ErrKind::parse(s).filter(|k| ErrKind::GIVEN.contains(k)) {
                Some(k) => d.content = Content::Error(k),
                None => {
                    let all: Vec<&str> = ErrKind::GIVEN.iter().map(|k| k.as_str()).collect();
                    self.err(
                        &format!("{path}/error"),
                        format!("\"{s}\" is not an error value"),
                        Some(format!("the error values are {}", all.join(", "))),
                    );
                }
            }
        } else if let Some(runs) = &cell.rich {
            let mut out = Vec::new();
            let mut total = 0;
            for (i, r) in runs.iter().enumerate() {
                let mut run = r.0.clone();
                let Some(text) = self.clean(&run.text, &format!("{path}/rich/{i}")) else {
                    continue;
                };
                if text.is_empty() {
                    continue;
                }
                total += utf16_len(&text);
                run.text = text;
                out.push(run);
            }
            if total > MAX_CELL_TEXT {
                self.err(
                    &format!("{path}/rich"),
                    format!("the text has {total} characters; a cell holds {MAX_CELL_TEXT}"),
                    None,
                );
            } else if !out.is_empty() {
                d.content = Content::Rich(out);
            }
        }
        d.own = self.look(&cell.style.0, &cell.props, path);
        let mut extra = Extra::default();
        if let Some(l) = &cell.link {
            extra.link = self.link(l, si, &format!("{path}/link"));
            if extra.link.is_some() {
                if matches!(d.content, Content::Blank) && d.formula.is_none() {
                    d.content = Content::Text(l.to.trim().trim_start_matches('#').to_owned());
                }
                d.own = self.merge(self.link_style, d.own);
            }
        }
        if let Some(n) = &cell.note {
            extra.note = self
                .clean(n, &format!("{path}/note"))
                .filter(|n| !n.is_empty());
            let length = extra.note.as_deref().map_or(0, utf16_len);
            if length > MAX_NOTE {
                self.err(
                    &format!("{path}/note"),
                    format!("the note has {length} characters; it can have {MAX_NOTE}"),
                    None,
                );
            }
        }
        if let Some(c) = &cell.comment {
            extra.comment = self.comment(c, &format!("{path}/comment"));
        }
        if extra != Extra::default() {
            d.extra = Some(Arc::new(extra));
        }
        for (key, v) in [("colspan", cell.colspan), ("rowspan", cell.rowspan)] {
            if v == 0 {
                self.err(
                    &format!("{path}/{key}"),
                    format!("{key} is at least 1"),
                    None,
                );
            }
        }
        d.colspan = cell.colspan.max(1);
        d.rowspan = cell.rowspan.max(1);
        d
    }

    /// Counts a new cell against the limit.
    fn count_cell(&mut self, path: &str) -> bool {
        if self.cells >= self.limits.cells {
            if !self.cells_full {
                self.cells_full = true;
                self.err(
                    path,
                    format!("the workbook has more than {} cells", self.limits.cells),
                    None,
                );
            }
            return false;
        }
        self.cells += 1;
        true
    }

    /// Counts the text of a new cell against the limit. A range may repeat
    /// one text as often as a sheet has cells.
    fn count_text(&mut self, d: &Draft, path: &str) -> bool {
        let mut bytes = match &d.content {
            Content::Text(t) => t.len(),
            Content::Rich(runs) => runs.iter().map(|r| r.text.len() + 64).sum(),
            _ => 0,
        };
        if let Some(f) = &d.formula {
            f.walk(|e| {
                bytes += match e {
                    Expr::Str(s) => 16 + s.len(),
                    _ => 16,
                };
            });
        }
        if let Some(e) = &d.extra {
            bytes += e.note.as_ref().map_or(0, String::len);
            bytes += match &e.link {
                Some(PlanLink::Url { url, .. }) => url.len(),
                _ => 0,
            };
            if let Some(c) = &e.comment {
                let said = std::iter::once(&c.said).chain(&c.replies);
                bytes += said
                    .map(|s| s.text.len() + s.author.len() + s.mentions.len() * 200)
                    .sum::<usize>();
            }
        }
        self.text = self.text.saturating_add(bytes as u64);
        if self.text <= self.limits.text_bytes {
            return true;
        }
        if !self.cells_full {
            self.cells_full = true;
            self.err(
                path,
                format!(
                    "the cells hold more than {} MB of texts, comments and formulas",
                    self.limits.text_bytes >> 20
                ),
                Some("in a range, every cell gets the whole text".into()),
            );
        }
        false
    }

    /// Counts a result against the same limit: one long text may be the
    /// result of every formula.
    fn fits(&mut self, v: &Value, left_out: &mut u64) -> bool {
        let Value::Text(t) = v else {
            return true;
        };
        let after = self.text.saturating_add(t.len() as u64);
        if after > self.limits.text_bytes {
            *left_out += 1;
            return false;
        }
        self.text = after;
        true
    }

    /// Puts a draft into a cell. `under` is a look between the sheet's and
    /// the cell's own, such as that of a table column.
    fn place(
        &mut self,
        si: usize,
        at: CellRef,
        d: Draft,
        under: u32,
        table: Option<u32>,
        path: &Arc<str>,
        check: bool,
    ) {
        if at.row >= MAX_ROWS || at.col >= MAX_COLS {
            self.err(
                path,
                format!(
                    "the cell would stand in row {} and column {}, outside the sheet",
                    u64::from(at.row) + 1,
                    u64::from(at.col) + 1
                ),
                Some(format!(
                    "a sheet has {MAX_ROWS} rows and {MAX_COLS} columns"
                )),
            );
            return;
        }
        if !self.count_text(&d, path) {
            return;
        }
        let has_content = !matches!(d.content, Content::Blank) || d.formula.is_some();
        if !has_content
            && d.own == 0
            && under == 0
            && d.extra.is_none()
            && d.colspan == 1
            && d.rowspan == 1
        {
            return;
        }
        let key = (at.row, at.col);
        let mut top = self.merge(under, d.own);
        if let Some(f) = d.default_format {
            // The format of a date goes under what was said: a format at
            // the cell, the row or the column wins.
            let ctx = self.context(si, at.row, at.col);
            let all = self.merge(ctx, top);
            if self.styles[all as usize].format.is_none() {
                top = self.with_format(top, f);
            }
        }
        let exists = self.sheets[si].cells.contains_key(&key);
        if exists {
            let old_has = !matches!(self.sheets[si].cells[&key].content, Content::Blank);
            if old_has && has_content {
                self.err(
                    path,
                    format!(
                        "the cell {}{} of \"{}\" already has content",
                        col_name(at.col),
                        at.row + 1,
                        self.sheets[si].name
                    ),
                    Some("two things were put into the same cell; move one of them".into()),
                );
                return;
            }
            let old_style = self.sheets[si].cells[&key].style;
            let style = self.merge(old_style, top);
            let cell = self.sheets[si].cells.get_mut(&key).expect("checked above");
            cell.style = style;
            if let Some(e) = d.extra {
                match &mut cell.extra {
                    None => cell.extra = Some(e),
                    Some(slot) => {
                        let slot = Arc::make_mut(slot);
                        let e = Arc::unwrap_or_clone(e);
                        slot.link = e.link.or(slot.link.take());
                        slot.note = e.note.or(slot.note.take());
                        slot.comment = e.comment.or(slot.comment.take());
                    }
                }
            }
            if has_content {
                self.set_content(si, at, d.content, d.formula, table, path, check);
            }
        } else {
            if !self.count_cell(path) {
                return;
            }
            let ctx = self.context(si, at.row, at.col);
            let style = self.merge(ctx, top);
            self.sheets[si].cells.insert(
                key,
                PlanCell {
                    content: Content::Blank,
                    style,
                    extra: d.extra,
                },
            );
            if has_content {
                self.set_content(si, at, d.content, d.formula, table, path, check);
            }
        }
        let s = &mut self.sheets[si];
        s.used_rows = s.used_rows.max(at.row + d.rowspan);
        s.used_cols = s.used_cols.max(at.col + d.colspan);
        if d.colspan > 1 || d.rowspan > 1 {
            let last = CellRef::new(
                at.row.saturating_add(d.rowspan - 1),
                at.col.saturating_add(d.colspan - 1),
            );
            if last.row >= MAX_ROWS || last.col >= MAX_COLS {
                self.err(path, "the merged cells would reach outside the sheet", None);
            } else {
                self.add_merge(si, Range::new(at, last), path);
            }
        }
    }

    fn set_content(
        &mut self,
        si: usize,
        at: CellRef,
        content: Content,
        formula: Option<Expr>,
        table: Option<u32>,
        path: &Arc<str>,
        check: bool,
    ) {
        // A file has no cell with an empty text: such a cell is empty.
        let content = match content {
            Content::Text(s) if s.is_empty() => Content::Blank,
            Content::Rich(runs) if runs.iter().all(|r| r.text.is_empty()) => Content::Blank,
            other => other,
        };
        let content = match formula {
            Some(expr) => {
                self.pending.push(Pending {
                    sheet: si,
                    cell: at,
                    table,
                    path: Arc::clone(path),
                    check,
                });
                Content::Formula(Box::new(PlanFormula {
                    expr: Arc::new(expr),
                    text: String::new(),
                    result: None,
                    dynamic: false,
                    spill: None,
                }))
            }
            None => {
                let v = match &content {
                    Content::Number(n) => Value::Num(*n),
                    Content::Text(s) => Value::text(s),
                    Content::Bool(b) => Value::Bool(*b),
                    Content::Error(k) => Value::Err(*k),
                    Content::Rich(runs) => {
                        Value::text(runs.iter().map(|r| r.text.as_str()).collect::<String>())
                    }
                    _ => Value::Empty,
                };
                self.eng.set_value(si as u32, at, v);
                content
            }
        };
        if let Some(c) = self.sheets[si].cells.get_mut(&(at.row, at.col)) {
            c.content = content;
        }
    }

    fn add_merge(&mut self, si: usize, r: Range, path: &str) {
        if r.area() < 2 {
            return;
        }
        if self.sheets[si].merges.len() >= self.limits.merges {
            self.err(
                path,
                format!("a sheet has up to {} merged ranges", self.limits.merges),
                None,
            );
            return;
        }
        self.sheets[si].merges.push(r);
    }

    // ----- sheets -----

    fn run(mut self, host: Option<Host>) -> Option<Plan> {
        let wb = self.wb;
        if wb.sheets.is_empty() {
            self.err("/sheets", "a workbook needs at least one sheet", None);
            return None;
        }
        if wb.sheets.len() > self.limits.sheets {
            self.err(
                "/sheets",
                format!("a workbook has up to {} sheets", self.limits.sheets),
                None,
            );
            return None;
        }
        let theme = self.theme();
        let mut seen: HashSet<String> = HashSet::new();
        for (i, s) in wb.sheets.iter().enumerate() {
            let path = format!("/sheets/{i}/name");
            if let Err((msg, hint)) = check_sheet_name(&s.name) {
                self.err(&path, msg, hint);
            } else if !seen.insert(s.name.to_lowercase()) {
                self.err(
                    &path,
                    format!("two sheets are named \"{}\"", s.name),
                    Some("give every sheet its own name; capitals make no difference".into()),
                );
            }
            self.eng.add_sheet(&s.name);
            self.sheets.push(PlanSheet {
                name: s.name.clone(),
                gridlines: s.gridlines.unwrap_or(true),
                show_zeros: s.show_zeros.unwrap_or(true),
                tab_color: s.tab_color,
                hidden: s.hidden,
                right_to_left: s.right_to_left,
                freeze: s.freeze.unwrap_or_default(),
                split: s.split.unwrap_or_default(),
                zoom: s.zoom,
                ..PlanSheet::default()
            });
            if let Some(z) = s.zoom {
                if !(10..=400).contains(&z) {
                    self.err(
                        &format!("/sheets/{i}/zoom"),
                        "the zoom is from 10 to 400 per cent",
                        None,
                    );
                }
            }
            if let Some(f) = s.split {
                let p = format!("/sheets/{i}/split");
                if f.rows == 0 && f.columns == 0 {
                    self.err(
                        &p,
                        "the split is at the top left corner, where there is nothing to split",
                        Some("name the first cell after the split, such as \"A20\"".into()),
                    );
                } else if f.rows > MAX_SPLIT || f.columns > MAX_SPLIT {
                    self.err(
                        &p,
                        format!("a window is split after up to {MAX_SPLIT} rows or columns"),
                        None,
                    );
                }
                if s.freeze.is_some() {
                    self.err(
                        &p,
                        "a sheet has either \"freeze\" or \"split\"",
                        Some("\"freeze\" keeps rows and columns in place, \"split\" lets both parts scroll".into()),
                    );
                }
            }
            if let Some(f) = s.freeze {
                if f.rows >= MAX_ROWS || f.columns >= MAX_COLS {
                    self.err(
                        &format!("/sheets/{i}/freeze"),
                        "the frozen part is larger than the sheet",
                        None,
                    );
                }
            }
        }
        if self.cx.count() > 0 && seen.len() != wb.sheets.len() {
            return None;
        }
        if wb.sheets.iter().all(|s| s.hidden != Hidden::No) {
            self.err("/sheets", "at least one sheet must be visible", None);
        }
        // Named styles: check their formats once, where they are written.
        let style_names: Vec<String> = self.named.names().iter().map(|s| (*s).to_owned()).collect();
        let asked = self.fmt.asked.get();
        for name in style_names {
            if let Some(p) = self.named.get(&name).cloned() {
                self.intern(p, &format!("/styles/{}", esc(&name)));
            }
        }
        let mut base = self.named.get("default").cloned().unwrap_or_default();
        if let Some(f) = &base.format {
            base.format = Some(self.fmt.resolve(f));
            self.warn(
                "/styles/default/format",
                "the default style gives every cell this number format, texts and dates too",
                None,
            );
        }
        self.link_style = self.intern(
            StyleProps {
                color: Some(match wb.theme.colors.link {
                    Some(c @ Color::Rgb(..)) => c,
                    _ => Color::Rgb(0x05, 0x63, 0xC1),
                }),
                underline: Some(UnderlineSpec(crate::style::Underline::Single)),
                ..StyleProps::default()
            },
            "",
        );
        if let Some(now) = &wb.now {
            match date::parse_iso(now) {
                Some(n) => self.eng.now = Some(n),
                None => self.err(
                    "/now",
                    format!("\"{now}\" is not a date"),
                    Some("write it as \"2026-01-31\" or \"2026-01-31T14:30\"".into()),
                ),
            }
        }
        let created = match &wb.info.date {
            Some(d) => match date::parse_iso(d.trim_end_matches('Z')) {
                Some(n) => Some(n),
                None => {
                    self.err(
                        "/info/date",
                        format!("\"{d}\" is not a date"),
                        Some("write it as \"2026-01-31\" or \"2026-01-31T14:30:00Z\"".into()),
                    );
                    None
                }
            },
            None => None,
        };

        for si in 0..wb.sheets.len() {
            self.sheet_frame(si);
        }
        // Styles that are only described, and the default one, give nothing in
        // a workbook that is there its look.
        self.fmt.asked.set(asked);
        if let Some(host) = host {
            self.join(host);
        }
        for si in 0..wb.sheets.len() {
            self.sheet_rows(si);
        }
        for si in 0..wb.sheets.len() {
            self.sheet_tables(si);
        }
        for si in 0..wb.sheets.len() {
            self.sheet_cells(si);
        }
        self.define_names();
        for si in 0..wb.sheets.len() {
            self.sheet_merges(si);
        }
        for (data, s) in self.eng.sheets.iter_mut().zip(&self.sheets) {
            // With more of them nothing is written anyway.
            if s.merges.iter().map(Range::area).sum::<u64>() <= self.limits.cells {
                data.merge(&s.merges);
            }
        }
        self.formulas();
        for si in 0..wb.sheets.len() {
            self.sheet_charts(si);
        }
        for si in 0..wb.sheets.len() {
            self.sheet_extras(si);
            self.sheet_drawings(si);
            self.sheet_slicers(si);
            self.sheet_pivots(si);
        }
        self.pivot_slicers();
        self.pivot_timelines();
        self.fill_pivots();
        self.settle_percents();
        self.empty_reads();
        self.all_comments();
        // In a workbook that is there already the sheets are not known whole.
        let alone = !self.joins;
        let mut budget = pages::ALL_ROWS;
        for si in 0..wb.sheets.len() {
            if alone {
                self.headings(si);
            }
            self.widths(si);
            if alone {
                self.pages(si, &mut budget);
            }
        }
        self.crossings();

        let active = match &wb.active {
            None => wb
                .sheets
                .iter()
                .position(|s| s.hidden == Hidden::No)
                .unwrap_or(0),
            Some(name) => match self.eng.sheet_by_name(name) {
                Some(i) if wb.sheets[i as usize].hidden == Hidden::No => i as usize,
                Some(_) => {
                    self.err(
                        "/active",
                        format!("the sheet \"{name}\" is hidden and cannot be the one shown first"),
                        None,
                    );
                    0
                }
                None => {
                    let names: Vec<&str> = wb.sheets.iter().map(|s| s.name.as_str()).collect();
                    let hint = suggest(name, &names);
                    self.err(
                        "/active",
                        format!("there is no sheet named \"{name}\""),
                        hint,
                    );
                    0
                }
            },
        };
        self.check_info();
        if let Some((message, hint)) = outside_warning(&self.eng) {
            // First, so that no number of others hides it.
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
        if self.warnings_dropped > 0 {
            self.warnings.push(Problem {
                path: String::new(),
                message: format!("{} more warnings are not shown", self.warnings_dropped),
                hint: None,
            });
        }
        let calculated = !self.eng.out_of_budget
            && self
                .eng
                .formulas
                .iter()
                .all(|f| matches!(f.outcome, Outcome::Value(_)));
        Some(Plan {
            info: wb.info.clone(),
            created,
            fmt: self.fmt,
            theme,
            base,
            sheets: self.sheets,
            styles: self.styles,
            names: self.names,
            active,
            calculated,
            warnings: self.warnings,
        })
    }

    /// Takes over what an existing workbook has.
    fn join(&mut self, host: Host) {
        self.eng.from_1904 = host.from_1904;
        self.host_pivots = host.pivots;
        self.ready = host.ready;
        self.ready_timed = host.ready_timed;
        self.taken_slicers = host.slicers;
        self.taken_names.extend(host.remembered);
        self.slicer_caches = host.caches.into_iter().collect();
        for t in host.tables {
            self.taken_names.insert(t.name.to_lowercase());
            self.eng.add_table(t);
        }
        for (name, scope, e) in host.names {
            self.taken_names.insert(name.to_lowercase());
            match e {
                Some(e) => self.eng.define_name(&name, scope, e),
                None => self.eng.forget_name(&name, scope),
            }
        }
        for (si, h) in host.sheets.into_iter().enumerate().take(self.sheets.len()) {
            let s = &mut self.sheets[si];
            (s.used_rows, s.used_cols) = h.used;
            s.columns = h.columns;
            s.rows = h.rows;
            s.tables = h.tables;
            self.cells = self.cells.saturating_add(h.cells.len() as u64);
            for c in h.cells {
                let content = match c.value {
                    None => {
                        self.unknown.insert((si, c.row, c.col));
                        Content::Blank
                    }
                    Some(Value::Empty) => Content::Blank,
                    Some(Value::Num(n)) => Content::Number(n),
                    Some(v) => Content::Spilled(v),
                };
                let style = match c.format {
                    Some(format) => self.intern(
                        StyleProps {
                            format: Some(format),
                            ..StyleProps::default()
                        },
                        "",
                    ),
                    None => 0,
                };
                let cell = PlanCell {
                    content,
                    style,
                    extra: None,
                };
                self.sheets[si].cells.insert((c.row, c.col), cell);
            }
        }
    }

    fn check_info(&mut self) {
        let info = &self.wb.info;
        let texts = [
            ("title", info.title.as_deref()),
            ("subject", info.subject.as_deref()),
            ("comment", info.comment.as_deref()),
            ("company", info.company.as_deref()),
            ("manager", info.manager.as_deref()),
            ("category", info.category.as_deref()),
            ("status", info.status.as_deref()),
        ];
        for (key, v) in texts {
            if v.is_some_and(|v| utf16_len(v) > MAX_CELL_TEXT || !v.chars().all(allowed_char)) {
                self.err(
                    &format!("/info/{key}"),
                    "the text is too long or holds control characters",
                    None,
                );
            }
        }
        for (i, v) in info.author.0.iter().chain(&info.keywords.0).enumerate() {
            if utf16_len(v) > 255 || !v.chars().all(allowed_char) {
                self.err("/info", format!("entry {} of the authors and keywords is longer than 255 characters or holds control characters", i + 1), None);
            }
        }
        if info.custom.len() > 1000 {
            self.err(
                "/info/custom",
                "there are up to 1000 properties of your own",
                None,
            );
        }
        let custom: Vec<(String, bool)> = info
            .custom
            .iter()
            .map(|(k, v)| {
                let ok_key = !k.is_empty()
                    && utf16_len(k) <= 255
                    && k.chars().all(|c| allowed_char(c) && c != '\n');
                let ok_val = match v {
                    Json::String(s) => utf16_len(s) <= 255 && s.chars().all(allowed_char),
                    Json::Number(n) => n.as_f64().is_some_and(f64::is_finite),
                    Json::Bool(_) => true,
                    _ => false,
                };
                (k.clone(), ok_key && ok_val)
            })
            .collect();
        for (k, ok) in custom {
            if !ok {
                self.err(
                    &format!("/info/custom/{}", esc(&k)),
                    "a property has a name of 1 to 255 characters and a text of up to 255 characters, a number, or true or false",
                    None,
                );
            }
        }
    }

    /// The look of the sheet, its columns and its row heights.
    fn sheet_frame(&mut self, si: usize) {
        let wb = self.wb;
        let sheet: &Sheet = &wb.sheets[si];
        let path = format!("/sheets/{si}");
        let base = match self.named.get("default").cloned() {
            Some(p) => self.intern(p, "/styles/default"),
            None => 0,
        };
        let own = self.look(&sheet.style.0, &sheet.props, &path);
        let style = self.merge(base, own);
        self.sheet_style.push(style);
        self.col_style.push(HashMap::new());
        self.row_style.push(HashMap::new());
        self.col_width.push(HashMap::new());

        let mut cols: Vec<(u32, u32, &ColumnSpec, String)> = Vec::new();
        match &sheet.columns {
            Columns::None => {}
            Columns::List(list) => {
                if list.len() > MAX_COLS as usize {
                    self.err(
                        &format!("{path}/columns"),
                        format!("a sheet has {MAX_COLS} columns"),
                        None,
                    );
                }
                for (i, c) in list.iter().enumerate().take(MAX_COLS as usize) {
                    cols.push((i as u32, i as u32, c, format!("{path}/columns/{i}")));
                }
            }
            Columns::Map(map) => {
                for (k, c) in map {
                    let p = format!("{path}/columns/{}", esc(k));
                    let span = match k.split_once(':') {
                        Some((a, b)) => parse_col(a.trim()).zip(parse_col(b.trim())),
                        None => parse_col(k.trim()).map(|c| (c, c)),
                    };
                    match span {
                        Some((a, b)) if a <= b => cols.push((a, b, c, p)),
                        _ => self.err(&p, format!("\"{k}\" is not a column"), Some("write a column as its letters, such as \"A\", or a span such as \"C:E\"".into())),
                    }
                }
            }
        }
        for (a, b, spec, p) in cols {
            let c = &spec.0;
            if c.level > 7 {
                self.err(
                    &format!("{p}/level"),
                    "the outline level is from 0 to 7",
                    None,
                );
            }
            self.idle_collapsed(&p, c.collapsed, c.level);
            let style = self.look(&c.style.0, &c.props, &p);
            for col in a..=b {
                if self.sheets[si].columns.contains_key(&col) {
                    self.err(
                        &p,
                        format!("column {} is described twice", col_name(col)),
                        None,
                    );
                    break;
                }
                if style != 0 {
                    self.col_style[si].insert(col, style);
                }
                if let Some(w) = c.width {
                    self.col_width[si].insert(col, w);
                }
                let whole = self.merge(self.sheet_style[si], style);
                self.sheets[si].columns.insert(
                    col,
                    PlanColumn {
                        width: None,
                        hidden: c.hidden,
                        level: c.level.min(7),
                        collapsed: c.collapsed,
                        style: whole,
                    },
                );
            }
        }
        for (k, h) in &sheet.row_heights {
            let p = format!("{path}/row_heights/{}", esc(k));
            let span = match k.split_once(':') {
                Some((a, b)) => parse_row(a.trim()).zip(parse_row(b.trim())),
                None => parse_row(k.trim()).map(|r| (r, r)),
            };
            let Some((a, b)) = span.filter(|(a, b)| a <= b) else {
                self.err(
                    &p,
                    format!("\"{k}\" is not a row"),
                    Some(
                        "write a row as its number, such as \"1\", or a span such as \"5:9\""
                            .into(),
                    ),
                );
                continue;
            };
            if !(0.0..=409.0).contains(h) {
                self.err(&p, "a row is from 0 to 409 points high", None);
                continue;
            }
            if u64::from(b - a) >= 100_000 {
                self.err(
                    &p,
                    "heights are given for up to 100000 rows at a time",
                    None,
                );
                continue;
            }
            if !self.spend_rows(u64::from(b - a) + 1, &p) {
                return;
            }
            for r in a..=b {
                self.sheets[si].rows.entry(r).or_default().height = Some(*h);
            }
        }
    }

    /// Counts work that goes row by row, such as heights for a span of
    /// rows or a filter. All of it together is bounded by the limit for
    /// cells, so that a short input cannot ask for endless work.
    fn spend_rows(&mut self, n: u64, path: &str) -> bool {
        self.row_work = self.row_work.saturating_add(n);
        if self.row_work > self.limits.cells {
            self.err(
                path,
                format!(
                    "row heights and filters together touch more than {} rows",
                    self.limits.cells
                ),
                Some("give heights and filters only for the rows that hold something".into()),
            );
            return false;
        }
        true
    }

    fn origin(&mut self, at: Option<&str>, path: &str) -> Option<CellRef> {
        match at {
            None => Some(CellRef::new(0, 0)),
            Some(s) => {
                let c = CellRef::parse(s.trim());
                if c.is_none() {
                    self.err(
                        path,
                        format!("\"{s}\" is not a cell"),
                        Some("write a cell as its column and row, such as \"B3\"".into()),
                    );
                }
                c
            }
        }
    }

    fn sheet_rows(&mut self, si: usize) {
        let wb = self.wb;
        let sheet = &wb.sheets[si];
        let path = format!("/sheets/{si}");
        let Some(origin) = self.origin(sheet.at.as_deref(), &format!("{path}/at")) else {
            return;
        };
        if sheet.rows.len() as u64 + u64::from(origin.row) > u64::from(MAX_ROWS) {
            self.err(
                &format!("{path}/rows"),
                format!("a sheet has {MAX_ROWS} rows"),
                None,
            );
            return;
        }
        for (ri, spec) in sheet.rows.iter().enumerate() {
            let row = &spec.row;
            let r = origin.row + ri as u32;
            let rp = format!("{path}/rows/{ri}");
            if !spec.short {
                if row.level > 7 {
                    self.err(
                        &format!("{rp}/level"),
                        "the outline level is from 0 to 7",
                        None,
                    );
                }
                if let Some(h) = row.height {
                    if !(0.0..=409.0).contains(&h) {
                        self.err(
                            &format!("{rp}/height"),
                            "a row is from 0 to 409 points high",
                            None,
                        );
                    }
                }
                self.idle_collapsed(&rp, row.collapsed, row.level);
                let style = self.look(&row.style.0, &row.props, &rp);
                if style != 0 {
                    self.row_style[si].insert(r, style);
                }
                if style != 0
                    || row.height.is_some()
                    || row.hidden
                    || row.level > 0
                    || row.collapsed
                {
                    let whole = self.merge(self.sheet_style[si], style);
                    let pr = self.sheets[si].rows.entry(r).or_default();
                    if row.height.is_some() {
                        pr.height = row.height;
                    }
                    pr.hidden = row.hidden;
                    pr.level = row.level.min(7);
                    pr.collapsed = row.collapsed;
                    pr.style = if style != 0 { whole } else { 0 };
                }
            }
            if row.cells.len() as u64 + u64::from(origin.col) > u64::from(MAX_COLS) {
                self.err(&rp, format!("a sheet has {MAX_COLS} columns"), None);
                continue;
            }
            for (ci, cell) in row.cells.iter().enumerate() {
                if matches!(cell, CellSpec::Empty) {
                    continue;
                }
                let cp: Arc<str> = if spec.short {
                    format!("{rp}/{ci}").into()
                } else {
                    format!("{rp}/cells/{ci}").into()
                };
                let d = self.draft(cell, si, &cp);
                self.place(
                    si,
                    CellRef::new(r, origin.col + ci as u32),
                    d,
                    0,
                    None,
                    &cp,
                    true,
                );
                if self.cells_full {
                    return;
                }
            }
        }
    }

    fn sheet_cells(&mut self, si: usize) {
        let wb = self.wb;
        let sheet = &wb.sheets[si];
        for (key, spec) in &sheet.cells {
            let path: Arc<str> = format!("/sheets/{si}/cells/{}", esc(key)).into();
            let Some(range) = Range::parse(key.trim()) else {
                self.err(
                    &path,
                    format!("\"{key}\" is not a cell or a range"),
                    Some("write a cell such as \"D5\" or a range such as \"D2:D20\"".into()),
                );
                continue;
            };
            if range.rows() == MAX_ROWS || range.cols() == MAX_COLS {
                self.err(
                    &path,
                    "whole rows and columns cannot be filled cell by cell",
                    Some("give a column its look under \"columns\", or name the cells, such as \"D2:D20\"".into()),
                );
                continue;
            }
            if range.area() > self.limits.cells {
                self.err(
                    &path,
                    format!("the range has more than {} cells", self.limits.cells),
                    None,
                );
                continue;
            }
            let d = self.draft(spec, si, &path);
            if range.area() == 1 {
                self.place(si, range.first(), d, 0, None, &path, true);
                continue;
            }
            if d.colspan > 1 || d.rowspan > 1 {
                self.err(
                    &path,
                    "a range of cells cannot carry colspan or rowspan",
                    Some("to merge the range, list it under \"merge\"".into()),
                );
                continue;
            }
            let mut moved_out = false;
            for r in range.r1..=range.r2 {
                for c in range.c1..=range.c2 {
                    let first = r == range.r1 && c == range.c1;
                    let formula = match &d.formula {
                        Some(e) if first => Some(e.clone()),
                        Some(e) => match shift(e, i64::from(r - range.r1), i64::from(c - range.c1))
                        {
                            Some(e) => Some(e),
                            None => {
                                moved_out = true;
                                continue;
                            }
                        },
                        None => None,
                    };
                    let copy = Draft {
                        content: d.content.clone(),
                        default_format: d.default_format,
                        own: d.own,
                        extra: d.extra.clone(),
                        colspan: 1,
                        rowspan: 1,
                        formula,
                    };
                    self.place(si, CellRef::new(r, c), copy, 0, None, &path, first);
                    if self.cells_full {
                        return;
                    }
                }
            }
            if moved_out {
                self.err(
                    &path,
                    "filled along the range, the formula would point outside the sheet",
                    Some("fix the part that must not move with $, as in $A$1".into()),
                );
            }
        }
    }

    fn sheet_merges(&mut self, si: usize) {
        let wb = self.wb;
        let sheet = &wb.sheets[si];
        for (i, m) in sheet.merge.iter().enumerate() {
            let path = format!("/sheets/{si}/merge/{i}");
            match Range::parse(m.trim()) {
                Some(r) if r.rows() < MAX_ROWS && r.cols() < MAX_COLS && r.area() >= 2 => {
                    self.add_merge(si, r, &path)
                }
                _ => self.err(
                    &path,
                    format!("\"{m}\" is not a range of at least two cells"),
                    Some("write a range such as \"A1:D1\"".into()),
                ),
            }
        }
        // No two merged ranges may share a cell, none may reach into a
        // table, and only the first cell may hold something.
        let merges = self.sheets[si].merges.clone();
        let path = format!("/sheets/{si}");
        let mut sorted: Vec<Range> = merges.clone();
        sorted.sort_by_key(|r| (r.r1, r.c1));
        // Sweep by rows: ranges still open are compared with each new one.
        let mut open: Vec<Range> = Vec::new();
        let mut clash = None;
        for r in &sorted {
            open.retain(|o| o.r2 >= r.r1);
            if let Some(o) = open.iter().find(|o| o.overlaps(r)) {
                clash = Some((*o, *r));
                break;
            }
            open.push(*r);
            if open.len() > 4096 {
                // Many ranges open at once: fall back to what is sure.
                open.sort_by_key(|o| o.r2);
            }
        }
        if let Some((a, b)) = clash {
            self.err(
                &path,
                format!("the merged ranges {} and {} overlap", plain(a), plain(b)),
                None,
            );
        }
        let tables: Vec<Range> = self.sheets[si].tables.iter().map(|t| t.range).collect();
        let mut total: u64 = 0;
        for m in &merges {
            if let Some(t) = tables.iter().find(|t| t.overlaps(m)) {
                self.err(&path, format!("the merged range {} reaches into the table at {}; cells of a table cannot be merged", plain(*m), plain(*t)), None);
            }
            total += m.area();
            if total > self.limits.cells {
                self.err(&path, "the merged ranges cover too many cells", None);
                return;
            }
            let style = self.sheets[si].cells.get(&(m.r1, m.c1)).map(|c| c.style);
            let mut filled: Option<CellRef> = None;
            let mut unseen: Option<CellRef> = None;
            // Cells with content inside the range, found without walking
            // the whole range when it is large.
            for (&(r, c), cell) in self.sheets[si].cells.range((m.r1, 0)..=(m.r2, u32::MAX)) {
                if c < m.c1 || c > m.c2 || (r == m.r1 && c == m.c1) {
                    continue;
                }
                if !matches!(cell.content, Content::Blank) {
                    filled = Some(CellRef::new(r, c));
                    break;
                }
                if cell.extra.is_some() {
                    unseen = unseen.or(Some(CellRef::new(r, c)));
                }
            }
            if let Some(at) = unseen.filter(|_| filled.is_none()) {
                self.warn(
                    &path,
                    format!(
                        "the cell {at} lies inside the merged range {}; its note, comment or link is not seen",
                        plain(*m)
                    ),
                    Some("put it on the first cell of the range".into()),
                );
            }
            if let Some(f) = filled {
                self.err(
                    &path,
                    format!("the cell {}{} lies inside the merged range {} and has content", col_name(f.col), f.row + 1, plain(*m)),
                    Some("only the first cell of a merged range holds something; leave the others null".into()),
                );
                continue;
            }
            // Every cell of the range takes the look of the first, so that
            // borders and fills run around the whole.
            if let Some(style) = style {
                if m.area() <= 10_000 {
                    for r in m.r1..=m.r2 {
                        for c in m.c1..=m.c2 {
                            if (r, c) == (m.r1, m.c1) {
                                continue;
                            }
                            if let Some(cell) = self.sheets[si].cells.get_mut(&(r, c)) {
                                cell.style = style;
                            } else if self.count_cell(&path) {
                                self.sheets[si].cells.insert(
                                    (r, c),
                                    PlanCell {
                                        content: Content::Blank,
                                        style,
                                        extra: None,
                                    },
                                );
                            }
                        }
                    }
                }
            }
            let s = &mut self.sheets[si];
            s.used_rows = s.used_rows.max(m.r2 + 1);
            s.used_cols = s.used_cols.max(m.c2 + 1);
        }
    }

    // ----- tables -----

    fn sheet_tables(&mut self, si: usize) {
        let wb = self.wb;
        for (ti, t) in wb.sheets[si].tables.iter().enumerate() {
            let path = format!("/sheets/{si}/tables/{ti}");
            self.tables += 1;
            if self.tables > self.limits.tables {
                self.err(
                    &path,
                    format!("a workbook has up to {} tables", self.limits.tables),
                    None,
                );
                return;
            }
            self.table(si, t, &path);
            if self.cells_full {
                return;
            }
        }
    }

    /// The order of the rows of a table, as places in the input, and the
    /// Circles are mistakes.
    fn report_circles(&mut self) {
        let circles: Vec<Vec<u32>> = self
            .eng
            .circles
            .iter()
            .take(5)
            .map(|c| c.formulas.clone())
            .collect();
        for circle in circles {
            let Some(&first) = circle.first() else {
                continue;
            };
            let mut names: Vec<String> = circle
                .iter()
                .take(6)
                .map(|&f| {
                    let p = &self.pending[f as usize];
                    format!(
                        "{}!{}{}",
                        quote_sheet(&self.sheets[p.sheet].name),
                        col_name(p.cell.col),
                        p.cell.row + 1
                    )
                })
                .collect();
            if circle.len() > 6 {
                names.push("…".into());
            }
            names.push(names[0].clone());
            let path = Arc::clone(&self.pending[first as usize].path);
            self.err(
                &path,
                format!(
                    "the formulas need each other in a circle: {}",
                    names.join(" → ")
                ),
                Some("a formula cannot use its own result, not even through other cells".into()),
            );
        }
    }

    /// Notes what the calculated columns give by which rows are sorted.
    fn learn_order(&mut self) {
        for late in std::mem::take(&mut self.late) {
            let mut values: Vec<Vec<Value>> = vec![Vec::new(); late.order.len()];
            for (place, from) in late.order.iter().enumerate() {
                for col in &late.cols {
                    let row = late.first + place as u32;
                    let Some(v) = self.plan_value(late.sheet, row, *col) else {
                        let at = CellRef::new(row, *col);
                        self.err(
                            &format!("{}/sort", late.path),
                            format!("the formula in {at} is not calculated here, so the rows cannot be sorted by it"),
                            None,
                        );
                        return;
                    };
                    values[*from as usize].push(v);
                }
            }
            self.sorting.found.insert(late.path, values);
        }
    }

    /// A formula of a row of a table that is sorted: it follows the rows of
    /// the table it names. `None` if it names some rows of it, which do not
    /// stay together.
    fn follow(e: &Expr, sheet: &str, data: Range, places: &[u32]) -> Option<Expr> {
        let mut out = e.clone();
        let mut ok = true;
        out.walk_mut(&mut |x| {
            let Expr::Ref(r) = x else {
                return;
            };
            let here = match &r.sheet {
                None => true,
                Some(SheetRef::One(s)) => crate::formula::value::same_name(s, sheet),
                Some(SheetRef::Span(..)) => false,
            };
            let a = &mut r.area.range;
            if !here || !a.overlaps(&data) || (a.r1 <= data.r1 && a.r2 >= data.r2) {
                return;
            }
            if a.r1 != a.r2 {
                ok = false;
            } else if let Some(to) = places.get((a.r1 - data.r1) as usize) {
                a.r1 = data.r1 + to;
                a.r2 = a.r1;
            }
        });
        ok.then_some(out)
    }

    /// The order of the rows of a table, as places in the input, and the
    /// columns they are sorted by. An empty order is that of the input. Also
    /// which of these columns are calculated.
    #[allow(clippy::type_complexity)]
    fn table_order(
        &mut self,
        t: &Table,
        cols: &[TableColumnPlan],
        data: Option<&DataSet>,
        data_cols: &[Option<usize>],
        path: &str,
    ) -> Option<(Vec<u32>, Vec<(u32, bool)>, Vec<usize>)> {
        let n_rows = data.map_or(t.rows.len(), |d| d.rows.len());
        let mut keys: Vec<(u32, bool)> = Vec::new();
        if t.sort.0.is_empty() {
            return Some((Vec::new(), keys, Vec::new()));
        }
        if t.sort.0.len() > 64 {
            self.err(
                &format!("{path}/sort"),
                "a table is sorted by up to 64 columns",
                None,
            );
            return None;
        }
        for (i, SortSpec(k)) in t.sort.0.iter().enumerate() {
            let kp = format!("{path}/sort/{i}");
            let wanted = k.column.trim().to_lowercase();
            let Some(ci) = cols.iter().position(|c| c.name.to_lowercase() == wanted) else {
                let names: Vec<&str> = cols.iter().map(|c| c.name.as_str()).collect();
                let hint = suggest(&k.column, &names);
                self.err(
                    &kp,
                    format!("the table has no column \"{}\"", k.column),
                    hint,
                );
                return None;
            };
            if cols[ci].formula.is_some() && self.joins {
                self.err(
                    &kp,
                    format!(
                        "the column \"{}\" is calculated; in an existing workbook rows are sorted by columns whose values are given",
                        cols[ci].name
                    ),
                    None,
                );
                return None;
            }
            if keys.iter().any(|(c, _)| *c as usize == ci) {
                self.err(&kp, format!("\"{}\" is named twice", cols[ci].name), None);
                return None;
            }
            keys.push((ci as u32, k.descending));
        }
        if !self.spend_rows(
            (n_rows as u64).saturating_mul(keys.len() as u64),
            &format!("{path}/sort"),
        ) {
            return None;
        }
        // Columns with formulas: what they give is known after a first round.
        let own = |row: &TableRow, ci: usize| {
            let cell = match row {
                TableRow::List(l) => l.get(ci),
                TableRow::Map(m) => m.get(&cols[ci].name).or_else(|| m.get(&cols[ci].field)),
            };
            matches!(cell, Some(CellSpec::Full(c)) if c.formula.is_some())
        };
        let late: Vec<usize> = (keys.iter())
            .map(|(ci, _)| *ci as usize)
            .filter(|ci| cols[*ci].formula.is_some() || t.rows.iter().any(|r| own(r, *ci)))
            .collect();
        if self.joins && !late.is_empty() {
            self.err(
                &format!("{path}/sort"),
                "in an existing workbook rows are sorted by columns whose values are given, not by formulas",
                None,
            );
            return None;
        }
        let learned = self.sorting.learned.get(path);
        if !late.is_empty() && learned.is_none() {
            return Some(((0..n_rows as u32).collect(), keys, late));
        }
        // Columns may share their texts; each is kept once.
        let texts: std::cell::RefCell<HashMap<usize, Value>> = Default::default();
        let keep = |s: &str| -> Value {
            if s.is_empty() {
                return Value::Empty;
            }
            let at = s.as_ptr() as usize;
            texts
                .borrow_mut()
                .entry(at)
                .or_insert_with(|| Value::text(s))
                .clone()
        };
        let plain = |v: &Json, date: bool| -> Value {
            match v {
                Json::Number(n) => n.as_f64().map_or(Value::Empty, Value::Num),
                Json::Bool(b) => Value::Bool(*b),
                Json::String(s) => {
                    let as_date = if date {
                        date::parse_iso(s).or_else(|| date::parse_time(s))
                    } else {
                        None
                    };
                    as_date.map_or_else(|| keep(s), Value::Num)
                }
                _ => Value::Empty,
            }
        };
        let value = |ri: usize, ci: usize| -> Value {
            if let (Some(k), Some(all)) = (late.iter().position(|l| *l == ci), learned) {
                let v = all.get(ri).and_then(|row| row.get(k)).cloned();
                return v.unwrap_or(Value::Empty);
            }
            let is_date = cols[ci].date;
            if let Some(d) = data {
                return data_cols[ci]
                    .and_then(|k| d.rows[ri].get(k))
                    .map_or(Value::Empty, |v| plain(v, is_date));
            }
            let spec = match &t.rows[ri] {
                TableRow::List(l) => l.get(ci),
                TableRow::Map(m) => m.get(&cols[ci].name).or_else(|| m.get(&cols[ci].field)),
            };
            match spec {
                None | Some(CellSpec::Empty) => Value::Empty,
                Some(CellSpec::Value(v)) => plain(v, is_date),
                Some(CellSpec::Full(c)) => {
                    let number = |n: Option<f64>| n.map_or(Value::Empty, Value::Num);
                    if let Some(v) = &c.value {
                        plain(v, is_date)
                    } else if let Some(s) = c.date.as_ref().or(c.datetime.as_ref()) {
                        number(date::parse_iso(s))
                    } else if let Some(s) = &c.time {
                        number(date::parse_time(s))
                    } else if let Some(s) = &c.duration {
                        number(date::parse_duration(s))
                    } else if let Some(runs) = &c.rich {
                        let all: String = runs.iter().map(|r| r.0.text.as_str()).collect();
                        if all.is_empty() {
                            Value::Empty
                        } else {
                            Value::text(all)
                        }
                    } else if let Some(s) = &c.error {
                        ErrKind::parse(s.trim()).map_or(Value::Empty, Value::Err)
                    } else {
                        Value::Empty
                    }
                }
            }
        };
        let values: Vec<Vec<Value>> = (0..n_rows)
            .map(|ri| keys.iter().map(|(ci, _)| value(ri, *ci as usize)).collect())
            .collect();
        let mut order: Vec<u32> = (0..n_rows as u32).collect();
        order.sort_by(|a, b| {
            use std::cmp::Ordering;
            let (a, b) = (&values[*a as usize], &values[*b as usize]);
            for (i, (_, descending)) in keys.iter().enumerate() {
                let (x, y) = (&a[i], &b[i]);
                // Empty cells come last, whichever way the rest goes.
                let o = match (matches!(x, Value::Empty), matches!(y, Value::Empty)) {
                    (true, true) => Ordering::Equal,
                    (true, false) => Ordering::Greater,
                    (false, true) => Ordering::Less,
                    (false, false) => {
                        let o = sort_cmp(x, y);
                        if *descending { o.reverse() } else { o }
                    }
                };
                if o != Ordering::Equal {
                    return o;
                }
            }
            Ordering::Equal
        });
        Some((order, keys, late))
    }

    fn table(&mut self, si: usize, t: &Table, path: &str) {
        let wb = self.wb;
        // The name.
        let name = match &t.name {
            Some(n) => {
                if let Err(msg) = check_name(n) {
                    self.err(&format!("{path}/name"), format!("\"{n}\" cannot be the name of a table: {msg}"), Some("use letters, digits and underscores, starting with a letter, such as \"Sales\"".into()));
                    return;
                }
                if !self.taken_names.insert(n.to_lowercase()) {
                    self.err(&format!("{path}/name"), format!("the name \"{n}\" is used twice"), Some("tables and defined names share their names; capitals make no difference".into()));
                    return;
                }
                n.clone()
            }
            None => {
                let mut n = self.tables;
                loop {
                    let candidate = format!("Table{n}");
                    let free = !wb
                        .names
                        .keys()
                        .any(|k| crate::formula::value::same_name(k, &candidate))
                        && !wb.sheets.iter().flat_map(|s| &s.tables).any(|o| {
                            o.name
                                .as_deref()
                                .is_some_and(|x| crate::formula::value::same_name(x, &candidate))
                        });
                    if free && self.taken_names.insert(candidate.to_lowercase()) {
                        break candidate;
                    }
                    n += 1;
                }
            }
        };
        // The columns.
        if t.columns.is_empty() || t.columns.len() > MAX_COLS as usize {
            self.err(
                &format!("{path}/columns"),
                format!("a table has 1 to {MAX_COLS} columns"),
                None,
            );
            return;
        }
        let mut cols: Vec<TableColumnPlan> = Vec::new();
        let mut plan_cols: Vec<PlanTableColumn> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut ok = true;
        for (ci, spec) in t.columns.iter().enumerate() {
            let c = &spec.0;
            let cp = format!("{path}/columns/{ci}");
            let cname = c.name.trim();
            if cname.is_empty()
                || utf16_len(cname) > 255
                || !cname
                    .chars()
                    .all(|ch| allowed_char(ch) && ch != '\n' && ch != '\t')
            {
                self.err(
                    &format!("{cp}/name"),
                    "the name of a column has 1 to 255 characters on one line",
                    None,
                );
                ok = false;
                continue;
            }
            if !seen.insert(cname.to_lowercase()) {
                self.err(
                    &format!("{cp}/name"),
                    format!("two columns of the table are named \"{cname}\""),
                    Some("give every column its own name; capitals make no difference".into()),
                );
                ok = false;
                continue;
            }
            let formula = match &c.formula {
                Some(f) => {
                    let e = self.parse_formula(f, &format!("{cp}/formula"));
                    ok &= e.is_some();
                    e
                }
                None => None,
            };
            let given = [
                c.total.is_some(),
                c.total_label.is_some(),
                c.total_formula.is_some(),
            ]
            .iter()
            .filter(|x| **x)
            .count();
            if given > 1 {
                self.err(
                    &cp,
                    "a column has one of total, total_label and total_formula",
                    None,
                );
                ok = false;
            }
            let style = self.look(&c.style.0, &c.props, &cp);
            let date = self.styles[style as usize]
                .format
                .as_deref()
                .is_some_and(numfmt::is_date_format);
            cols.push(TableColumnPlan {
                name: cname.to_owned(),
                field: c.field.clone().unwrap_or_else(|| cname.to_owned()),
                formula,
                style,
                date,
            });
            plan_cols.push(PlanTableColumn {
                name: cname.to_owned(),
                formula: None,
                total: c.total,
                total_label: None,
                total_formula: None,
            });
        }
        if !ok {
            return;
        }
        // The rows.
        if t.from.is_some() && !t.rows.is_empty() {
            self.err(
                path,
                "a table takes its rows from \"rows\" or from \"from\", not from both",
                None,
            );
            return;
        }
        let data: Option<&DataSet> = match &t.from {
            Some(name) => match wb.data.get(name) {
                Some(d) => Some(d),
                None => {
                    let names: Vec<&str> = wb.data.keys().map(String::as_str).collect();
                    let hint = suggest(name, &names).or_else(|| {
                        Some("put the data under \"data\" at the top of the workbook".into())
                    });
                    self.err(
                        &format!("{path}/from"),
                        format!("there is no data named \"{name}\""),
                        hint,
                    );
                    return;
                }
            },
            None => None,
        };
        // Where each column finds its value in the data.
        let mut data_cols: Vec<Option<usize>> = Vec::new();
        if let Some(d) = data {
            let mut exact: HashMap<&str, usize> = HashMap::new();
            let mut small: HashMap<String, usize> = HashMap::new();
            for (i, k) in d.columns.iter().enumerate() {
                exact.entry(k).or_insert(i);
                small.entry(k.to_lowercase()).or_insert(i);
            }
            for (ci, c) in cols.iter().enumerate() {
                let found = exact.get(c.field.as_str());
                let found = found
                    .or_else(|| small.get(&c.field.to_lowercase()))
                    .copied();
                if found.is_none() && c.formula.is_none() {
                    let hint = (!self.cx.is_full())
                        .then(|| {
                            let names: Vec<&str> = d.columns.iter().map(String::as_str).collect();
                            suggest(&c.field, &names)
                        })
                        .flatten()
                        .or_else(|| Some("name the column of the data with \"field\"".into()));
                    self.err(
                        &format!("{path}/columns/{ci}"),
                        format!("the data has no column \"{}\"", c.field),
                        hint,
                    );
                    ok = false;
                }
                data_cols.push(found.filter(|_| c.formula.is_none()));
            }
        }
        if !ok {
            return;
        }
        let n_rows = data.map_or(t.rows.len(), |d| d.rows.len());
        if matches!(&t.filter, TableFilter::Columns(m) if !m.is_empty()) && !t.header {
            self.err(
                &format!("{path}/filter"),
                "a table without a header row has no filter",
                None,
            );
            return;
        }
        let Some((order, sort, late)) = self.table_order(t, &cols, data, &data_cols, path) else {
            return;
        };
        let totals = t.totals.unwrap_or_else(|| {
            t.columns.iter().any(|c| {
                c.0.total.is_some() || c.0.total_label.is_some() || c.0.total_formula.is_some()
            })
        });
        for (ci, c) in t.columns.iter().enumerate() {
            let cp = format!("{path}/columns/{ci}");
            self.idle(
                &cp,
                &[
                    ("total", !totals && c.0.total.is_some()),
                    ("total_label", !totals && c.0.total_label.is_some()),
                    ("total_formula", !totals && c.0.total_formula.is_some()),
                ],
                "the table shows no totals row",
                Some("leave out \"totals\": false"),
            );
            let keyed = t.from.is_some() || t.rows.iter().any(|r| matches!(r, TableRow::Map(_)));
            self.idle(
                &cp,
                &[("field", !keyed && c.0.field.is_some())],
                "the rows are lists, which go by the order of the columns",
                None,
            );
        }
        // A table always has at least one row of data.
        let body = n_rows.max(1) as u64;
        let height = u64::from(t.header) + body + u64::from(totals);
        let origin = match &t.at {
            Some(_) => match self.origin(t.at.as_deref(), &format!("{path}/at")) {
                Some(o) => o,
                None => return,
            },
            None => {
                let s = &self.sheets[si];
                let start = wb.sheets[si]
                    .at
                    .as_deref()
                    .and_then(|a| CellRef::parse(a.trim()))
                    .map_or(0, |c| c.col);
                if s.used_rows == 0 {
                    CellRef::new(0, start)
                } else {
                    CellRef::new(s.used_rows + 1, start)
                }
            }
        };
        if u64::from(origin.row) + height > u64::from(MAX_ROWS)
            || u64::from(origin.col) + cols.len() as u64 > u64::from(MAX_COLS)
        {
            self.err(
                path,
                "the table would reach outside the sheet",
                Some(format!(
                    "a sheet has {MAX_ROWS} rows and {MAX_COLS} columns"
                )),
            );
            return;
        }
        let range = Range::new(
            origin,
            CellRef::new(
                origin.row + height as u32 - 1,
                origin.col + cols.len() as u32 - 1,
            ),
        );
        if let Some(o) = self.sheets[si]
            .tables
            .iter()
            .find(|o| o.range.overlaps(&range))
        {
            self.err(
                path,
                format!(
                    "the table at {} overlaps the table \"{}\" at {}",
                    plain(range),
                    o.name,
                    plain(o.range)
                ),
                Some("give one of them another place with \"at\"".into()),
            );
            return;
        }
        let style = match t.style.as_deref() {
            None => Some("TableStyleMedium2".to_owned()),
            Some(s) => match table_style(s) {
                Some(st) => st,
                None => {
                    self.err(&format!("{path}/style"), format!("\"{s}\" is not a look of a table"), Some("the looks are \"light1\" to \"light21\", \"medium1\" to \"medium28\", \"dark1\" to \"dark11\" and \"none\"".into()));
                    return;
                }
            },
        };
        let tidx = self.eng.add_table(TableInfo {
            name: name.clone(),
            sheet: si as u32,
            range,
            header: t.header,
            totals,
            columns: cols.iter().map(|c| c.name.clone()).collect(),
        });

        // Header.
        let mut r = origin.row;
        if t.header {
            for (ci, c) in cols.iter().enumerate() {
                let col = &t.columns[ci].0;
                let hp: Arc<str> = format!("{path}/columns/{ci}").into();
                let own = self.look(
                    &col.header_style.0,
                    &StyleProps::default(),
                    &format!("{hp}/header_style"),
                );
                let d = Draft {
                    content: Content::Text(c.name.clone()),
                    default_format: None,
                    own,
                    extra: None,
                    colspan: 1,
                    rowspan: 1,
                    formula: None,
                };
                self.place(
                    si,
                    CellRef::new(r, origin.col + ci as u32),
                    d,
                    0,
                    None,
                    &hp,
                    true,
                );
            }
            r += 1;
        }
        // Data.
        let first_data = r;
        // Where each row of the input comes to stand.
        let mut places = vec![0u32; order.len()];
        for (to, from) in order.iter().enumerate() {
            places[*from as usize] = to as u32;
        }
        if !late.is_empty() {
            self.late.push(Late {
                path: path.to_owned(),
                sheet: si,
                cols: late.iter().map(|ci| origin.col + *ci as u32).collect(),
                first: r,
                order: order.clone(),
            });
        }
        for ri in 0..n_rows {
            // Where the row stands in the input.
            let src = order.get(ri).map_or(ri, |i| *i as usize);
            let rp = format!("{path}/rows/{src}");
            let row = if data.is_some() {
                None
            } else {
                Some(&t.rows[src])
            };
            if let Some(TableRow::List(list)) = row {
                if list.len() > cols.len() {
                    self.err(
                        &rp,
                        format!(
                            "the row has {} cells, but the table has {} columns",
                            list.len(),
                            cols.len()
                        ),
                        None,
                    );
                }
            }
            if let Some(TableRow::Map(map)) = row {
                for k in map.keys() {
                    if !cols.iter().any(|c| c.name == *k || c.field == *k) {
                        let names: Vec<&str> = cols.iter().map(|c| c.name.as_str()).collect();
                        let hint = suggest(k, &names);
                        self.err(
                            &format!("{rp}/{}", esc(k)),
                            format!("the table has no column \"{k}\""),
                            hint,
                        );
                    }
                }
            }
            for ci in 0..cols.len() {
                let at = CellRef::new(r, origin.col + ci as u32);
                let under = cols[ci].style;
                if let Some(e) = &cols[ci].formula {
                    // A calculated column: every row gets the formula.
                    let given = match row {
                        Some(TableRow::List(l)) => {
                            l.get(ci).is_some_and(|c| !matches!(c, CellSpec::Empty))
                        }
                        Some(TableRow::Map(m)) => {
                            m.contains_key(&cols[ci].name) || m.contains_key(&cols[ci].field)
                        }
                        None => false,
                    };
                    if given {
                        self.err(&rp, format!("the column \"{}\" is calculated by its formula; leave its cell out or null", cols[ci].name), None);
                        continue;
                    }
                    let fp: Arc<str> = format!("{path}/columns/{ci}/formula").into();
                    let Some(expr) = (if ri == 0 {
                        Some(e.clone())
                    } else {
                        shift(e, ri as i64, 0)
                    }) else {
                        continue;
                    };
                    let d = Draft {
                        content: Content::Blank,
                        default_format: None,
                        own: 0,
                        extra: None,
                        colspan: 1,
                        rowspan: 1,
                        formula: Some(expr),
                    };
                    self.place(si, at, d, under, Some(tidx), &fp, ri == 0);
                    continue;
                }
                let (mut d, cp): (Draft, Arc<str>) = match (row, data) {
                    (Some(TableRow::List(l)), _) => {
                        let cp: Arc<str> = format!("{rp}/{ci}").into();
                        match l.get(ci) {
                            Some(spec) => (self.draft(spec, si, &cp), cp),
                            None => (self.draft(&CellSpec::Empty, si, &cp), cp),
                        }
                    }
                    (Some(TableRow::Map(m)), _) => {
                        let key = if m.contains_key(&cols[ci].name) {
                            &cols[ci].name
                        } else {
                            &cols[ci].field
                        };
                        let cp: Arc<str> = format!("{rp}/{}", esc(key)).into();
                        match m.get(key) {
                            Some(spec) => (self.draft(spec, si, &cp), cp),
                            None => (self.draft(&CellSpec::Empty, si, &cp), cp),
                        }
                    }
                    (None, Some(ds)) => {
                        let cp: Arc<str> =
                            format!("/data/{}/{src}", esc(t.from.as_deref().unwrap_or_default()))
                                .into();
                        let v = data_cols[ci]
                            .and_then(|k| ds.rows[src].get(k))
                            .unwrap_or(&Json::Null);
                        let mut d = self.draft(&CellSpec::Empty, si, &cp);
                        d.content = self.scalar(v, &cp);
                        (d, cp)
                    }
                    (None, None) => unreachable!("rows come from the table or from data"),
                };
                if let Some(e) = d.formula.as_ref().filter(|_| !places.is_empty()) {
                    let all = Range {
                        r1: first_data,
                        r2: first_data + body as u32 - 1,
                        ..range
                    };
                    d.formula = Self::follow(e, &wb.sheets[si].name, all, &places);
                    if d.formula.is_none() {
                        self.err(
                            &cp,
                            "the formula names some rows of a table that is sorted, which do not stay together",
                            Some("name one row, whole columns or cells outside the table".into()),
                        );
                        continue;
                    }
                }
                if d.colspan > 1 || d.rowspan > 1 {
                    self.err(&cp, "cells of a table cannot be merged", None);
                    d.colspan = 1;
                    d.rowspan = 1;
                }
                // In a column with a date format, a text that is a date
                // becomes one.
                if cols[ci].date {
                    if let Content::Text(s) = &d.content {
                        match date::parse_iso(s).or_else(|| date::parse_time(s)) {
                            Some(n) => d.content = Content::Number(n),
                            None => self.warn(
                                &cp,
                                format!(
                                    "\"{}\" is not a date and stays text in the date column \"{}\"",
                                    ellipsis(s, 30),
                                    cols[ci].name
                                ),
                                Some("write dates as \"2026-01-31\"".into()),
                            ),
                        }
                    }
                }
                // Every cell of the table exists, so that the look of the
                // column reaches empty cells too.
                if matches!(d.content, Content::Blank)
                    && d.formula.is_none()
                    && under == 0
                    && d.own == 0
                {
                    continue;
                }
                self.place(si, at, d, under, Some(tidx), &cp, true);
                if self.cells_full {
                    return;
                }
            }
            r += 1;
        }
        if n_rows == 0 {
            r += 1;
        }
        let last_data = r - 1;
        // Totals.
        if totals {
            for (ci, c) in cols.iter().enumerate() {
                let col = &t.columns[ci].0;
                let cp: Arc<str> = format!("{path}/columns/{ci}").into();
                let at = CellRef::new(r, origin.col + ci as u32);
                let mut d = Draft {
                    content: Content::Blank,
                    default_format: None,
                    own: 0,
                    extra: None,
                    colspan: 1,
                    rowspan: 1,
                    formula: None,
                };
                let mut under = c.style;
                if let Some(label) = &col.total_label {
                    if let Some(text) = self.clean(label, &format!("{cp}/total_label")) {
                        plan_cols[ci].total_label = Some(text.clone());
                        d.content = Content::Text(text);
                        // A label is text: the number format of the
                        // column does not belong to it.
                        under = 0;
                    }
                } else if let Some(f) = col.total {
                    d.formula = Some(Expr::Call(
                        "SUBTOTAL".into(),
                        vec![
                            Expr::Num(f64::from(f.subtotal_code())),
                            Expr::Table(TableRef {
                                table: name.clone(),
                                items: Vec::new(),
                                columns: Some((c.name.clone(), c.name.clone())),
                            }),
                        ],
                    ));
                    if matches!(f, TotalFn::Count | TotalFn::CountNumbers) {
                        under = 0;
                    }
                } else if let Some(src) = &col.total_formula {
                    d.formula = self.parse_formula(src, &format!("{cp}/total_formula"));
                }
                if matches!(d.content, Content::Blank) && d.formula.is_none() && under == 0 {
                    continue;
                }
                self.place(si, at, d, under, Some(tidx), &cp, true);
            }
        }
        let _ = last_data;
        // Widths said at the columns of the table.
        for (ci, spec) in t.columns.iter().enumerate() {
            if let Some(w) = spec.0.width {
                self.col_width[si]
                    .entry(origin.col + ci as u32)
                    .or_insert(w);
            }
        }
        let s = &mut self.sheets[si];
        s.used_rows = s.used_rows.max(range.r2 + 1);
        s.used_cols = s.used_cols.max(range.c2 + 1);
        s.tables.push(PlanTable {
            name,
            range,
            header: t.header,
            totals,
            columns: plan_cols,
            style,
            banded_rows: t.banded_rows,
            banded_columns: t.banded_columns,
            first_column: t.first_column,
            last_column: t.last_column,
            filter: t.filter != TableFilter::Off && t.header,
            rules: Vec::new(),
            sort,
        });
    }

    // ----- names -----

    fn define_names(&mut self) {
        let wb = self.wb;
        if wb.names.len() > self.limits.names {
            self.err(
                "/names",
                format!("a workbook has up to {} names", self.limits.names),
                None,
            );
            return;
        }
        // A name may use any other, so all are known before one is checked.
        struct Read<'n> {
            name: &'n String,
            path: String,
            scope: Option<u32>,
            comment: Option<String>,
            expr: Arc<Expr>,
        }
        let mut read: Vec<Read> = Vec::new();
        for (name, def) in &wb.names {
            let path = format!("/names/{}", esc(name));
            if let Err(msg) = check_name(name) {
                self.err(&path, format!("\"{name}\" cannot be a name: {msg}"), Some("use letters, digits and underscores, starting with a letter, such as \"TaxRate\"".into()));
                continue;
            }
            if !self.taken_names.insert(name.to_lowercase()) {
                self.err(
                    &path,
                    format!("the name \"{name}\" is used twice"),
                    Some(
                        "tables and defined names share their names; capitals make no difference"
                            .into(),
                    ),
                );
                continue;
            }
            let scope = match &def.sheet {
                None => None,
                Some(s) => match self.eng.sheet_by_name(s) {
                    Some(i) => Some(i),
                    None => {
                        let names: Vec<&str> = wb.sheets.iter().map(|s| s.name.as_str()).collect();
                        let hint = suggest(s, &names);
                        self.err(
                            &format!("{path}/sheet"),
                            format!("there is no sheet named \"{s}\""),
                            hint,
                        );
                        continue;
                    }
                },
            };
            let Some(mut expr) = self.parse_formula(&def.refers, &path) else {
                continue;
            };
            // A reference in a name is fixed and names its sheet: a name
            // means the same cells wherever it is used.
            let home = scope.or(if wb.sheets.len() == 1 { Some(0) } else { None });
            let mut bare = false;
            expr.walk_mut(&mut |e| {
                if let Expr::Ref(r) = e {
                    r.area.abs = [true; 4];
                    if r.sheet.is_none() {
                        match home {
                            Some(h) => {
                                r.sheet = Some(SheetRef::One(wb.sheets[h as usize].name.clone()))
                            }
                            None => bare = true,
                        }
                    }
                }
            });
            if bare {
                self.err(
                    &path,
                    format!("the name \"{name}\" refers to cells without saying on which sheet"),
                    Some(format!(
                        "write the sheet in front, as in \"{}!$B$1\"",
                        quote_sheet(&wb.sheets[0].name)
                    )),
                );
                continue;
            }
            let comment = match &def.comment {
                Some(c) if utf16_len(c) > 255 => {
                    self.err(
                        &format!("{path}/comment"),
                        "the comment of a name has up to 255 characters",
                        None,
                    );
                    None
                }
                Some(c) => self.clean(c, &path),
                None => None,
            };
            let expr = Arc::new(expr);
            self.eng.define_name(name, scope, Arc::clone(&expr));
            read.push(Read {
                name,
                path,
                scope,
                comment,
                expr,
            });
        }
        let home = |scope: Option<u32>| scope.unwrap_or(0);
        for n in &read {
            let at = CellRef::new(0, 0);
            for f in check(&n.expr, &self.eng, home(n.scope), at, None) {
                self.err(&n.path, f.message, f.hint);
            }
        }
        // Which names each one needs to have a value at all. A LAMBDA needs
        // none until it is called, so it may call itself.
        let places: HashMap<*const Expr, usize> = read
            .iter()
            .enumerate()
            .map(|(i, n)| (Arc::as_ptr(&n.expr), i))
            .collect();
        let needs: Vec<Vec<usize>> = read
            .iter()
            .map(|n| {
                let mut out = Vec::new();
                let mut stack: Vec<&Expr> = vec![&n.expr];
                while let Some(e) = stack.pop() {
                    match e {
                        Expr::Name(w) => out.extend(
                            self.eng
                                .name(w, home(n.scope))
                                .and_then(|d| places.get(&Arc::as_ptr(&d.expr)).copied()),
                        ),
                        Expr::Unary(_, a) | Expr::Paren(a) => stack.push(a),
                        Expr::Binary(_, a, b) => stack.extend([&**a, &**b]),
                        Expr::Call(f, args) if f != "LAMBDA" => stack.extend(args),
                        Expr::Apply(f, args) => {
                            stack.push(f);
                            stack.extend(args);
                        }
                        _ => {}
                    }
                }
                out
            })
            .collect();
        for i in circles(&needs) {
            self.err(
                &read[i].path,
                format!("the name \"{}\" refers to itself", read[i].name),
                Some("only a LAMBDA may call itself".into()),
            );
        }
        for Read {
            name,
            scope,
            comment,
            expr,
            ..
        } in read
        {
            let printer = Printer {
                dialect: Dialect::File,
                this_table: None,
                prefix: &file_prefix,
            };
            self.names.push(PlanName {
                name: name.clone(),
                scope: scope.map(|s| s as usize),
                formula: printer.print(&expr),
                comment,
            });
        }
    }

    // ----- formulas -----

    fn formulas(&mut self) {
        // Hand every formula to the engine, in the order they were placed.
        for i in 0..self.pending.len() {
            let (si, at, table) = {
                let p = &self.pending[i];
                (p.sheet, p.cell, p.table)
            };
            let expr = match self.sheets[si]
                .cells
                .get(&(at.row, at.col))
                .map(|c| &c.content)
            {
                Some(Content::Formula(f)) => Arc::clone(&f.expr),
                _ => Arc::new(Expr::Error(ErrKind::Value)),
            };
            if self.pending[i].check {
                let findings = check(&expr, &self.eng, si as u32, at, table);
                let path = Arc::clone(&self.pending[i].path);
                for f in findings {
                    self.err(
                        &path,
                        format!(
                            "the formula ={}: {}",
                            ellipsis(&crate::formula::ast::display(&expr), 60),
                            f.message
                        ),
                        f.hint,
                    );
                }
            }
            self.eng.set_formula(si as u32, at, expr, table);
        }
        if self.cx.count() > 0 {
            // With mistakes in formulas there is nothing worth calculating.
            return;
        }
        self.eng.max_steps = self.limits.calc_steps;
        self.eng.max_filled = self.limits.cells as usize;
        // All passes share what there is.
        let until = || self.limits.calc_time.map(|d| Instant::now() + d);
        self.sorting.until = self.sorting.until.or_else(until);
        self.eng.deadline = self.sorting.until;
        self.eng.spend(self.sorting.steps);
        for (si, s) in self.sheets.iter().enumerate() {
            let rows = s.rows.iter().filter(|(_, r)| r.hidden);
            self.eng.sheets[si].hidden_rows = rows.map(|(r, _)| (*r, false)).collect();
        }
        self.eng.calculate();

        self.report_circles();
        if self.eng.out_of_budget {
            self.warn("", "the calculation was stopped at its limit; the formulas left are calculated by Excel when the file is opened", None);
        }

        // From here on looks are read: filters go by what cells show.
        self.settle_percents();

        // Pivot tables sum up the results, and formulas may read or ask
        // them.
        self.settle_pivots();

        // Filters hide rows by what the cells give. Subtotals leave hidden
        // rows out, so they are calculated again.
        if self.cx.count() == 0 {
            for si in 0..self.sheets.len() {
                self.sheet_filter(si);
                self.table_filters(si);
                self.hidden_in_filters(si);
            }
            let filtered = self
                .eng
                .sheets
                .iter()
                .any(|s| s.hidden_rows.values().any(|f| *f));
            if filtered && self.eng.minds_hidden_rows() {
                let told = self.eng.out_of_budget;
                self.eng.recalculate();
                if self.eng.out_of_budget && !told {
                    self.warn("", "the calculation was stopped at its limit; the formulas left are calculated by Excel when the file is opened", None);
                }
                // What the pivot tables sum up may have changed.
                self.settle_pivots();
            }
        }

        self.end_pivots();
        self.learn_order();
        self.sorting.steps = self.eng.spent();

        // Results.
        let mut left_out = 0u64;
        let mut groups: BTreeMap<(Arc<str>, String), (String, usize)> = BTreeMap::new();
        for i in 0..self.pending.len() {
            let (si, at, table) = {
                let p = &self.pending[i];
                (p.sheet, p.cell, p.table)
            };
            let f = &self.eng.formulas[i];
            let spill = f.spill;
            let dynamic =
                f.dynamic() || spill.is_some() || self.eng.needs_array(&f.expr, si as u32);
            let outcome = f.outcome.clone();
            let this_table = table.map(|t| self.eng.tables[t as usize].name.clone());
            let printer = Printer {
                dialect: Dialect::File,
                this_table: this_table.as_deref(),
                prefix: &file_prefix,
            };
            let text = printer.print(&f.expr);
            let cell_name = format!("{}{}", col_name(at.col), at.row + 1);
            let result = match outcome {
                Outcome::Value(v) => {
                    if let Value::Err(k) = &v {
                        let e = groups
                            .entry((
                                Arc::clone(&self.pending[i].path),
                                format!("gives {}", k.as_str()),
                            ))
                            .or_insert((cell_name, 0));
                        e.1 += 1;
                    }
                    Some(match v {
                        Value::Num(_)
                        | Value::Text(_)
                        | Value::Bool(_)
                        | Value::Err(_)
                        | Value::Empty => v,
                        _ => Value::Err(ErrKind::Value),
                    })
                }
                Outcome::Unknown(_) if self.pivot_readers.contains(&(i as u32)) => None,
                Outcome::Unknown(why) => {
                    let e = groups.entry((Arc::clone(&self.pending[i].path), format!("is not calculated here ({why}); Excel calculates it when the file is opened"))).or_insert((cell_name, 0));
                    e.1 += 1;
                    None
                }
                Outcome::Pending => None,
            };
            let result = result.filter(|v| self.fits(v, &mut left_out));
            // The cells a dynamic array fills hold its values.
            if let Some(range) = spill {
                for r in range.r1..=range.r2 {
                    for c in range.c1..=range.c2 {
                        if (r, c) == (at.row, at.col) {
                            continue;
                        }
                        let Ok(v) = self.eng.cell(si as u32, r, c) else {
                            continue;
                        };
                        if matches!(v, Value::Empty) || !self.fits(&v, &mut left_out) {
                            continue;
                        }
                        if let Some(cell) = self.sheets[si].cells.get_mut(&(r, c)) {
                            if matches!(cell.content, Content::Blank) {
                                cell.content = Content::Spilled(v);
                            }
                        } else if self.count_cell("") {
                            let style = self.context(si, r, c);
                            self.sheets[si].cells.insert(
                                (r, c),
                                PlanCell {
                                    content: Content::Spilled(v),
                                    style,
                                    extra: None,
                                },
                            );
                        }
                    }
                }
                let s = &mut self.sheets[si];
                s.used_rows = s.used_rows.max(range.r2 + 1);
                s.used_cols = s.used_cols.max(range.c2 + 1);
            }
            if let Some(Content::Formula(pf)) = self.sheets[si]
                .cells
                .get_mut(&(at.row, at.col))
                .map(|c| &mut c.content)
            {
                pf.text = text;
                pf.result = result;
                pf.dynamic = dynamic;
                pf.spill = spill;
            }
        }
        // Filters, pivot tables and the cells that results fill count too.
        self.settle_percents();
        if left_out > 0 {
            self.warn(
                "",
                format!(
                    "the results of {left_out} cell(s) are left out, because the texts would come to more than {} MB; Excel calculates them when the file is opened",
                    self.limits.text_bytes >> 20
                ),
                None,
            );
        }
        for ((path, what), (cell, n)) in groups {
            let more = if n > 1 {
                format!(", and so do {} more cells filled with it", n - 1)
            } else {
                String::new()
            };
            self.warn(&path, format!("the formula in {cell} {what}{more}"), None);
        }
        // Formulas kept by the tables, as the file stores them.
        for si in 0..self.sheets.len() {
            for ti in 0..self.sheets[si].tables.len() {
                let t = self.sheets[si].tables[ti].clone();
                let Some(info) = self
                    .eng
                    .table_by_name(&t.name)
                    .map(|i| self.eng.tables[i as usize].clone())
                else {
                    continue;
                };
                for ci in 0..t.columns.len() {
                    let col = t.range.c1 + ci as u32;
                    if let Some(d) = info.data() {
                        if let Some(Content::Formula(f)) =
                            self.sheets[si].cells.get(&(d.r1, col)).map(|c| &c.content)
                        {
                            let text = f.text.clone();
                            self.sheets[si].tables[ti].columns[ci].formula = Some(text);
                        }
                    }
                    if t.totals && t.columns[ci].total.is_none() {
                        if let Some(Content::Formula(f)) = self.sheets[si]
                            .cells
                            .get(&(t.range.r2, col))
                            .map(|c| &c.content)
                        {
                            let text = f.text.clone();
                            self.sheets[si].tables[ti].columns[ci].total_formula = Some(text);
                        }
                    }
                }
            }
        }
    }

    // ----- charts -----

    /// The cells a text names, for a chart.
    fn area(&mut self, text: &str, si: usize, path: &str, whole_table: bool) -> Option<ChartRange> {
        let body = text.trim();
        let body = body.strip_prefix('=').unwrap_or(body);
        let hint = Some(
            "name cells such as \"B2:B13\", \"Budget!B2:B13\" or \"Sales[Amount]\"".to_owned(),
        );
        let Ok(expr) = parse(body) else {
            self.err(path, format!("\"{text}\" does not name cells"), hint);
            return None;
        };
        let mut expr = expr.unparen().clone();
        let mut home = si;
        if let Expr::Name(n) = &expr {
            if let Some(t) = self.eng.table_by_name(n) {
                let info = &self.eng.tables[t as usize];
                let mut range = info.range;
                if !whole_table {
                    range = info.data()?;
                } else if info.totals {
                    range.r2 -= 1;
                }
                return Some(ChartRange {
                    sheet: info.sheet as usize,
                    range,
                });
            }
            if let Some(def) = self.eng.name(n, si as u32) {
                home = def.scope.map_or(si, |s| s as usize);
                expr = def.expr.unparen().clone();
            }
        }
        match &expr {
            Expr::Ref(r) => {
                let sheet = match &r.sheet {
                    None => home,
                    Some(SheetRef::One(name)) => match self.eng.sheet_by_name(name) {
                        Some(i) => i as usize,
                        None => {
                            let names: Vec<&str> =
                                self.sheets.iter().map(|s| s.name.as_str()).collect();
                            let h = suggest(name, &names);
                            self.err(path, format!("there is no sheet named \"{name}\""), h);
                            return None;
                        }
                    },
                    Some(SheetRef::Span(..)) => {
                        self.err(path, "a chart reads cells of one sheet", hint);
                        return None;
                    }
                };
                let mut range = r.area.range;
                // Whole rows and columns end where the sheet's content ends.
                match r.area.kind {
                    AreaKind::Cols => {
                        range.r1 = 0;
                        range.r2 = self.sheets[sheet].used_rows.max(1) - 1;
                    }
                    AreaKind::Rows => {
                        range.c1 = 0;
                        range.c2 = self.sheets[sheet].used_cols.max(1) - 1;
                    }
                    _ => {}
                }
                Some(ChartRange { sheet, range })
            }
            Expr::Table(t) => {
                let Some(idx) = self.eng.table_by_name(&t.table) else {
                    let names: Vec<&str> =
                        self.eng.tables.iter().map(|t| t.name.as_str()).collect();
                    let h = suggest(&t.table, &names);
                    self.err(path, format!("there is no table named \"{}\"", t.table), h);
                    return None;
                };
                let info = self.eng.tables[idx as usize].clone();
                let full = info.range;
                let mut rows: Option<(u32, u32)> = None;
                let mut add = |a: u32, b: u32| {
                    rows = Some(match rows {
                        Some((x, y)) => (x.min(a), y.max(b)),
                        None => (a, b),
                    });
                };
                if t.items.is_empty() {
                    if let Some(d) = info.data() {
                        add(d.r1, d.r2);
                    }
                }
                for item in &t.items {
                    match item {
                        TableItem::All => add(full.r1, full.r2),
                        TableItem::Data => {
                            if let Some(d) = info.data() {
                                add(d.r1, d.r2);
                            }
                        }
                        TableItem::Headers if info.header => add(full.r1, full.r1),
                        TableItem::Totals if info.totals => add(full.r2, full.r2),
                        _ => {
                            self.err(
                                path,
                                format!("\"{text}\" names a part the table does not have"),
                                None,
                            );
                            return None;
                        }
                    }
                }
                let (r1, r2) = rows?;
                let (c1, c2) = match &t.columns {
                    None => (full.c1, full.c2),
                    Some((a, b)) => {
                        let find = |n: &str| info.column(n);
                        match (find(a), find(b)) {
                            (Some(x), Some(y)) => (full.c1 + x.min(y), full.c1 + x.max(y)),
                            _ => {
                                let missing = if find(a).is_none() { a } else { b };
                                let names: Vec<&str> =
                                    info.columns.iter().map(String::as_str).collect();
                                let h = suggest(missing, &names);
                                self.err(
                                    path,
                                    format!(
                                        "the table \"{}\" has no column \"{missing}\"",
                                        info.name
                                    ),
                                    h,
                                );
                                return None;
                            }
                        }
                    }
                };
                Some(ChartRange {
                    sheet: info.sheet as usize,
                    range: Range { r1, c1, r2, c2 },
                })
            }
            _ => {
                self.err(path, format!("\"{text}\" does not name cells"), hint);
                None
            }
        }
    }

    fn line(&mut self, text: &str, si: usize, path: &str) -> Option<ChartRange> {
        let a = self.area(text, si, path, false)?;
        if a.range.rows() > 1 && a.range.cols() > 1 {
            self.err(path, format!("\"{text}\" is a block of {} rows and {} columns; a series reads one row or one column", a.range.rows(), a.range.cols()), Some("name one column, or give the whole block to the chart as \"data\"".into()));
            return None;
        }
        Some(a)
    }

    /// Checks what is said of an axis, which a chart may not have.
    fn check_axis(&mut self, axis: &Axis, there: bool, path: &str) -> Axis {
        let mut a = axis.clone();
        if let Some(f) = &a.format {
            let asked = self.fmt.asked.get();
            let code = self.fmt.resolve(f);
            self.fmt.asked.set(asked || there && self.fmt.asked.get());
            if numfmt::validate(&code).is_err() {
                self.err(
                    &format!("{path}/format"),
                    format!("\"{f}\" is not a number format"),
                    None,
                );
                a.format = None;
            } else {
                a.format = Some(code);
            }
        }
        if let (Some(lo), Some(hi)) = (a.min, a.max) {
            if lo >= hi {
                self.err(
                    path,
                    "the smallest value of an axis lies below its largest",
                    None,
                );
            }
        }
        if a.step.is_some_and(|s| s <= 0.0) {
            self.err(
                &format!("{path}/step"),
                "the step of an axis is above zero",
                None,
            );
        }
        if a.log && a.min.is_some_and(|m| m <= 0.0) {
            self.err(
                &format!("{path}/min"),
                "a logarithmic axis starts above zero",
                None,
            );
        }
        a
    }

    /// Warns of what is said of axes, gaps and the like where a chart of this
    /// kind has none.
    fn idle_chart_words(&mut self, c: &Chart, series: &[PlanSeries], path: &str) {
        use ChartKind as K;
        let given = |a: &Axis| *a != Axis::default();
        let round = matches!(c.kind, K::Pie | K::Doughnut);
        let second = series.iter().any(|s| s.secondary);
        if round {
            self.idle(
                path,
                &[
                    ("x_axis", given(&c.x_axis)),
                    ("y_axis", given(&c.y_axis)),
                    ("y2_axis", given(&c.y2_axis)),
                ],
                "a pie or doughnut chart has no axes",
                None,
            );
        } else {
            self.idle(
                path,
                &[("y2_axis", !second && given(&c.y2_axis))],
                "no series uses the second axis",
                Some("give a series \"axis\": \"secondary\""),
            );
            if !matches!(c.kind, K::Scatter | K::Bubble) {
                let x = &c.x_axis;
                // A stock chart counts days there, if they are days.
                let days = series.first().and_then(|s| s.categories);
                let named = days.is_none_or(|r| {
                    let cells = &self.sheets[r.sheet].cells;
                    let col = r.range.c1;
                    (r.range.r1..=r.range.r2).take(1000).any(|row| {
                        let cell = cells.get(&(row, col));
                        matches!(cell.map(|c| &c.content), Some(Content::Text(_)))
                    })
                });
                let names = c.kind != K::Stock || named;
                self.idle(
                    &format!("{path}/x_axis"),
                    &[
                        ("min", names && x.min.is_some()),
                        ("max", names && x.max.is_some()),
                        ("step", names && x.step.is_some()),
                        ("log", x.log),
                    ],
                    "this axis names the categories and does not count",
                    Some("the values run along \"y_axis\""),
                );
            }
        }
        let kinds = || series.iter().map(|s| s.kind.unwrap_or(c.kind));
        let barred = kinds().any(|k| matches!(k, K::Column | K::Bar));
        self.idle(
            path,
            &[
                ("gap", !barred && c.gap.is_some()),
                ("overlap", !barred && c.overlap.is_some()),
            ],
            "only columns and bars stand apart or over each other",
            None,
        );
        self.idle(
            path,
            &[
                (
                    "bubble_scale",
                    c.kind != K::Bubble && c.bubble_scale.is_some(),
                ),
                (
                    "negative_bubbles",
                    c.kind != K::Bubble && c.negative_bubbles,
                ),
            ],
            "only a bubble chart has bubbles",
            None,
        );
        self.idle(
            path,
            &[(
                "markers",
                c.kind == K::Scatter && c.smooth.is_none() && c.markers == Some(false),
            )],
            "without lines a scatter chart has only its points",
            Some("\"smooth\": false or true draws lines"),
        );
        for (i, s) in c.series.iter().enumerate() {
            let sp = format!("{path}/series/{i}");
            self.idle(
                &sp,
                &[("axis", round && s.axis == AxisSide::Secondary)],
                "a pie or doughnut chart has no axes",
                None,
            );
            self.idle(
                &sp,
                &[
                    ("smooth", c.kind == K::Scatter && s.smooth.is_some()),
                    ("markers", c.kind == K::Scatter && s.markers.is_some()),
                ],
                "a scatter chart draws all its series alike",
                Some("say it for the whole chart"),
            );
            self.idle(
                &sp,
                &[("color", c.kind == K::Stock && s.color.is_some())],
                "the series of a stock chart are drawn as one",
                None,
            );
        }
    }

    /// Warns of words for lines where a chart has none.
    fn line_words(
        &mut self,
        kind: ChartKind,
        width: bool,
        smooth: bool,
        markers: bool,
        path: &str,
    ) {
        use ChartKind as K;
        let lined = matches!(kind, K::Line | K::Scatter | K::Radar);
        let curved = matches!(kind, K::Line | K::Scatter);
        for (word, given, fits) in [
            ("line_width", width, lined),
            ("smooth", smooth, curved),
            ("markers", markers, lined),
        ] {
            if given && !fits {
                self.warn(
                    &format!("{path}/{word}"),
                    format!("a chart of this kind has no lines between points; \"{word}\" changes nothing"),
                    None,
                );
            }
        }
    }

    fn check_labels(
        &mut self,
        labels: Option<&Labels>,
        kind: ChartKind,
        stacked: Stacking,
        path: &str,
    ) -> Option<Labels> {
        let mut l = labels?.clone();
        if !(l.value || l.category || l.series || l.percent || l.size) {
            return None;
        }
        if l.percent && !matches!(kind, ChartKind::Pie | ChartKind::Doughnut) {
            self.err(
                path,
                "only the labels of pie and doughnut charts show a share in per cent",
                None,
            );
        }
        if l.size && kind != ChartKind::Bubble {
            self.err(path, "only the labels of bubble charts show a size", None);
        }
        if let Some(f) = &l.format {
            let code = self.fmt.resolve(f);
            if numfmt::validate(&code).is_err() {
                self.err(
                    &format!("{path}/format"),
                    format!("\"{f}\" is not a number format"),
                    None,
                );
                l.format = None;
            } else {
                l.format = Some(code);
            }
        }
        const POS: [&str; 9] = [
            "center",
            "inside-end",
            "outside-end",
            "inside-base",
            "above",
            "below",
            "left",
            "right",
            "best-fit",
        ];
        if let Some(p) = &l.position {
            if !POS.contains(&p.as_str()) {
                let hint = suggest(p, &POS);
                self.err(
                    &format!("{path}/position"),
                    format!("\"{p}\" is not a place for labels"),
                    hint,
                );
                l.position = None;
            } else {
                // A place the kind does not know would make Excel repair
                // the file.
                let known = label_places(kind, stacked);
                if !known.contains(&p.as_str()) {
                    let hint = if known.is_empty() {
                        "leave the position out".to_owned()
                    } else {
                        format!("the places are {}", known.join(", "))
                    };
                    self.err(
                        &format!("{path}/position"),
                        format!("a chart of this kind has no labels at \"{p}\""),
                        Some(hint),
                    );
                    l.position = None;
                }
            }
        }
        Some(l)
    }

    fn sheet_charts(&mut self, si: usize) {
        let wb = self.wb;
        // Charts without a place stand to the right of the content, one
        // below the other.
        let mut next_row = 0u32;
        let free_col = self.sheets[si].used_cols + u32::from(self.sheets[si].used_cols > 0);
        for (ci, c) in wb.sheets[si].charts.iter().enumerate() {
            let path = format!("/sheets/{si}/charts/{ci}");
            self.charts += 1;
            if self.charts > self.limits.charts {
                self.err(
                    &path,
                    format!("a workbook has up to {} charts", self.limits.charts),
                    None,
                );
                return;
            }
            let free = CellRef::new(next_row.min(MAX_ROWS - 1), free_col.min(MAX_COLS - 1));
            let Some(at) = self.chart_frame(c, &path, free) else {
                continue;
            };
            self.new_words_elsewhere(c, &path);
            let newer = newer::is_newer(c.kind);
            if newer {
                let chart = self.new_chart(si, c, &path, at);
                self.sheets[si].new_charts.extend(chart);
            } else if let Some(chart) = self.chart(si, c, &path, at) {
                self.sheets[si].charts.push(chart);
            }
            if c.at.is_none() {
                next_row = next_row.saturating_add((c.height / 20.0).ceil() as u32 + 1);
            }
        }
    }

    /// Where a chart stands, if what it says of its place and size is right.
    fn chart_frame(&mut self, c: &Chart, path: &str, free: CellRef) -> Option<CellRef> {
        let at = match &c.at {
            Some(_) => self.origin(c.at.as_deref(), &format!("{path}/at"))?,
            None => free,
        };
        if !(32.0..=4000.0).contains(&c.width) || !(32.0..=4000.0).contains(&c.height) {
            self.err(
                path,
                "a chart is from 32 to 4000 pixels wide and high",
                None,
            );
            return None;
        }
        if c.data.is_some() && !c.series.is_empty() {
            self.err(
                path,
                "a chart takes its series from \"series\" or from \"data\", not from both",
                None,
            );
            return None;
        }
        Some(at)
    }

    fn chart(&mut self, si: usize, c: &Chart, path: &str, at: CellRef) -> Option<PlanChart> {
        let mut series: Vec<PlanSeries> = Vec::new();
        if let Some(data) = &c.data {
            let dp = format!("{path}/data");
            let block = self.area(data, si, &dp, true)?;
            let r = block.range;
            if r.rows() < 2 || r.cols() < 2 {
                self.err(&dp, format!("\"{data}\" has {} rows and {} columns; the data of a chart has the categories in its first column and a name per series in its first row", r.rows(), r.cols()), None);
                return None;
            }
            let cats = ChartRange {
                sheet: block.sheet,
                range: Range {
                    r1: r.r1 + 1,
                    c1: r.c1,
                    r2: r.r2,
                    c2: r.c1,
                },
            };
            // In a bubble chart every series has two columns: the y values
            // and, beside them, the sizes.
            let bubble = c.kind == ChartKind::Bubble;
            if bubble && r.cols() % 2 == 0 {
                self.err(&dp, format!("\"{data}\" has {} columns; the data of a bubble chart has the x values in its first column, and then two columns per series: the y values and the sizes", r.cols()), None);
                return None;
            }
            for col in (r.c1 + 1..=r.c2).step_by(if bubble { 2 } else { 1 }) {
                series.push(PlanSeries {
                    name: Some(SeriesName::Cell(ChartRange {
                        sheet: block.sheet,
                        range: Range {
                            r1: r.r1,
                            c1: col,
                            r2: r.r1,
                            c2: col,
                        },
                    })),
                    values: ChartRange {
                        sheet: block.sheet,
                        range: Range {
                            r1: r.r1 + 1,
                            c1: col,
                            r2: r.r2,
                            c2: col,
                        },
                    },
                    categories: Some(cats),
                    sizes: bubble.then_some(ChartRange {
                        sheet: block.sheet,
                        range: Range {
                            r1: r.r1 + 1,
                            c1: col + 1,
                            r2: r.r2,
                            c2: col + 1,
                        },
                    }),
                    kind: None,
                    secondary: false,
                    color: None,
                    line_width: None,
                    smooth: None,
                    markers: None,
                    labels: None,
                    trendline: None,
                });
            }
        }
        for (i, s) in c.series.iter().enumerate() {
            let sp = format!("{path}/series/{i}");
            let values = self.line(&s.values, si, &format!("{sp}/values"));
            let categories = match &s.categories {
                Some(t) => self.line(t, si, &format!("{sp}/categories")),
                None => None,
            };
            let sizes = match &s.sizes {
                Some(t) => self.line(t, si, &format!("{sp}/sizes")),
                None => None,
            };
            if c.kind == ChartKind::Bubble && s.sizes.is_none() {
                self.err(
                    &sp,
                    "a series of a bubble chart needs the sizes of its bubbles under \"sizes\"",
                    None,
                );
            } else if c.kind != ChartKind::Bubble && s.sizes.is_some() {
                self.err(
                    &format!("{sp}/sizes"),
                    "only the series of a bubble chart have sizes",
                    Some("set the \"type\" of the chart to \"bubble\"".into()),
                );
            }
            let name = match &s.name {
                None => None,
                Some(n) if n.trim_start().starts_with('=') => {
                    let a = self.line(n, si, &format!("{sp}/name"));
                    a.map(|a| {
                        SeriesName::Cell(ChartRange {
                            sheet: a.sheet,
                            range: Range::cell(a.range.first()),
                        })
                    })
                }
                Some(n) => self.clean(n, &format!("{sp}/name")).map(SeriesName::Text),
            };
            if let Some(k) = s.kind {
                let ok = matches!(k, ChartKind::Column | ChartKind::Line | ChartKind::Area)
                    && matches!(
                        c.kind,
                        ChartKind::Column | ChartKind::Line | ChartKind::Area
                    );
                if !ok && k != c.kind {
                    self.err(
                        &format!("{sp}/type"),
                        "only column, line and area charts can be combined",
                        None,
                    );
                }
            }
            if let Some(w) = s.line_width {
                if !(0.0..=100.0).contains(&w) {
                    self.err(
                        &format!("{sp}/line_width"),
                        "a line is up to 100 points wide",
                        None,
                    );
                }
            }
            if let Some(t) = &s.trendline {
                if t.order.is_some_and(|o| !(2..=6).contains(&o)) {
                    self.err(
                        &format!("{sp}/trendline/order"),
                        "the order of a polynomial is from 2 to 6",
                        None,
                    );
                }
                if t.period.is_some_and(|p| !(2..=255).contains(&p)) {
                    self.err(
                        &format!("{sp}/trendline/period"),
                        "a moving average takes 2 to 255 points",
                        None,
                    );
                }
                if matches!(
                    c.kind,
                    ChartKind::Pie | ChartKind::Doughnut | ChartKind::Radar | ChartKind::Stock
                ) || c.stacked != Stacking::None
                {
                    self.err(
                        &format!("{sp}/trendline"),
                        "pie, doughnut, radar, stock and stacked charts have no trend lines",
                        None,
                    );
                }
            }
            let kind = s.kind.unwrap_or(c.kind);
            self.line_words(
                kind,
                s.line_width.is_some(),
                s.smooth == Some(true),
                s.markers == Some(true),
                &sp,
            );
            let labels = self.check_labels(
                s.labels.as_ref(),
                kind,
                // A second kind is never stacked.
                if kind == c.kind {
                    c.stacked
                } else {
                    Stacking::None
                },
                &format!("{sp}/labels"),
            );
            let Some(values) = values else { continue };
            if let Some(cats) = categories {
                if cats.range.area() != values.range.area() {
                    self.warn(
                        &sp,
                        format!(
                            "the series has {} values but {} categories",
                            values.range.area(),
                            cats.range.area()
                        ),
                        None,
                    );
                }
            }
            if let Some(sizes) = sizes {
                if sizes.range.area() != values.range.area() {
                    self.err(
                        &format!("{sp}/sizes"),
                        format!(
                            "the series has {} values but {} sizes",
                            values.range.area(),
                            sizes.range.area()
                        ),
                        None,
                    );
                }
            }
            series.push(PlanSeries {
                name,
                values,
                categories,
                sizes,
                kind: s.kind.filter(|k| *k != c.kind),
                secondary: s.axis == AxisSide::Secondary,
                color: s.color,
                line_width: s.line_width,
                smooth: s.smooth,
                markers: s.markers,
                labels,
                trendline: s.trendline.clone(),
            });
        }
        if series.is_empty() {
            if c.series.is_empty() && c.data.is_none() {
                self.err(
                    path,
                    "a chart needs \"series\" or \"data\"",
                    Some("give the cells to draw, such as \"data\": \"A1:C13\"".into()),
                );
            }
            return None;
        }
        if series.len() > self.limits.series {
            self.err(
                path,
                format!("a chart has up to {} series", self.limits.series),
                None,
            );
            return None;
        }
        // A combined chart has lines if any of its kinds has.
        let lined = series
            .iter()
            .filter_map(|s| s.kind)
            .find(|k| *k == ChartKind::Line)
            .unwrap_or(c.kind);
        self.line_words(
            lined,
            false,
            c.smooth == Some(true),
            c.markers == Some(true),
            path,
        );
        self.idle_chart_words(c, &series, path);
        if c.bubble_scale.is_some_and(|s| !(1..=300).contains(&s)) {
            self.err(
                &format!("{path}/bubble_scale"),
                "bubbles are drawn at 1 to 300 per cent of the usual size",
                None,
            );
            return None;
        }
        let mut kinds: Vec<ChartKind> = series.iter().filter_map(|s| s.kind).collect();
        kinds.sort_by_key(|k| *k as u8);
        kinds.dedup();
        if kinds.len() > 1 {
            self.err(
                path,
                "a chart combines two kinds, such as columns and lines, not three",
                None,
            );
        }
        match c.kind {
            ChartKind::Scatter | ChartKind::Bubble => {
                if series.iter().any(|s| s.categories.is_none()) {
                    self.err(
                        path,
                        "every series of a scatter or bubble chart needs its x values under \"categories\"",
                        None,
                    );
                }
            }
            ChartKind::Stock => {
                if !(3..=4).contains(&series.len()) {
                    self.err(path, "a stock chart has three series (high, low, close) or four (open, high, low, close)", None);
                }
            }
            _ => {}
        }
        if c.stacked != Stacking::None
            && !matches!(
                c.kind,
                ChartKind::Column | ChartKind::Bar | ChartKind::Line | ChartKind::Area
            )
        {
            self.err(
                &format!("{path}/stacked"),
                "only column, bar, line and area charts can be stacked",
                None,
            );
        }
        if c.hole.is_some_and(|h| !(10..=90).contains(&h)) {
            self.err(
                &format!("{path}/hole"),
                "the hole of a doughnut is from 10 to 90 per cent",
                None,
            );
        }
        if c.gap.is_some_and(|g| g > 500) {
            self.err(
                &format!("{path}/gap"),
                "the gap is from 0 to 500 per cent",
                None,
            );
        }
        if c.overlap.is_some_and(|o| !(-100..=100).contains(&o)) {
            self.err(
                &format!("{path}/overlap"),
                "the overlap is from -100 to 100 per cent",
                None,
            );
        }
        if c.style.is_some_and(|s| !(1..=48).contains(&s)) {
            self.err(
                &format!("{path}/style"),
                "the built-in looks are numbered 1 to 48",
                None,
            );
        }
        let title = match &c.title {
            Some(t) => self
                .clean(t, &format!("{path}/title"))
                .filter(|t| !t.is_empty()),
            None => None,
        };
        let alt = self.alt(c.alt.as_ref(), &format!("{path}/alt"));
        let (x, y) = newer::axes(c.kind);
        let second = c
            .series
            .iter()
            .any(|s| s.axis == crate::model::AxisSide::Secondary);
        let x_axis = self.check_axis(&c.x_axis, x, &format!("{path}/x_axis"));
        let y_axis = self.check_axis(&c.y_axis, y, &format!("{path}/y_axis"));
        let y2_axis = self.check_axis(&c.y2_axis, y && second, &format!("{path}/y2_axis"));
        let labels = self.check_labels(
            c.labels.as_ref(),
            c.kind,
            c.stacked,
            &format!("{path}/labels"),
        );
        let legend = match c.legend {
            Some(Legend(p)) => p,
            None if series.len() == 1
                && !matches!(c.kind, ChartKind::Pie | ChartKind::Doughnut) =>
            {
                LegendPosition::None
            }
            None => LegendPosition::Right,
        };
        Some(PlanChart {
            kind: c.kind,
            at,
            width: c.width,
            height: c.height,
            title,
            series,
            stacked: c.stacked,
            x_axis,
            y_axis,
            y2_axis,
            legend,
            labels,
            style: c.style,
            colors: c.colors.clone(),
            bubbles: (c.bubble_scale.unwrap_or(100), c.negative_bubbles),
            hole: c.hole,
            gap: c.gap,
            overlap: c.overlap,
            smooth: c.smooth,
            markers: c.markers,
            alt,
        })
    }

    // ----- widths -----

    /// Fits the columns to what they hold.
    fn widths(&mut self, si: usize) {
        let mut need: HashMap<u32, f64> = HashMap::new();
        let wide: HashSet<(u32, u32)> = self.sheets[si]
            .merges
            .iter()
            .filter(|m| m.cols() > 1 && m.area() <= 10_000)
            .flat_map(|m| (m.r1..=m.r2).flat_map(move |r| (m.c1..=m.c2).map(move |c| (r, c))))
            .collect();
        let filters: HashSet<(u32, u32)> = self.sheets[si]
            .tables
            .iter()
            .filter(|t| t.filter)
            .map(|t| t.range)
            .chain(self.sheets[si].filter.as_ref().map(|f| f.range))
            .flat_map(|t| (t.c1..=t.c2).map(move |c| (t.r1, c)))
            .collect();
        let base_size = self.base_size();
        let sheet = &self.sheets[si];
        let widths = &self.col_width[si];
        // A text alone in its row, such as a title, runs over the empty
        // cells beside it and does not widen its column.
        let mut per_row: HashMap<u32, u32> = HashMap::new();
        for (&(r, _), cell) in &sheet.cells {
            if !matches!(cell.content, Content::Blank) {
                *per_row.entry(r).or_insert(0) += 1;
            }
        }
        for (&(r, c), cell) in &sheet.cells {
            if matches!(widths.get(&c), Some(Width::Chars(_))) || wide.contains(&(r, c)) {
                continue;
            }
            if per_row.get(&r) == Some(&1)
                && matches!(cell.content, Content::Text(_) | Content::Rich(_))
                && self.styles[cell.style as usize].wrap != Some(true)
            {
                continue;
            }
            let style = &self.styles[cell.style as usize];
            let shown = display_text(&cell.content, style, &self.fmt);
            if shown.is_empty() {
                continue;
            }
            let scale = style.size.map_or(1.0, |p| p.0 / base_size)
                * if style.is_bold() { 1.07 } else { 1.0 };
            let mut w = match style.rotate {
                Some(Rotation::Degrees(d)) if d != 0 => 3.0,
                Some(Rotation::Stacked) => 3.0,
                _ => shown.lines().map(text_width).fold(0.0, f64::max) * scale,
            };
            if style.wrap == Some(true) {
                w = w.min(40.0);
            }
            let moved = f64::from(style.indent.unwrap_or(0)) * 1.2;
            let right = style.align.and_then(|a| a.h) == Some(crate::style::HAlign::Right);
            w += match (filters.contains(&(r, c)), right) {
                // Moved in from the right, the text leaves room for the button.
                (true, true) => moved.max(2.6),
                (true, false) => moved + 2.6,
                _ => moved,
            };
            let e = need.entry(c).or_insert(0.0);
            *e = e.max(w);
        }
        let mut out: Vec<(u32, f64)> = Vec::new();
        for (&c, w) in widths {
            if let Width::Chars(n) = w {
                out.push((c, *n));
            }
        }
        for (c, w) in need {
            // A little room at both edges.
            let fitted = (w + 1.8).clamp(4.0, MAX_AUTO_WIDTH);
            // Columns narrower than Excel's default stay at the default
            // unless a fit was asked for.
            let asked = matches!(widths.get(&c), Some(Width::Auto));
            if asked || fitted > 8.43 {
                out.push((c, (fitted * 100.0).round() / 100.0));
            }
        }
        for (c, w) in out {
            self.sheets[si]
                .columns
                .entry(c)
                .or_insert_with(|| PlanColumn {
                    style: 0,
                    ..PlanColumn::default()
                })
                .width = Some(w);
        }
    }

    fn base_size(&self) -> f64 {
        self.named
            .get("default")
            .and_then(|p| p.size)
            .map_or(11.0, |p| p.0)
    }
}

/// Orders two values as sorting does: numbers, texts, false and true, errors.
/// The order of the labels of pivot tables and slicers.
pub(crate) fn label_order(a: &Value, b: &Value) -> std::cmp::Ordering {
    let empty = |v: &Value| matches!(v, Value::Empty);
    empty(a).cmp(&empty(b)).then_with(|| sort_cmp(a, b))
}

fn sort_cmp(a: &Value, b: &Value) -> std::cmp::Ordering {
    let rank = |v: &Value| match v {
        Value::Num(_) => 0,
        Value::Text(_) => 1,
        Value::Bool(_) => 2,
        _ => 3,
    };
    match (a, b) {
        (Value::Num(x), Value::Num(y)) => x.total_cmp(y),
        (Value::Text(x), Value::Text(y)) => crate::formula::value::text_cmp(x, y),
        (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
        _ => rank(a).cmp(&rank(b)),
    }
}

/// The text a cell shows.
pub fn display_text(content: &Content, style: &StyleProps, fmt: &FormatContext) -> String {
    let value = match content {
        Content::Blank => return String::new(),
        Content::Number(n) => Value::Num(*n),
        Content::Text(s) => return s.clone(),
        Content::Bool(b) => Value::Bool(*b),
        Content::Error(k) => return k.as_str().to_owned(),
        Content::Rich(runs) => return runs.iter().map(|r| r.text.as_str()).collect(),
        Content::Formula(f) => match &f.result {
            Some(v) => v.clone(),
            None => return String::new(),
        },
        Content::Spilled(v) => v.clone(),
    };
    let code = style.format.as_deref().unwrap_or("General");
    value_text(&value, code, &fmt.locale, false)
}

/// The text a cell with a value and a number format shows.
pub fn value_text(value: &Value, code: &str, locale: &numfmt::Locale, from_1904: bool) -> String {
    match numfmt::format_value(code, value, locale, from_1904) {
        Some(s) => s,
        None => match value {
            Value::Num(n) => crate::formula::value::general(*n),
            Value::Text(s) => s.to_string(),
            Value::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_owned(),
            Value::Err(k) => k.as_str().to_owned(),
            _ => String::new(),
        },
    }
}

/// The width of a text in digits of the default font, roughly.
pub fn text_width(s: &str) -> f64 {
    s.chars()
        .map(|c| match c {
            'i' | 'j' | 'l' | 'I' | '.' | ',' | ':' | ';' | '\'' | '|' | '!' => 0.5,
            'f' | 't' | 'r' | ' ' | '(' | ')' | '[' | ']' | '-' | '/' | '"' => 0.65,
            'm' | 'w' | 'M' | 'W' | '@' | '%' => 1.5,
            'A'..='Z' => 1.2,
            '0'..='9' | 'a'..='z' => 1.0,
            '\u{1100}'..='\u{11FF}'
            | '\u{2E80}'..='\u{9FFF}'
            | '\u{AC00}'..='\u{D7AF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{FF00}'..='\u{FF60}'
            | '\u{1F300}'..='\u{1FAFF}' => 2.0,
            '\u{300}'..='\u{36F}' | '\u{200B}'..='\u{200F}' => 0.0,
            _ => 1.1,
        })
        .sum()
}

/// The places at which a chain of needs comes back to itself, each circle
/// once.
fn circles(needs: &[Vec<usize>]) -> Vec<usize> {
    let mut out = Vec::new();
    // 0: not seen, 1: on the way, 2: done, 3: on the way and told.
    let mut state = vec![0u8; needs.len()];
    for start in 0..needs.len() {
        if state[start] != 0 {
            continue;
        }
        state[start] = 1;
        let mut way = vec![(start, 0)];
        while let Some((at, next)) = way.last_mut() {
            let (here, step) = (*at, *next);
            *next += 1;
            match needs[here].get(step) {
                Some(&to) if state[to] == 0 => {
                    state[to] = 1;
                    way.push((to, 0));
                }
                Some(&to) if state[to] == 1 => {
                    state[to] = 3;
                    out.push(to);
                }
                Some(_) => {}
                None => {
                    state[here] = 2;
                    way.pop();
                }
            }
        }
    }
    out
}

pub(crate) fn ellipsis(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_owned()
    } else {
        let mut out: String = s.chars().take(max).collect();
        out.push('…');
        out
    }
}

pub(crate) fn plain(r: Range) -> String {
    if r.area() == 1 {
        format!("{}{}", col_name(r.c1), r.r1 + 1)
    } else {
        format!(
            "{}{}:{}{}",
            col_name(r.c1),
            r.r1 + 1,
            col_name(r.c2),
            r.r2 + 1
        )
    }
}

/// A formula moved by rows and columns, as when it is filled along a
/// range. `None` if a reference would leave the sheet.
pub fn shift(e: &Expr, rows: i64, cols: i64) -> Option<Expr> {
    let mut out = e.clone();
    let mut ok = true;
    out.walk_mut(&mut |x| {
        if let Expr::Ref(r) = x {
            match r.area.shifted(rows, cols) {
                Some(a) => r.area = a,
                None => ok = false,
            }
        }
    });
    ok.then_some(out)
}

/// Checks the name of a sheet.
pub fn check_sheet_name(name: &str) -> Result<(), (String, Option<String>)> {
    let n = utf16_len(name);
    if n == 0 || n > 31 {
        return Err((
            format!(
                "the name of a sheet has 1 to 31 characters; \"{}\" has {n}",
                ellipsis(name, 40)
            ),
            None,
        ));
    }
    if let Some(bad) = name.chars().find(|c| {
        matches!(c, '/' | '\\' | '?' | '*' | ':' | '[' | ']')
            || !allowed_char(*c)
            || *c == '\n'
            || *c == '\t'
    }) {
        return Err((
            format!("the name of a sheet cannot hold {bad:?}"),
            Some("leave out / \\ ? * : [ ]".into()),
        ));
    }
    if name.starts_with('\'') || name.ends_with('\'') {
        return Err((
            "the name of a sheet cannot start or end with an apostrophe".into(),
            None,
        ));
    }
    if name.eq_ignore_ascii_case("History") {
        return Err((
            "Excel keeps the sheet name \"History\" for itself".into(),
            None,
        ));
    }
    if name.trim().is_empty() {
        return Err(("the name of a sheet cannot be only spaces".into(), None));
    }
    Ok(())
}

/// Checks a defined name or the name of a table.
pub fn check_name(name: &str) -> Result<(), String> {
    let n = utf16_len(name);
    if n == 0 || n > 255 {
        return Err("it has to have 1 to 255 characters".into());
    }
    let mut chars = name.chars();
    let first = chars.next().unwrap_or(' ');
    if !(first.is_alphabetic() || first == '_') {
        return Err("it has to start with a letter or an underscore".into());
    }
    if let Some(bad) = name
        .chars()
        .find(|c| !(c.is_alphanumeric() || *c == '_' || *c == '.'))
    {
        return Err(format!("it cannot hold {bad:?}"));
    }
    if CellRef::parse(name).is_some() || looks_like_r1c1(name) {
        return Err("it reads like a cell".into());
    }
    if matches!(
        name.to_ascii_uppercase().as_str(),
        "R" | "C" | "TRUE" | "FALSE"
    ) {
        return Err("Excel keeps this word for itself".into());
    }
    Ok(())
}

fn looks_like_r1c1(name: &str) -> bool {
    let up = name.to_ascii_uppercase();
    let Some(rest) = up.strip_prefix('R') else {
        return false;
    };
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    let rest = &rest[digits..];
    match rest.strip_prefix('C') {
        Some(tail) => tail.chars().all(|c| c.is_ascii_digit()),
        None => rest.is_empty() && digits > 0,
    }
}

/// The look of a table as Excel names it. The outer `None` means the word
/// is not known; the inner `None` means no look.
pub(crate) fn table_style(s: &str) -> Option<Option<String>> {
    let lower = s.trim().to_ascii_lowercase();
    if lower == "none" {
        return Some(None);
    }
    for (word, name, max) in [
        ("light", "Light", 21u32),
        ("medium", "Medium", 28),
        ("dark", "Dark", 11),
    ] {
        if let Some(n) = lower.strip_prefix(word) {
            let n: u32 = n.trim_start_matches(['-', ' ']).parse().ok()?;
            return (1..=max)
                .contains(&n)
                .then(|| Some(format!("TableStyle{name}{n}")));
        }
    }
    None
}
