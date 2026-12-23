//! The workbook model: what a workbook written in JSON may contain.
//!
//! This is the JSON as it was written, checked for shape only. Where things
//! stand on the sheets, what styles come out and what formulas give is worked
//! out in [`crate::build`].

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::color::Color;
use crate::decode::{Cx, Decode, Defs, OneOrMany, decode_object, suggest};
use crate::style::StyleProps;
use crate::{keyword, object};

/// The version of the format this build reads.
pub const FORMAT_VERSION: u32 = 1;

object! {
    /// Information about the workbook, stored in the file.
    pub struct Info {
        /// The title.
        pub title: Option<String>,
        /// The authors.
        pub author: OneOrMany<String>,
        /// What the workbook is about.
        pub subject: Option<String>,
        /// Keywords.
        pub keywords: OneOrMany<String>,
        /// A comment.
        pub comment: Option<String>,
        /// The company.
        pub company: Option<String>,
        /// The manager.
        pub manager: Option<String>,
        /// The category.
        pub category: Option<String>,
        /// The status, such as "Draft".
        pub status: Option<String>,
        /// The date the workbook was made, as "2026-01-31" or "2026-01-31T12:00:00Z". Without it a fixed date is stored, so that the same input gives the same file.
        pub date: Option<String>,
        /// Further properties by name: texts, numbers, booleans.
        pub custom: BTreeMap<String, Value>,
    }
}

/// A link from a cell.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Link {
    /// Where it leads: an address starting with https://, http:// or mailto:, or a place in the workbook such as "#Budget!A1".
    pub to: String,
    /// The text shown when the pointer rests on the cell.
    pub tip: Option<String>,
}

impl Decode for Link {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::String(s) => Some(Self {
                to: s.clone(),
                tip: None,
            }),
            Value::Object(map) => {
                let mut out = Self::default();
                let mut has_to = false;
                for (k, fv) in map {
                    match k.as_str() {
                        "to" => {
                            if let Some(s) = cx.key(k, |cx| String::decode(fv, cx)) {
                                out.to = s;
                                has_to = true;
                            }
                        }
                        "tip" => out.tip = cx.key(k, |cx| String::decode(fv, cx)),
                        _ => cx.key(k, |cx| {
                            cx.error(
                                format!("unknown property \"{k}\" in a link"),
                                suggest(k, &["to", "tip"]),
                            );
                        }),
                    }
                }
                if !has_to {
                    cx.error("a link needs the property \"to\"", None);
                    return None;
                }
                Some(out)
            }
            _ => {
                cx.expected("a link", v);
                None
            }
        }
    }

    fn schema(_: &mut Defs) -> Value {
        json!({
            "description": "An address such as \"https://example.org\" or \"mailto:a@example.org\", a place in the workbook such as \"#Budget!A1\", or { to, tip }.",
            "anyOf": [
                { "type": "string" },
                { "type": "object", "properties": { "to": { "type": "string" }, "tip": { "type": "string" } }, "required": ["to"] }
            ]
        })
    }
}

object! {
    /// A piece of text with its own font inside a cell.
    pub struct Run {
        /// The text.
        pub text: String,
        /// The font family.
        pub font: Option<String>,
        /// The font size in points.
        pub size: Option<crate::style::Points>,
        /// Whether the text is bold.
        pub bold: Option<bool>,
        /// Whether the text is italic.
        pub italic: Option<bool>,
        /// A line under the text.
        pub underline: Option<crate::style::UnderlineSpec>,
        /// Whether the text is struck through.
        pub strike: Option<bool>,
        /// Text set above or below the line.
        pub script: Option<crate::style::Script>,
        /// The colour of the text.
        pub color: Option<Color>,
    }
    required(text)
}

/// A piece of rich text: a plain text or a run with its own font.
#[derive(Debug, Clone, PartialEq)]
pub struct RunSpec(pub Run);

impl Decode for RunSpec {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::String(s) => Some(Self(Run {
                text: s.clone(),
                ..Run::default()
            })),
            _ => Run::decode(v, cx).map(Self),
        }
    }

    fn schema(defs: &mut Defs) -> Value {
        json!({ "anyOf": [{ "type": "string" }, Run::schema(defs)] })
    }
}

object! {
    /// An answer to a comment.
    pub struct Reply {
        /// What is said.
        pub comment: String,
        /// Who says it. By default the first author of the workbook.
        pub author: Option<String>,
        /// When it was said: "2026-01-31" or "2026-01-31T12:00:00Z". By default the date of the workbook.
        pub date: Option<String>,
        /// People named in the text: "Ada" for "@Ada".
        pub mentions: Vec<String>,
    }
    required(comment)
}

object! {
    /// A comment with all it can say.
    pub struct CommentParts {
        /// What is said.
        pub comment: String,
        /// Who says it. By default the first author of the workbook.
        pub author: Option<String>,
        /// When it was said: "2026-01-31" or "2026-01-31T12:00:00Z". By default the date of the workbook.
        pub date: Option<String>,
        /// People named in the text: "Ada" for "@Ada".
        pub mentions: Vec<String>,
        /// Whether the matter is settled.
        pub resolved: bool,
        /// Answers, in their order.
        pub replies: Vec<Reply>,
    }
    required(comment)
}

/// A comment on a cell: a text, or an object that also says who wrote it,
/// when, and what was answered.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Comment(pub CommentParts);

impl Decode for Comment {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::String(s) => Some(Self(CommentParts {
                comment: s.clone(),
                ..CommentParts::default()
            })),
            Value::Object(_) => CommentParts::decode(v, cx).map(Self),
            _ => {
                cx.expected("a text, or an object with \"comment\"", v);
                None
            }
        }
    }

    fn schema(defs: &mut Defs) -> Value {
        json!({ "anyOf": [{ "type": "string" }, CommentParts::schema(defs)] })
    }
}

object! {
    /// A cell written as an object. It has at most one content: a value, a
    /// formula, a date, a time, a duration, an error or rich text.
    pub struct Cell {
        /// The value: a text, a number or true or false. A text that starts with = stays text.
        pub value: Option<Value>,
        /// A formula as in Excel in English, such as "=SUM(B2:B9)". Arguments are separated by commas and numbers use a point. The leading = may be left out.
        pub formula: Option<String>,
        /// A date as "2026-01-31".
        pub date: Option<String>,
        /// A time of day as "14:30" or "14:30:15".
        pub time: Option<String>,
        /// A date with a time as "2026-01-31T14:30".
        pub datetime: Option<String>,
        /// A length of time as "1:30" (hours and minutes), "36:00:00", "90m", "1.5h" or "PT1H30M".
        pub duration: Option<String>,
        /// An error value such as "#N/A".
        pub error: Option<String>,
        /// Text in pieces with their own fonts.
        pub rich: Option<Vec<RunSpec>>,
        /// A link that opens when the cell is clicked.
        pub link: Option<Link>,
        /// A note attached to the cell.
        pub note: Option<String>,
        /// A comment people can answer, as a text or an object. A cell has a note or a comment.
        pub comment: Option<Comment>,
        /// A named style, or several; later ones win.
        pub style: OneOrMany<String>,
        /// How many columns the cell spans; the cells are merged.
        pub colspan: u32 = 1,
        /// How many rows the cell spans; the cells are merged.
        pub rowspan: u32 = 1,
    }
    flatten(props: StyleProps)
}

/// A cell: nothing, a plain value, or an object.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum CellSpec {
    /// No content and no style: the cell is left alone.
    #[default]
    Empty,
    /// A plain value.
    Value(Value),
    /// An object.
    Full(Box<Cell>),
}

impl Decode for CellSpec {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::Null => Some(Self::Empty),
            Value::String(_) | Value::Bool(_) => Some(Self::Value(v.clone())),
            Value::Number(n) => {
                if n.as_f64().is_some_and(f64::is_finite) {
                    Some(Self::Value(v.clone()))
                } else {
                    cx.expected("a number a cell can hold", v);
                    None
                }
            }
            Value::Object(_) => decode_object::<Cell>(v, cx).map(|c| Self::Full(Box::new(c))),
            Value::Array(_) => {
                cx.error(
                    "a cell cannot be an array",
                    Some("a row is an array of cells; a cell is a value or an object".into()),
                );
                None
            }
        }
    }

    fn schema(defs: &mut Defs) -> Value {
        json!({
            "description": "A cell: null for none, a text, a number, true or false, or an object with a value or a formula and its looks.",
            "anyOf": [{ "type": "null" }, { "type": "string" }, { "type": "number" }, { "type": "boolean" }, Cell::schema(defs)]
        })
    }
}

object! {
    /// A row written as an object.
    pub struct Row {
        /// The cells, from the left.
        pub cells: Vec<CellSpec>,
        /// The height in points.
        pub height: Option<f64>,
        /// Whether the row is hidden.
        pub hidden: bool,
        /// The outline level, from 0 to 7, for grouping.
        pub level: u8,
        /// Whether the group the row belongs to is closed.
        pub collapsed: bool,
        /// A named style for the whole row, or several.
        pub style: OneOrMany<String>,
    }
    flatten(props: StyleProps)
}

/// A row: an array of cells, or an object.
#[derive(Debug, Clone, PartialEq)]
pub struct RowSpec {
    /// The row.
    pub row: Row,
    /// Whether it was written as a plain array of cells.
    pub short: bool,
}

impl Decode for RowSpec {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::Array(_) => Vec::<CellSpec>::decode(v, cx).map(|cells| Self {
                row: Row {
                    cells,
                    ..Row::default()
                },
                short: true,
            }),
            Value::Null => Some(Self {
                row: Row::default(),
                short: true,
            }),
            _ => Row::decode(v, cx).map(|row| Self { row, short: false }),
        }
    }

    fn schema(defs: &mut Defs) -> Value {
        json!({
            "description": "A row: an array of cells, null for an empty row, or an object with cells, height and style.",
            "anyOf": [{ "type": "array", "items": CellSpec::schema(defs) }, { "type": "null" }, Row::schema(defs)]
        })
    }
}

/// The width of a column.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Width {
    /// As wide as the content needs.
    #[default]
    Auto,
    /// In characters of the default font, as Excel counts widths.
    Chars(f64),
}

impl Decode for Width {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::String(s) if s == "auto" => Some(Self::Auto),
            Value::Number(n) => match n.as_f64() {
                Some(w) if (0.0..=255.0).contains(&w) => Some(Self::Chars(w)),
                _ => {
                    cx.error("a column width is from 0 to 255 characters", None);
                    None
                }
            },
            _ => {
                cx.expected("a width in characters, or \"auto\"", v);
                None
            }
        }
    }

    fn schema(_: &mut Defs) -> Value {
        json!({
            "description": "A column width in characters of the default font, from 0 to 255, or \"auto\" to fit the content.",
            "anyOf": [{ "type": "number", "minimum": 0, "maximum": 255 }, { "const": "auto" }]
        })
    }
}

object! {
    /// A column written as an object.
    pub struct Column {
        /// The width in characters, or "auto" to fit the content.
        pub width: Option<Width>,
        /// Whether the column is hidden.
        pub hidden: bool,
        /// The outline level, from 0 to 7, for grouping.
        pub level: u8,
        /// Whether the group the column belongs to is closed.
        pub collapsed: bool,
        /// A named style for the whole column, or several.
        pub style: OneOrMany<String>,
    }
    flatten(props: StyleProps)
}

/// A column: a width, or an object.
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnSpec(pub Column);

impl Decode for ColumnSpec {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::Null => Some(Self(Column::default())),
            Value::Number(_) | Value::String(_) => Width::decode(v, cx).map(|w| {
                Self(Column {
                    width: Some(w),
                    ..Column::default()
                })
            }),
            _ => Column::decode(v, cx).map(Self),
        }
    }

    fn schema(defs: &mut Defs) -> Value {
        json!({ "anyOf": [Width::schema(defs), { "type": "null" }, Column::schema(defs)] })
    }
}

/// The columns of a sheet: a list from the first column on, or an object by
/// column letters such as "A" and "C:E".
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Columns {
    /// Nothing said.
    #[default]
    None,
    /// From the first column on.
    List(Vec<ColumnSpec>),
    /// By letters.
    Map(BTreeMap<String, ColumnSpec>),
}

impl Decode for Columns {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::Array(_) => Vec::<ColumnSpec>::decode(v, cx).map(Self::List),
            Value::Object(_) => BTreeMap::<String, ColumnSpec>::decode(v, cx).map(Self::Map),
            _ => {
                cx.expected("a list of columns, or an object by column letters", v);
                None
            }
        }
    }

    fn schema(defs: &mut Defs) -> Value {
        let c = ColumnSpec::schema(defs);
        json!({
            "description": "The columns: a list from the first column on, or an object by column letters such as \"A\" and \"C:E\".",
            "anyOf": [{ "type": "array", "items": c }, { "type": "object", "additionalProperties": c }]
        })
    }
}

/// Rows and columns that stay in place while the rest scrolls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Freeze {
    /// How many rows at the top stay.
    pub rows: u32,
    /// How many columns at the left stay.
    pub columns: u32,
}

impl Decode for Freeze {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::String(s) => match crate::addr::CellRef::parse(s) {
                Some(c) => Some(Self {
                    rows: c.row,
                    columns: c.col,
                }),
                None => {
                    cx.error(
                        format!("\"{s}\" is not a cell"),
                        Some("name the first cell that scrolls: \"A2\" keeps the first row, \"B2\" the first row and the first column".into()),
                    );
                    None
                }
            },
            Value::Object(map) => {
                let mut out = Self::default();
                for (k, fv) in map {
                    match k.as_str() {
                        "rows" => out.rows = cx.key(k, |cx| u32::decode(fv, cx)).unwrap_or(0),
                        "columns" => out.columns = cx.key(k, |cx| u32::decode(fv, cx)).unwrap_or(0),
                        _ => cx.key(k, |cx| {
                            cx.error(
                                format!("unknown property \"{k}\" here"),
                                suggest(k, &["rows", "columns"]),
                            );
                        }),
                    }
                }
                Some(out)
            }
            _ => {
                cx.expected("a cell such as \"A2\", or { rows, columns }", v);
                None
            }
        }
    }

    fn schema(_: &mut Defs) -> Value {
        json!({
            "description": "What stays in place while the rest scrolls: the first cell that scrolls, such as \"A2\" for a fixed first row, or { rows, columns }.",
            "anyOf": [
                { "type": "string" },
                { "type": "object", "properties": { "rows": { "type": "integer", "minimum": 0 }, "columns": { "type": "integer", "minimum": 0 } } }
            ]
        })
    }
}

keyword! {
    /// What a totals row calculates for a column.
    pub enum TotalFn {
        Sum = "sum",
        Average = "average",
        Count = "count",
        CountNumbers = "count-numbers",
        Min = "min",
        Max = "max",
        StdDev = "stddev",
        Var = "var",
    }
}

impl TotalFn {
    /// The number of the function in `SUBTOTAL`, leaving out hidden rows.
    pub const fn subtotal_code(self) -> u32 {
        match self {
            Self::Average => 101,
            Self::CountNumbers => 102,
            Self::Count => 103,
            Self::Max => 104,
            Self::Min => 105,
            Self::StdDev => 107,
            Self::Sum => 109,
            Self::Var => 110,
        }
    }
}

object! {
    /// A column of a table.
    pub struct TableColumn {
        /// The header of the column. Formulas use it: Sales[Amount].
        pub name: String,
        /// The key of the value in rows written as objects, or in supplied data. By default the name.
        pub field: Option<String>,
        /// A formula for every row of the column, such as "=[@Qty]*[@Price]".
        pub formula: Option<String>,
        /// What the totals row shows: "sum", "average", "count", "count-numbers", "min", "max", "stddev", "var".
        pub total: Option<TotalFn>,
        /// A text in the totals row, such as "Total".
        pub total_label: Option<String>,
        /// A formula of your own in the totals row.
        pub total_formula: Option<String>,
        /// The width of the column in characters, or "auto".
        pub width: Option<Width>,
        /// A named style for the cells of the column, or several.
        pub style: OneOrMany<String>,
        /// A named style for the header cell, or several.
        pub header_style: OneOrMany<String>,
    }
    flatten(props: StyleProps)
    required(name)
}

/// A column of a table: its name, or an object.
#[derive(Debug, Clone, PartialEq)]
pub struct TableColumnSpec(pub TableColumn);

impl Decode for TableColumnSpec {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::String(s) => Some(Self(TableColumn {
                name: s.clone(),
                ..TableColumn::default()
            })),
            _ => TableColumn::decode(v, cx).map(Self),
        }
    }

    fn schema(defs: &mut Defs) -> Value {
        json!({ "anyOf": [{ "type": "string" }, TableColumn::schema(defs)] })
    }
}

/// A row of a table: cells in the order of the columns, or an object by
/// column name.
#[derive(Debug, Clone, PartialEq)]
pub enum TableRow {
    /// In the order of the columns.
    List(Vec<CellSpec>),
    /// By the name of the column, or by its field.
    Map(BTreeMap<String, CellSpec>),
}

impl Decode for TableRow {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::Array(_) => Vec::<CellSpec>::decode(v, cx).map(Self::List),
            Value::Object(_) => BTreeMap::<String, CellSpec>::decode(v, cx).map(Self::Map),
            _ => {
                cx.expected("a row: an array of cells, or an object by column name", v);
                None
            }
        }
    }

    fn schema(defs: &mut Defs) -> Value {
        let c = CellSpec::schema(defs);
        json!({
            "description": "A row of a table: cells in the order of the columns, or an object by column name.",
            "anyOf": [{ "type": "array", "items": c }, { "type": "object", "additionalProperties": c }]
        })
    }
}

object! {
    /// One step of sorting a table.
    pub struct SortKey {
        /// The name of the column.
        pub column: String,
        /// Whether the largest values come first.
        pub descending: bool,
    }
    required(column)
}

/// A step of sorting: the name of a column, or an object.
#[derive(Debug, Clone, PartialEq)]
pub struct SortSpec(pub SortKey);

impl Decode for SortSpec {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::String(s) => Some(Self(SortKey {
                column: s.clone(),
                descending: false,
            })),
            _ => SortKey::decode(v, cx).map(Self),
        }
    }

    fn schema(defs: &mut Defs) -> Value {
        json!({ "anyOf": [{ "type": "string" }, SortKey::schema(defs)] })
    }
}

/// The filter of a table: buttons or none, or what is let through by column.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum TableFilter {
    /// No buttons.
    Off,
    /// Buttons; everything is shown.
    #[default]
    Open,
    /// Buttons, and only some rows are shown.
    Columns(BTreeMap<String, FilterColumn>),
}

impl Decode for TableFilter {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::Bool(true) => Some(Self::Open),
            Value::Bool(false) => Some(Self::Off),
            Value::Object(_) => BTreeMap::<String, FilterColumn>::decode(v, cx).map(Self::Columns),
            _ => {
                cx.expected("true, false, or an object with conditions by column", v);
                None
            }
        }
    }

    fn schema(defs: &mut Defs) -> Value {
        let c = FilterColumn::schema(defs);
        json!({ "anyOf": [{ "type": "boolean" }, { "type": "object", "additionalProperties": c }] })
    }
}

object! {
    /// A table: a header, rows of data and, if wanted, totals. Excel shows
    /// it with filters and stripes, and formulas can name its columns.
    pub struct Table {
        /// The name, used in formulas: Sales[Amount]. Letters, digits and underscores; it starts with a letter. By default Table1, Table2 and so on.
        pub name: Option<String>,
        /// The top left cell. By default below what the sheet already holds.
        pub at: Option<String>,
        /// The columns.
        pub columns: Vec<TableColumnSpec>,
        /// The rows of data.
        pub rows: Vec<TableRow>,
        /// The name of supplied data to take the rows from, instead of "rows".
        pub from: Option<String>,
        /// Whether a totals row is shown. By default it is when a column has a total.
        pub totals: Option<bool>,
        /// Whether the header row is shown.
        pub header: bool = true,
        /// The look: "light1" to "light21", "medium1" to "medium28", "dark1" to "dark11", or "none".
        pub style: Option<String>,
        /// Whether rows are striped.
        pub banded_rows: bool = true,
        /// Whether columns are striped.
        pub banded_columns: bool,
        /// Whether the first column stands out.
        pub first_column: bool,
        /// Whether the last column stands out.
        pub last_column: bool,
        /// Whether the header has filter buttons: true, false, or what is shown by column, such as { "Region": { "only": ["East"] } }.
        pub filter: TableFilter,
        /// The columns the rows are sorted by, the most important first: a name, or { column, descending }.
        pub sort: OneOrMany<SortSpec>,
    }
    required(columns)
}

keyword! {
    /// The kind of a chart.
    pub enum ChartKind {
        Column = "column",
        Bar = "bar",
        Line = "line",
        Area = "area",
        Pie = "pie",
        Doughnut = "doughnut",
        Scatter = "scatter",
        Bubble = "bubble",
        Radar = "radar",
        Stock = "stock",
        Waterfall = "waterfall",
        Treemap = "treemap",
        Sunburst = "sunburst",
        Histogram = "histogram",
        Pareto = "pareto",
        BoxPlot = "box-plot",
        Funnel = "funnel",
    }
}

keyword! {
    /// How the quarters of a box plot are counted: as QUARTILE.EXC or QUARTILE.INC do.
    pub enum Quartiles { Exclusive = "exclusive", Inclusive = "inclusive" }
}

keyword! {
    /// Where a treemap names the parts of the first level.
    pub enum Headings { Banner = "banner", Overlapping = "overlapping", None = "none" }
}

/// How the series of a chart are put on top of each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Stacking {
    /// Side by side.
    #[default]
    None,
    /// On top of each other.
    Stacked,
    /// On top of each other, as shares of a hundred per cent.
    Percent,
}

impl Decode for Stacking {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::Bool(true) => Some(Self::Stacked),
            Value::Bool(false) | Value::Null => Some(Self::None),
            Value::String(s) if s == "percent" => Some(Self::Percent),
            Value::String(s) if s == "stacked" => Some(Self::Stacked),
            Value::String(s) if s == "none" => Some(Self::None),
            _ => {
                cx.expected("true, false or \"percent\"", v);
                None
            }
        }
    }

    fn schema(_: &mut Defs) -> Value {
        json!({
            "description": "Whether series are stacked: true, false, or \"percent\" for shares of a hundred per cent.",
            "anyOf": [{ "type": "boolean" }, { "enum": ["percent", "stacked", "none"] }]
        })
    }
}

keyword! {
    /// Where the legend of a chart stands.
    pub enum LegendPosition {
        Right = "right",
        Left = "left",
        Top = "top",
        Bottom = "bottom",
        TopRight = "top-right",
        None = "none",
    }
}

/// The legend of a chart: a position, or `false` for none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Legend(pub LegendPosition);

impl Decode for Legend {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::Bool(false) | Value::Null => Some(Self(LegendPosition::None)),
            Value::Bool(true) => Some(Self(LegendPosition::Right)),
            _ => LegendPosition::decode(v, cx).map(Self),
        }
    }

    fn schema(defs: &mut Defs) -> Value {
        json!({ "anyOf": [{ "type": "boolean" }, LegendPosition::schema(defs)] })
    }
}

object! {
    /// An axis of a chart.
    pub struct Axis {
        /// The title of the axis.
        pub title: Option<String>,
        /// The smallest value shown.
        pub min: Option<f64>,
        /// The largest value shown.
        pub max: Option<f64>,
        /// The distance between the labelled steps.
        pub step: Option<f64>,
        /// The number format of the labels: a name or a format code.
        pub format: Option<String>,
        /// Whether lines run across the chart at the labelled steps.
        pub gridlines: Option<bool>,
        /// Whether the axis runs the other way.
        pub reverse: bool,
        /// Whether the axis is logarithmic.
        pub log: bool,
        /// Whether the axis is hidden.
        pub hidden: bool,
    }
}

keyword! {
    /// The line that follows the trend of a series.
    pub enum TrendKind {
        Linear = "linear",
        Exponential = "exponential",
        Logarithmic = "logarithmic",
        Polynomial = "polynomial",
        Power = "power",
        MovingAverage = "moving-average",
    }
}

object! {
    /// A trend line of a series.
    pub struct Trendline {
        /// The kind of line.
        pub kind: TrendKind,
        /// The order of a polynomial, from 2 to 6.
        pub order: Option<u8>,
        /// The number of points a moving average takes.
        pub period: Option<u32>,
        /// The name in the legend.
        pub name: Option<String>,
        /// Whether the equation is shown.
        pub equation: bool,
        /// Whether R squared is shown.
        pub r_squared: bool,
        /// The colour of the line.
        pub color: Option<Color>,
    }
}

keyword! {
    /// Which axis a series belongs to.
    pub enum AxisSide { Primary = "primary", Secondary = "secondary" }
}

/// The labels at the points of a series: `true`, or what they show.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Labels {
    /// Whether the value is shown.
    pub value: bool,
    /// Whether the category is shown.
    pub category: bool,
    /// Whether the name of the series is shown.
    pub series: bool,
    /// Whether the share is shown, in pie and doughnut charts.
    pub percent: bool,
    /// Whether the size is shown, in bubble charts.
    pub size: bool,
    /// The number format.
    pub format: Option<String>,
    /// Where the label stands: "center", "inside-end", "outside-end", "inside-base", "above", "below", "left", "right", "best-fit".
    pub position: Option<String>,
}

impl Decode for Labels {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::Bool(b) => Some(Self {
                value: *b,
                ..Self::default()
            }),
            Value::String(s) => {
                let mut out = Self::default();
                for word in s.split([' ', ',', '+']).filter(|w| !w.is_empty()) {
                    match word {
                        "value" => out.value = true,
                        "category" => out.category = true,
                        "series" => out.series = true,
                        "percent" => out.percent = true,
                        "size" => out.size = true,
                        _ => {
                            cx.error(
                                format!("\"{word}\" is not a part of a label"),
                                suggest(word, &["value", "category", "series", "percent", "size"]),
                            );
                            return None;
                        }
                    }
                }
                Some(out)
            }
            Value::Object(map) => {
                let mut out = Self::default();
                for (k, fv) in map {
                    cx.key(k, |cx| match k.as_str() {
                        "value" => out.value = bool::decode(fv, cx).unwrap_or(false),
                        "category" => out.category = bool::decode(fv, cx).unwrap_or(false),
                        "series" => out.series = bool::decode(fv, cx).unwrap_or(false),
                        "percent" => out.percent = bool::decode(fv, cx).unwrap_or(false),
                        "size" => out.size = bool::decode(fv, cx).unwrap_or(false),
                        "format" => out.format = String::decode(fv, cx),
                        "position" => out.position = String::decode(fv, cx),
                        _ => cx.error(
                            format!("unknown property \"{k}\" in labels"),
                            suggest(
                                k,
                                &[
                                    "value", "category", "series", "percent", "size", "format",
                                    "position",
                                ],
                            ),
                        ),
                    });
                }
                // Who says only how the labels look wants to see the values.
                let said = ["value", "category", "series", "percent", "size"];
                if !map.is_empty() && !map.keys().any(|k| said.contains(&k.as_str())) {
                    out.value = true;
                }
                Some(out)
            }
            _ => {
                cx.expected("true, a text such as \"value percent\", or an object", v);
                None
            }
        }
    }

    fn schema(_: &mut Defs) -> Value {
        json!({
            "description": "true for the values, a text of \"value\", \"category\", \"series\", \"percent\" and \"size\", or an object with these, \"format\" and \"position\".",
            "anyOf": [{ "type": "boolean" }, { "type": "string" }, { "type": "object" }]
        })
    }
}

object! {
    /// One series of a chart: a row of values, with its name and categories.
    pub struct Series {
        /// The name in the legend: a text, or a cell such as "=Budget!B1".
        pub name: Option<String>,
        /// The cells with the values, such as "B2:B13", "Budget!B2:B13" or "Sales[Amount]".
        pub values: String,
        /// The cells with the categories, or the x values of a scatter or bubble chart.
        pub categories: Option<String>,
        /// The cells with the sizes of the bubbles of a bubble chart.
        pub sizes: Option<String>,
        /// "column", "line" or "area" in a combined chart.
        pub kind: Option<ChartKind>,
        /// The axis the series belongs to: "primary" or "secondary".
        pub axis: AxisSide,
        /// The colour.
        pub color: Option<Color>,
        /// The width of the line in points.
        pub line_width: Option<f64>,
        /// Whether a line is smoothed.
        pub smooth: Option<bool>,
        /// Whether the points of a line are marked.
        pub markers: Option<bool>,
        /// Labels at the points.
        pub labels: Option<Labels>,
        /// A line that follows the trend.
        pub trendline: Option<Trendline>,
    }
    required(values)
}

object! {
    /// A chart.
    pub struct Chart {
        /// What it draws.
        pub kind: ChartKind,
        /// The cell its top left corner stands in. By default beside the content.
        pub at: Option<String>,
        /// The width in pixels.
        pub width: f64 = 480.0,
        /// The height in pixels.
        pub height: f64 = 288.0,
        /// The title.
        pub title: Option<String>,
        /// The series, unless "data" names them.
        pub series: Vec<Series>,
        /// Cells with the categories in the first column and the names of the series in the first row, such as "A1:C13" or "Sales[#All]".
        pub data: Option<String>,
        /// Whether series are stacked: true, false or "percent".
        pub stacked: Stacking,
        /// The axis of the categories; of the x values in a scatter or bubble chart.
        pub x_axis: Axis,
        /// The axis of the values.
        pub y_axis: Axis,
        /// The second axis of values, for series with "axis": "secondary".
        pub y2_axis: Axis,
        /// Where the legend stands, or false for none. By default at the right, and none when there is one series.
        pub legend: Option<Legend>,
        /// Labels at the points of all series.
        pub labels: Option<Labels>,
        /// One of the 48 built-in looks of Excel.
        pub style: Option<u8>,
        /// The colours of the series in turn.
        pub colors: Vec<Color>,
        /// The size of the hole of a doughnut, from 10 to 90 per cent.
        pub hole: Option<u8>,
        /// The gap between columns in per cent of their width, 0 to 500.
        pub gap: Option<u16>,
        /// How far columns of a group overlap, -100 to 100 per cent.
        pub overlap: Option<i32>,
        /// Whether lines are smoothed.
        pub smooth: Option<bool>,
        /// Whether the points of lines are marked.
        pub markers: Option<bool>,
        /// The size of bubbles in per cent of the usual one, 1 to 300.
        pub bubble_scale: Option<u16>,
        /// Whether bubbles with a negative size are drawn, unfilled.
        pub negative_bubbles: bool,
        /// Waterfall: the categories that are totals, such as ["Start", "Profit"], or the cells of their values.
        pub totals: OneOrMany<String>,
        /// Waterfall: lines between the columns (true).
        pub connectors: Option<bool>,
        /// Histogram, pareto: the number of ranges, 1 to 100.
        pub bins: Option<u32>,
        /// Histogram, pareto: the width of a range, instead of "bins".
        pub bin_width: Option<f64>,
        /// Histogram, pareto: all values up to this in one range.
        pub underflow: Option<f64>,
        /// Histogram, pareto: all values above this in one range.
        pub overflow: Option<f64>,
        /// Box plot: how quarters are counted (exclusive).
        pub quartiles: Option<Quartiles>,
        /// Box plot: mark the mean (true).
        pub mean: Option<bool>,
        /// Box plot: a line through the means.
        pub mean_line: Option<bool>,
        /// Box plot: show the points inside.
        pub inner_points: Option<bool>,
        /// Box plot: show the points far outside (true).
        pub outliers: Option<bool>,
        /// Treemap: where the first level is named.
        pub headings: Option<Headings>,
        /// A description for people who cannot see the chart.
        pub alt: Option<String>,
    }
    required(kind)
}

keyword! {
    /// How a pivot table sums up a field.
    pub enum PivotFunction {
        Sum = "sum",
        Count = "count",
        Average = "average",
        Max = "max",
        Min = "min",
        Product = "product",
        CountNumbers = "count-numbers",
        StdDev = "stdev",
        StdDevP = "stdevp",
        Var = "var",
        VarP = "varp",
    }
}

keyword! {
    /// What is shown instead of the number itself.
    pub enum PivotShow {
        PercentOfTotal = "percent-of-total",
        PercentOfRow = "percent-of-row",
        PercentOfColumn = "percent-of-column",
        PercentOfParentRow = "percent-of-parent-row",
        PercentOfParentColumn = "percent-of-parent-column",
        PercentOfParent = "percent-of-parent",
        PercentOf = "percent-of",
        Difference = "difference",
        PercentDifference = "percent-difference",
        RunningTotal = "running-total",
        RunningPercent = "running-percent",
        RankSmallest = "rank-smallest",
        RankLargest = "rank-largest",
        Index = "index",
    }
}

keyword! {
    /// The parts of a date by which a pivot table puts days together.
    pub enum PivotUnit { Years = "years", Quarters = "quarters", Months = "months", Days = "days", Hours = "hours", Minutes = "minutes", Seconds = "seconds" }
}

/// How a pivot table puts the values of a field together.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PivotBy {
    /// By a part of their date.
    Unit(PivotUnit),
    /// By steps: so many numbers, or so many days.
    Steps(f64),
}

impl Decode for PivotBy {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::Number(n) => n.as_f64().map(Self::Steps),
            Value::String(_) => PivotUnit::decode(v, cx).map(Self::Unit),
            _ => {
                cx.expected("\"years\", \"months\" and so on, or a number", v);
                None
            }
        }
    }

    fn schema(defs: &mut Defs) -> Value {
        json!({ "anyOf": [PivotUnit::schema(defs), { "type": "number" }] })
    }
}

object! {
    /// A field of a pivot table whose values are put together.
    pub struct PivotField {
        /// The header of the column in the source.
        pub field: String,
        /// How its values are put together: dates by "years", "quarters", "months", "days", "hours", "minutes", "seconds" or by so many days, numbers by steps such as 10.
        pub by: Option<PivotBy>,
        /// Where the groups begin: a number, or { "date": "2026-01-01" }. By default at the lowest value.
        pub from: Option<Value>,
        /// Where the groups end. By default at the highest value.
        pub to: Option<Value>,
    }
    required(field)
}

/// A field of a pivot table: the header alone, or an object.
#[derive(Debug, Clone, PartialEq)]
pub struct PivotFieldSpec(pub PivotField);

impl Decode for PivotFieldSpec {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::String(s) => Some(Self(PivotField {
                field: s.clone(),
                ..PivotField::default()
            })),
            Value::Object(_) => PivotField::decode(v, cx).map(Self),
            _ => {
                cx.expected("the header of a column or an object", v);
                None
            }
        }
    }

    fn schema(defs: &mut Defs) -> Value {
        json!({ "anyOf": [{ "type": "string" }, PivotField::schema(defs)] })
    }
}

keyword! {
    /// How a pivot table lays out its row fields.
    pub enum PivotLayout { Compact = "compact", Outline = "outline", Tabular = "tabular" }
}

object! {
    /// A field a pivot table sums up.
    pub struct PivotValue {
        /// The header of the column in the source.
        pub field: String,
        /// How it is summed up: "sum", "count", "average", "max", "min", "product", "count-numbers", "stdev", "stdevp", "var", "varp".
        pub function: PivotFunction,
        /// The heading shown, instead of one like "Sum of Amount".
        pub name: Option<String>,
        /// The number format, as for a cell.
        pub format: Option<String>,
        /// What is shown instead of the number itself: "percent-of-total", "percent-of-row", "percent-of-column", "percent-of-parent-row", "percent-of-parent-column", "index", or along a field "percent-of-parent", "running-total", "running-percent", "rank-smallest", "rank-largest", "difference", "percent-difference", "percent-of".
        pub show_as: Option<PivotShow>,
        /// For "show_as": the field in "rows" or "columns" along which it is counted. Needed if there are several.
        pub along: Option<String>,
        /// For "difference", "percent-difference" and "percent-of": the label compared with, or "previous" (by default) or "next".
        pub from: Option<Value>,
    }
    required(field)
}

/// A value field: the header alone, or an object.
#[derive(Debug, Clone, PartialEq)]
pub struct PivotValueSpec(pub PivotValue);

impl Decode for PivotValueSpec {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::String(s) => Some(Self(PivotValue {
                field: s.clone(),
                ..PivotValue::default()
            })),
            Value::Object(_) => PivotValue::decode(v, cx).map(Self),
            _ => {
                cx.expected("the header of a column or an object", v);
                None
            }
        }
    }

    fn schema(defs: &mut Defs) -> Value {
        json!({ "anyOf": [{ "type": "string" }, PivotValue::schema(defs)] })
    }
}

object! {
    /// A pivot table: a summary of a table or a range that people can rearrange in Excel.
    pub struct Pivot {
        /// The name, by which slicers call it. By default PivotTable1, PivotTable2 and so on.
        pub name: Option<String>,
        /// The table or the range it sums up, with its header row: "Sales" or "Data!A1:D200".
        pub source: String,
        /// The cell of its top left corner. By default A1.
        pub at: Option<String>,
        /// The fields down the side: headers, or objects such as { "field": "Date", "by": "months" }, which put values together.
        pub rows: Vec<PivotFieldSpec>,
        /// The fields across the top.
        pub columns: Vec<PivotFieldSpec>,
        /// The fields that filter the whole table, shown above it.
        pub filters: Vec<PivotFieldSpec>,
        /// The labels that count, by field, such as { "Region": { "only": ["East"] } } or { "Region": { "when": "top", "value": 5 } }. The field stands in the table or has a slicer.
        pub filter: BTreeMap<String, FilterColumn>,
        /// The fields summed up: headers, or objects with "field", "function", "name" and "format".
        pub values: Vec<PivotValueSpec>,
        /// Fields worked out from others, by name: { "Revenue": "=Qty*Price" }. Each field in the formula stands for its sum in the place, as in Excel; such a field is summed up in "values".
        pub calculated: BTreeMap<String, String>,
        /// The look: "light1" to "light28", "medium1" to "medium28", "dark1" to "dark28", or "none".
        pub style: Option<String>,
        /// How the row fields are laid out: "compact", "outline" or "tabular".
        pub layout: PivotLayout,
        /// Whether each row ends with a total.
        pub row_totals: bool = true,
        /// Whether each column ends with a total.
        pub column_totals: bool = true,
    }
    required(source)
}

object! {
    /// What a filter lets through in one column. Give "only", or "when".
    pub struct FilterColumn {
        /// The values to show: texts as the cells show them, and numbers. null stands for empty cells.
        pub only: Option<Vec<Value>>,
        /// A condition: "=", "<>", ">", ">=", "<", "<=" (with "value"), "between", "not-between" (with "min" and "max"), "contains", "not-contains", "begins-with", "not-begins-with", "ends-with", "not-ends-with" (with a text as "value"), "blank", "not-blank".
        pub when: Option<String>,
        /// The value of the condition: a number, a text, or a date as { "date": "2026-03-01" }.
        pub value: Option<Value>,
        /// The lower bound of "between" and "not-between".
        pub min: Option<Value>,
        /// The upper bound of "between" and "not-between".
        pub max: Option<Value>,
        /// For pivot tables: the heading of a value. The condition is then about that number of each label; also "top" and "bottom", with how many as "value".
        pub by: Option<String>,
    }
}

object! {
    /// A filter on a range, with what it lets through.
    pub struct Filter {
        /// The range with its header row, such as "A1:F200".
        pub range: String,
        /// What is shown, by column: the header of the column or its letter, and the condition.
        pub columns: BTreeMap<String, FilterColumn>,
    }
    required(range)
}

/// A filter: a range, or an object with conditions.
#[derive(Debug, Clone, PartialEq)]
pub struct FilterSpec(pub Filter);

impl Decode for FilterSpec {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::String(s) => Some(Self(Filter {
                range: s.clone(),
                columns: BTreeMap::new(),
            })),
            Value::Object(_) => Filter::decode(v, cx).map(Self),
            _ => {
                cx.expected("a range or an object", v);
                None
            }
        }
    }

    fn schema(defs: &mut Defs) -> Value {
        json!({ "anyOf": [{ "type": "string" }, Filter::schema(defs)] })
    }
}

/// A colour, or `false` for none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paint {
    /// Nothing is drawn.
    None,
    /// This colour.
    Color(Color),
}

impl Decode for Paint {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::Bool(false) => Some(Self::None),
            Value::String(s) if s == "none" => Some(Self::None),
            Value::Bool(true) => {
                cx.expected("a colour or false", v);
                None
            }
            _ => Color::decode(v, cx).map(Self::Color),
        }
    }

    fn schema(defs: &mut Defs) -> Value {
        json!({ "anyOf": [Color::schema(defs), { "const": false }, { "const": "none" }] })
    }
}

object! {
    /// A picture on a sheet: PNG, JPEG, GIF or BMP.
    pub struct Image {
        /// The name of a file handed over by the caller, or a `data:` address with base64 content.
        pub src: String,
        /// The cell its top left corner stands in. By default A1.
        pub at: Option<String>,
        /// The width in pixels. By default the picture's own; with only a height given it follows from that.
        pub width: Option<f64>,
        /// The height in pixels. By default it follows from the width.
        pub height: Option<f64>,
        /// A description for people who cannot see the picture. Give "" for a picture that is only decoration.
        pub alt: Option<String>,
        /// Where a click on the picture leads.
        pub link: Option<Link>,
    }
    required(src)
}

object! {
    /// A box with text that floats above the cells.
    pub struct TextBox {
        /// The text. Lines are parted by "\n".
        pub text: String,
        /// The cell its top left corner stands in. By default A1.
        pub at: Option<String>,
        /// The width in pixels.
        pub width: f64 = 240.0,
        /// The height in pixels.
        pub height: f64 = 96.0,
        /// The font family.
        pub font: Option<String>,
        /// The font size in points.
        pub size: Option<f64>,
        /// Whether the text is bold.
        pub bold: bool,
        /// Whether the text is italic.
        pub italic: bool,
        /// Whether the text is underlined.
        pub underline: bool,
        /// The colour of the text.
        pub color: Option<Color>,
        /// The colour inside the box, or false for a box one can see through. By default white.
        pub fill: Option<Paint>,
        /// The colour of the line around the box, or false for none.
        pub line: Option<Paint>,
        /// The width of the line in points, from 0.25 to 100.
        pub line_width: Option<f64>,
        /// Where the text stands in the box: "left", "center", "right", and "top", "middle", "bottom".
        pub align: Option<crate::style::Align>,
        /// A description for people who cannot see the box.
        pub alt: Option<String>,
    }
    required(text)
}

keyword! {
    /// What the end of a line looks like.
    pub enum LineEnd {
        None = "none",
        Arrow = "arrow",
        Triangle = "triangle",
        Circle = "circle",
        Diamond = "diamond",
    }
}

object! {
    /// A shape that floats above the cells, with or without text inside, or a line.
    pub struct Shape {
        /// The shape: "rect", "rounded", "ellipse", "triangle", "diamond", "arrow_right", "arrow_left", "arrow_up", "arrow_down", "chevron", "pentagon", "star", "hexagon", "cloud", "callout", "heart", "plus", "pill", "line", or a name of DrawingML such as "flowChartDecision".
        pub shape: String = "rect".to_owned(),
        /// The text inside. Lines are parted by "\n".
        pub text: String,
        /// The cell its top left corner stands in, or in which a line starts. By default A1.
        pub at: Option<String>,
        /// Only for a line: the cell at whose top left corner it ends.
        pub to: Option<String>,
        /// The width in pixels, by default 240.
        pub width: Option<f64>,
        /// The height in pixels, by default 96, for a line 0.
        pub height: Option<f64>,
        /// How far the shape is turned around its middle, clockwise in degrees, from -360 to 360. A line has "to" instead.
        pub rotate: Option<f64>,
        /// The font family.
        pub font: Option<String>,
        /// The font size in points.
        pub size: Option<f64>,
        /// Whether the text is bold.
        pub bold: bool,
        /// Whether the text is italic.
        pub italic: bool,
        /// Whether the text is underlined.
        pub underline: bool,
        /// The colour of the text.
        pub color: Option<Color>,
        /// The colour inside. By default one can see through.
        pub fill: Option<Paint>,
        /// The colour of the line around, or of the line itself, or false for none. By default a shape without a fill has a thin line.
        pub line: Option<Paint>,
        /// The width of the line in points, from 0.25 to 100.
        pub line_width: Option<f64>,
        /// How the line is broken: "solid", "dotted", "dashed", "dash-dotted", "long-dashed".
        pub dash: Option<String>,
        /// Only for a line: what its start looks like.
        pub start: LineEnd,
        /// Only for a line: what its end looks like.
        pub end: LineEnd,
        /// Where the text stands in the shape. By default in its middle.
        pub align: Option<crate::style::Align>,
        /// A description for people who cannot see the shape.
        pub alt: Option<String>,
    }
}

/// The title of a slicer.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SlicerTitle {
    /// The name of the column.
    #[default]
    Column,
    /// None is shown.
    None,
    /// This text.
    Text(String),
}

impl Decode for SlicerTitle {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::Bool(true) | Value::Null => Some(Self::Column),
            Value::Bool(false) => Some(Self::None),
            Value::String(s) => Some(Self::Text(s.clone())),
            _ => {
                cx.expected("a text, true or false", v);
                None
            }
        }
    }

    fn schema(_: &mut Defs) -> Value {
        json!({
            "description": "The title: a text, true for the name of the column, or false for none.",
            "anyOf": [{ "type": "string" }, { "type": "boolean" }]
        })
    }
}

object! {
    /// A slicer: buttons that filter a table or pivot tables by one of their columns. Give "table", or "pivot". Excel 2013 and newer show it.
    pub struct Slicer {
        /// The name of a table of the same sheet.
        pub table: Option<String>,
        /// The name of a pivot table of any sheet, or of several with the same source, which it filters together.
        pub pivot: OneOrMany<String>,
        /// The name of the column.
        pub column: String,
        /// The cell its top left corner stands in. By default A1.
        pub at: Option<String>,
        /// The width in pixels.
        pub width: f64 = 192.0,
        /// The height in pixels.
        pub height: f64 = 256.0,
        /// The title: a text, or false for none. By default the name of the column.
        pub title: SlicerTitle,
        /// How many buttons stand side by side.
        pub buttons: f64 = 1.0,
        /// The height of a button in pixels.
        pub button_height: f64 = 25.0,
        /// The look: "light1" to "light6" or "dark1" to "dark6".
        pub style: Option<String>,
        /// A description for people who cannot see it.
        pub alt: Option<String>,
    }
    required(column)
}

keyword! {
    /// The parts of the dates a timeline shows.
    pub enum TimelineLevel { Years = "years", Quarters = "quarters", Months = "months", Days = "days" }
}

object! {
    /// A timeline: a bar of dates that filters pivot tables by a column of dates. What the "filter" of the pivot tables lets through for that column, "between" two dates, is what it shows as chosen. Excel 2013 and newer show it.
    pub struct Timeline {
        /// The name of a pivot table of any sheet, or of several with the same source, which it filters together.
        pub pivot: OneOrMany<String>,
        /// The name of the column of dates.
        pub column: String,
        /// The cell its top left corner stands in. By default A1.
        pub at: Option<String>,
        /// The width in pixels.
        pub width: f64 = 480.0,
        /// The height in pixels.
        pub height: f64 = 144.0,
        /// The title: a text, or false for none. By default the name of the column.
        pub title: SlicerTitle,
        /// What it shows: "years", "quarters", "months" (by default) or "days".
        pub level: Option<TimelineLevel>,
        /// The look: "light1" to "light6" or "dark1" to "dark6".
        pub style: Option<String>,
        /// A description for people who cannot see it.
        pub alt: Option<String>,
    }
    required(pivot, column)
}

/// Whether and how a sheet is hidden.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Hidden {
    /// Shown.
    #[default]
    No,
    /// Hidden; a person can show it again.
    Yes,
    /// Hidden, and not offered in Excel's list of hidden sheets.
    Very,
}

impl Decode for Hidden {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::Bool(true) => Some(Self::Yes),
            Value::Bool(false) | Value::Null => Some(Self::No),
            Value::String(s) if s == "very" => Some(Self::Very),
            _ => {
                cx.expected("true, false or \"very\"", v);
                None
            }
        }
    }

    fn schema(_: &mut Defs) -> Value {
        json!({ "anyOf": [{ "type": "boolean" }, { "const": "very" }] })
    }
}

object! {
    /// A sheet.
    pub struct Sheet {
        /// The name on the tab: up to 31 characters, without / \ ? * : [ ].
        pub name: String,
        /// The cell where "rows" start. By default A1.
        pub at: Option<String>,
        /// The content, row after row. A row is an array of cells. For a list with a header use "tables": they set the header off, stripe the rows and get filters.
        pub rows: Vec<RowSpec>,
        /// Cells by their place, such as "D5". A range such as "D2:D20" puts the same cell in each; a formula is moved along as when it is filled down.
        pub cells: BTreeMap<String, CellSpec>,
        /// The columns: widths, styles, hiding.
        pub columns: Columns,
        /// Row heights in points by row number, such as { "1": 30, "5:9": 18 }.
        pub row_heights: BTreeMap<String, f64>,
        /// Ranges of cells to merge, such as "A1:D1".
        pub merge: Vec<String>,
        /// Tables.
        pub tables: Vec<Table>,
        /// Charts.
        pub charts: Vec<Chart>,
        /// Pictures.
        pub images: Vec<Image>,
        /// Boxes with text that float above the cells.
        pub text_boxes: Vec<TextBox>,
        /// Shapes and lines that float above the cells.
        pub shapes: Vec<Shape>,
        /// Slicers: buttons that filter the tables of this sheet, or pivot tables of any.
        pub slicers: Vec<Slicer>,
        /// Timelines: bars of dates that filter pivot tables of any sheet.
        pub timelines: Vec<Timeline>,
        /// Pivot tables.
        pub pivots: Vec<Pivot>,
        /// Rules for what people may type into cells.
        pub validations: Vec<Validation>,
        /// Looks that depend on the values of cells.
        pub conditional: Vec<Conditional>,
        /// Small charts inside cells.
        pub sparklines: Vec<Sparkline>,
        /// A range with filter buttons in its first row, such as "A1:F200". Tables have their own.
        pub filter: Option<FilterSpec>,
        /// How the sheet is printed.
        pub print: Print,
        /// Whether the sheet is protected: true, or { password, allow }. Cells with "locked": false stay open.
        pub protect: Option<ProtectSpec>,
        /// What stays in place while the rest scrolls, such as "A2".
        pub freeze: Option<Freeze>,
        /// Where the window is split into parts that scroll on their own: the first cell after the split, such as "A20", or { rows, columns }.
        pub split: Option<Freeze>,
        /// The zoom in per cent, from 10 to 400.
        pub zoom: Option<u16>,
        /// Whether the grid lines are shown on screen.
        pub gridlines: Option<bool>,
        /// Whether zeros are shown.
        pub show_zeros: Option<bool>,
        /// The colour of the tab.
        pub tab_color: Option<Color>,
        /// Whether the sheet is hidden: true, false or "very".
        pub hidden: Hidden,
        /// Whether the sheet runs from right to left.
        pub right_to_left: bool,
        /// A named style for every cell of the sheet, or several.
        pub style: OneOrMany<String>,
    }
    flatten(props: StyleProps)
    required(name)
}

/// A defined name: what it stands for, or an object.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Name {
    /// A reference or a formula, such as "Settings!$B$1" or "=0.19".
    pub refers: String,
    /// The sheet the name belongs to; the whole workbook if left out.
    pub sheet: Option<String>,
    /// A comment.
    pub comment: Option<String>,
}

impl Decode for Name {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::String(s) => Some(Self {
                refers: s.clone(),
                ..Self::default()
            }),
            Value::Number(n) => Some(Self {
                refers: n.to_string(),
                ..Self::default()
            }),
            Value::Object(map) => {
                let mut out = Self::default();
                let mut has = false;
                for (k, fv) in map {
                    cx.key(k, |cx| match k.as_str() {
                        "refers" => {
                            if let Some(s) = String::decode(fv, cx) {
                                out.refers = s;
                                has = true;
                            }
                        }
                        "sheet" => out.sheet = String::decode(fv, cx),
                        "comment" => out.comment = String::decode(fv, cx),
                        _ => cx.error(
                            format!("unknown property \"{k}\" in a name"),
                            suggest(k, &["refers", "sheet", "comment"]),
                        ),
                    });
                }
                if !has {
                    cx.error("a name needs the property \"refers\"", None);
                    return None;
                }
                Some(out)
            }
            _ => {
                cx.expected(
                    "a reference, a formula, a number, or { refers, sheet, comment }",
                    v,
                );
                None
            }
        }
    }

    fn schema(_: &mut Defs) -> Value {
        json!({
            "description": "What a name stands for: a reference such as \"Settings!$B$1\", a formula such as \"=0.19\", a number, or { refers, sheet, comment }.",
            "anyOf": [
                { "type": "string" },
                { "type": "number" },
                { "type": "object", "properties": {
                    "refers": { "type": "string" }, "sheet": { "type": "string" }, "comment": { "type": "string" }
                }, "required": ["refers"] }
            ]
        })
    }
}

/// Data handed over with the workbook: rows as arrays under column names,
/// or rows as objects.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DataSet {
    /// The names of the columns.
    pub columns: Vec<String>,
    /// The rows, each in the order of the columns. A row may end early.
    pub rows: Vec<Vec<Value>>,
}

impl Decode for DataSet {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        crate::data::set(v, cx)
    }

    fn schema(_: &mut Defs) -> Value {
        json!({
            "description": "Data for tables: an array of objects with a value per column, or { columns: [names], rows: [[values]] }.",
            "anyOf": [
                { "type": "array", "items": { "type": "object" } },
                { "type": "object", "properties": {
                    "columns": { "type": "array", "items": { "type": "string" } },
                    "rows": { "type": "array", "items": { "type": "array" } }
                } }
            ]
        })
    }
}

object! {
    /// The colours of a theme. Those left out stay as they are in Excel.
    pub struct ThemeColors {
        /// Text.
        pub text: Option<Color>,
        /// The background.
        pub background: Option<Color>,
        /// A second text colour, also used for dark areas.
        pub text2: Option<Color>,
        /// A second background.
        pub background2: Option<Color>,
        /// The main accent colour: the first series of a chart, the usual look of tables.
        pub accent1: Option<Color>,
        /// The second accent colour.
        pub accent2: Option<Color>,
        /// The third accent colour.
        pub accent3: Option<Color>,
        /// The fourth accent colour.
        pub accent4: Option<Color>,
        /// The fifth accent colour.
        pub accent5: Option<Color>,
        /// The sixth accent colour.
        pub accent6: Option<Color>,
        /// Links.
        pub link: Option<Color>,
    }
}

object! {
    /// The fonts of a theme. Fonts are named, not shipped: the computer that shows the workbook has to have them.
    pub struct ThemeFonts {
        /// The font of titles. Cells use it with "font": "heading".
        pub heading: Option<String>,
        /// The font of everything else, also of cells without a font.
        pub body: Option<String>,
    }
}

object! {
    /// The colours and fonts of the workbook as a whole. Charts, tables and everything that names a colour of the theme follow them, also when they are changed in Excel.
    pub struct Theme {
        /// The name shown in Excel.
        pub name: Option<String>,
        /// The colours.
        pub colors: ThemeColors,
        /// The fonts.
        pub fonts: ThemeFonts,
    }
}

object! {
    /// A workbook.
    pub struct Workbook {
        /// The version of the format. Must be 1.
        pub heseb: u32,
        /// Information about the workbook.
        pub info: Info,
        /// The language as a code such as "en" or "de". It decides how the named formats "date" and "currency" come out.
        pub lang: Option<String>,
        /// The region as a code such as "US", "GB" or "CH".
        pub region: Option<String>,
        /// The currency of the named formats "currency" and "accounting": a code such as "EUR" or "USD", or a sign of your own.
        pub currency: Option<String>,
        /// The moment TODAY() and NOW() give, as "2026-01-31" or "2026-01-31T14:30". Without it, formulas that ask for the time are left for Excel to calculate.
        pub now: Option<String>,
        /// The colours and fonts of the workbook as a whole.
        pub theme: Theme,
        /// Styles by name. A style is an object of properties and may extend others with "extends". The style named "default" applies to every cell.
        pub styles: BTreeMap<String, Value>,
        /// Defined names: a name for a cell, a range, a number or a formula.
        pub names: BTreeMap<String, Name>,
        /// Data by name, for tables that take their rows "from" it.
        pub data: BTreeMap<String, DataSet>,
        /// The sheets.
        pub sheets: Vec<Sheet>,
        /// The name of the sheet shown when the workbook is opened. By default the first.
        pub active: Option<String>,
    }
    required(heseb, sheets)
}

/// A short text shown with a cell: a text, or a title and a text.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Message {
    /// The title.
    pub title: String,
    /// The text.
    pub text: String,
}

impl Decode for Message {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::String(s) => Some(Self {
                title: String::new(),
                text: s.clone(),
            }),
            Value::Object(map) => {
                let mut out = Self::default();
                for (k, fv) in map {
                    cx.key(k, |cx| match k.as_str() {
                        "title" => out.title = String::decode(fv, cx).unwrap_or_default(),
                        "text" => out.text = String::decode(fv, cx).unwrap_or_default(),
                        _ => cx.error(
                            format!("unknown property \"{k}\" in a message"),
                            suggest(k, &["title", "text"]),
                        ),
                    });
                }
                Some(out)
            }
            _ => {
                cx.expected("a text, or { title, text }", v);
                None
            }
        }
    }

    fn schema(_: &mut Defs) -> Value {
        json!({
            "description": "A message: a text, or { title, text }.",
            "anyOf": [
                { "type": "string" },
                { "type": "object", "properties": { "title": { "type": "string" }, "text": { "type": "string" } } }
            ]
        })
    }
}

keyword! {
    /// What a cell may hold.
    pub enum Allow {
        Any = "any",
        List = "list",
        Whole = "whole",
        Decimal = "decimal",
        Date = "date",
        Time = "time",
        TextLength = "text-length",
        Custom = "custom",
    }
}

keyword! {
    /// What happens when a value is not allowed.
    pub enum ErrorStyle { Stop = "stop", Warning = "warning", Information = "information" }
}

object! {
    /// A rule for what people may type into cells.
    pub struct Validation {
        /// The cells, such as "B2:B20"; several ranges as a list.
        pub range: OneOrMany<String>,
        /// What is allowed: "list", "whole" (whole numbers), "decimal", "date", "time", "text-length", "custom" or "any".
        pub allow: Allow,
        /// The entries of a list.
        pub values: Vec<Value>,
        /// The cells that hold the entries of a list, such as "Lists!A1:A9", or a name.
        pub source: Option<String>,
        /// The smallest value allowed: a number, a date, a time, or a formula starting with =.
        pub min: Option<Value>,
        /// The largest value allowed.
        pub max: Option<Value>,
        /// The one value allowed.
        pub equal: Option<Value>,
        /// The one value not allowed.
        pub not_equal: Option<Value>,
        /// Values must be greater than this.
        pub greater: Option<Value>,
        /// Values must be less than this.
        pub less: Option<Value>,
        /// Two values; what lies between them is not allowed.
        pub outside: Vec<Value>,
        /// For "custom": a formula that is true for allowed values, written for the first cell of the range.
        pub formula: Option<String>,
        /// Whether empty cells are allowed.
        pub blank: bool = true,
        /// Whether a list shows its arrow in the cell.
        pub dropdown: bool = true,
        /// A message shown when the cell is selected.
        pub prompt: Option<Message>,
        /// A message shown when a value is not allowed.
        pub error: Option<Message>,
        /// How strict the rule is: "stop", "warning" or "information".
        pub error_style: ErrorStyle,
    }
    required(range, allow)
}

keyword! {
    /// The condition of a conditional format.
    pub enum When {
        Equal = "=",
        NotEqual = "<>",
        Greater = ">",
        GreaterEqual = ">=",
        Less = "<",
        LessEqual = "<=",
        Between = "between",
        NotBetween = "not-between",
        Blank = "blank",
        NotBlank = "not-blank",
        Error = "error",
        NotError = "not-error",
        Duplicate = "duplicate",
        Unique = "unique",
        Top = "top",
        Bottom = "bottom",
        AboveAverage = "above-average",
        BelowAverage = "below-average",
        Contains = "contains",
        NotContains = "not-contains",
        BeginsWith = "begins-with",
        EndsWith = "ends-with",
        Yesterday = "yesterday",
        Today = "today",
        Tomorrow = "tomorrow",
        Last7Days = "last-7-days",
        LastWeek = "last-week",
        ThisWeek = "this-week",
        NextWeek = "next-week",
        LastMonth = "last-month",
        ThisMonth = "this-month",
        NextMonth = "next-month",
    }
}

object! {
    /// Bars in cells whose lengths show the values.
    pub struct DataBar {
        /// The colour of the bars.
        pub color: Option<Color>,
        /// The colour of bars for negative values.
        pub negative: Option<Color>,
        /// Whether the bars have one colour instead of fading out.
        pub solid: bool,
        /// Whether only the bars show, without the numbers.
        pub only: bool,
    }
}

/// Data bars: `true`, a colour, or an object.
#[derive(Debug, Clone, PartialEq)]
pub struct DataBarSpec(pub DataBar);

impl Decode for DataBarSpec {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::Bool(true) => Some(Self(DataBar::default())),
            Value::String(_) => Color::decode(v, cx).map(|c| {
                Self(DataBar {
                    color: Some(c),
                    ..DataBar::default()
                })
            }),
            _ => DataBar::decode(v, cx).map(Self),
        }
    }

    fn schema(defs: &mut Defs) -> Value {
        json!({ "anyOf": [{ "const": true }, Color::schema(defs), DataBar::schema(defs)] })
    }
}

object! {
    /// A look that cells take on when a condition holds, or that shows
    /// their values as colours, bars or icons.
    pub struct Conditional {
        /// The cells, such as "B2:B20"; several ranges as a list.
        pub range: OneOrMany<String>,
        /// The condition: "=", "<>", ">", ">=", "<", "<=", "between", "not-between", "blank", "not-blank", "error", "not-error", "duplicate", "unique", "top", "bottom", "above-average", "below-average", "contains", "not-contains", "begins-with", "ends-with", or a time such as "today", "last-7-days", "this-month".
        pub when: Option<When>,
        /// The value compared with: a number, a text, a date, or a formula starting with =.
        pub value: Option<Value>,
        /// The lower value of "between".
        pub min: Option<Value>,
        /// The upper value of "between".
        pub max: Option<Value>,
        /// How many cells "top" and "bottom" pick. By default 10.
        pub count: Option<u16>,
        /// Whether "count" is a share in per cent.
        pub percent: bool,
        /// A formula that is true where the look applies, written for the first cell of the range.
        pub formula: Option<String>,
        /// Two or three colours for the lowest, the middle and the highest values.
        pub scale: Vec<Color>,
        /// Bars in the cells: true, a colour, or { color, negative, solid, only }.
        pub bar: Option<DataBarSpec>,
        /// Icons by value: "3-arrows", "3-arrows-gray", "3-flags", "3-traffic-lights", "3-traffic-lights-rim", "3-signs", "3-symbols-circled", "3-symbols", "3-stars", "3-triangles", "4-arrows", "4-arrows-gray", "4-red-to-black", "4-ratings", "4-traffic-lights", "5-arrows", "5-arrows-gray", "5-ratings", "5-quarters", "5-boxes".
        pub icons: Option<String>,
        /// Whether the icons run the other way.
        pub reverse: bool,
        /// Whether only the icons show, without the numbers.
        pub icons_only: bool,
        /// A named style for the cells where the condition holds, or several.
        pub style: OneOrMany<String>,
    }
    flatten(props: StyleProps)
    required(range)
}

keyword! {
    /// The kind of a sparkline.
    pub enum SparkKind { Line = "line", Column = "column", WinLoss = "win-loss" }
}

object! {
    /// Small charts inside cells.
    pub struct Sparkline {
        /// The cell that shows it, or a range of cells for one sparkline each.
        pub at: String,
        /// The cells with the values. For a range of sparklines, a block with one row or one column for each.
        pub data: String,
        /// The kind: "line", "column" or "win-loss".
        pub kind: SparkKind,
        /// The colour.
        pub color: Option<Color>,
        /// The width of the line in points.
        pub line_width: Option<f64>,
        /// Whether every point is marked.
        pub markers: bool,
        /// Whether the highest point is marked.
        pub high: bool,
        /// Whether the lowest point is marked.
        pub low: bool,
        /// Whether the first point is marked.
        pub first: bool,
        /// Whether the last point is marked.
        pub last: bool,
        /// Whether negative points are marked.
        pub negative: bool,
        /// Whether the axis is shown.
        pub axis: bool,
        /// Whether all sparklines of the range share one scale.
        pub same_scale: bool,
    }
    required(at, data)
}

keyword! {
    /// The way the paper is turned.
    pub enum Orientation { Portrait = "portrait", Landscape = "landscape" }
}

object! {
    /// The edges of a printed page, in centimetres.
    pub struct Margins {
        /// At the left.
        pub left: Option<f64>,
        /// At the right.
        pub right: Option<f64>,
        /// At the top.
        pub top: Option<f64>,
        /// At the bottom.
        pub bottom: Option<f64>,
        /// From the edge of the paper to the header.
        pub header: Option<f64>,
        /// From the edge of the paper to the footer.
        pub footer: Option<f64>,
    }
}

object! {
    /// A header or a footer: three texts. In them, {page} is the page number, {pages} the number of pages, {date}, {time}, {file} and {sheet}.
    pub struct HeaderFooter {
        /// At the left.
        pub left: Option<String>,
        /// In the middle.
        pub center: Option<String>,
        /// At the right.
        pub right: Option<String>,
    }
}

object! {
    /// How many pages a sheet is fitted to. 0 means as many as needed.
    pub struct FitPages {
        /// Pages side by side.
        pub width: u16 = 1,
        /// Pages below each other.
        pub height: u16,
    }
}

object! {
    /// How a sheet is printed.
    pub struct Print {
        /// "portrait" or "landscape".
        pub orientation: Option<Orientation>,
        /// The paper: "a3", "a4", "a5", "b4", "b5", "letter", "legal", "tabloid", "executive".
        pub paper: Option<String>,
        /// The edges of the page in centimetres.
        pub margins: Margins,
        /// The size of the print in per cent, from 10 to 400.
        pub scale: Option<u16>,
        /// Fit the sheet to pages: { width, height }.
        pub fit: Option<FitPages>,
        /// The cells that are printed, such as "A1:F40".
        pub area: Option<String>,
        /// Rows repeated at the top of every page, such as "1:2".
        pub repeat_rows: Option<String>,
        /// Columns repeated at the left of every page, such as "A:B".
        pub repeat_columns: Option<String>,
        /// The header of every page.
        pub header: HeaderFooter,
        /// The footer of every page.
        pub footer: HeaderFooter,
        /// Whether the grid lines are printed.
        pub gridlines: bool,
        /// Whether row numbers and column letters are printed.
        pub headings: bool,
        /// Whether the print is centred between left and right.
        pub center_horizontally: bool,
        /// Whether the print is centred between top and bottom.
        pub center_vertically: bool,
        /// Rows after which a new page starts, as row numbers.
        pub breaks_after_rows: Vec<u32>,
        /// Columns after which a new page starts, as letters.
        pub breaks_after_columns: Vec<String>,
        /// The number of the first page.
        pub first_page: Option<u16>,
        /// Whether pages run across before they run down.
        pub across_first: bool,
        /// Whether colours are printed as black and white.
        pub black_and_white: bool,
    }
}

object! {
    /// The protection of a sheet. It keeps people from changing cells by
    /// accident; it is not a safeguard for secrets.
    pub struct Protect {
        /// A password asked for when the protection is removed. Excel stores it weakly; it does not keep anyone out who wants in.
        pub password: Option<String>,
        /// What stays allowed: "select-locked", "select-unlocked", "format-cells", "format-columns", "format-rows", "insert-columns", "insert-rows", "insert-links", "delete-columns", "delete-rows", "sort", "filter", "pivot", "objects", "scenarios". By default selecting cells.
        pub allow: Option<Vec<String>>,
    }
}

/// The protection of a sheet: `true`, or an object.
#[derive(Debug, Clone, PartialEq)]
pub struct ProtectSpec(pub Option<Protect>);

impl Decode for ProtectSpec {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::Bool(true) => Some(Self(Some(Protect::default()))),
            Value::Bool(false) | Value::Null => Some(Self(None)),
            _ => Protect::decode(v, cx).map(|p| Self(Some(p))),
        }
    }

    fn schema(defs: &mut Defs) -> Value {
        json!({ "anyOf": [{ "type": "boolean" }, Protect::schema(defs)] })
    }
}
