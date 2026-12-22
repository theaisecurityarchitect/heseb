//! Writes a plan as an XLSX file.
//!
//! The file format is left to `rust_xlsxwriter`. Nothing here decides
//! anything: the plan says where every cell stands, how it looks and what
//! every formula gives.

use std::collections::{BTreeSet, HashMap, HashSet};

mod bulk;
mod comments;
mod newer;
mod post;
pub(crate) use post::column_pixels;
pub(crate) use post::shared_items;
mod shades;
mod slicers;

use rust_xlsxwriter as xl;

use crate::build::{Compare, CondRule, ValidationRule};
use crate::model::{ErrorStyle, SparkKind, When};
use crate::numfmt::as_stored;

use crate::addr::{CellRef, Range};
use crate::build::{
    ChartRange, Content, FilterOp, FilterRule, FilterValue, Plan, PlanChart, PlanLink, PlanSeries,
    PlanShape, PlanSheet, PlanTable, PlanTextBox, PlanTheme, SeriesName, label_places,
};
use crate::color::Color;
use crate::edit::patch::{needs_exponent, number_text};
use crate::formula::Value;
use crate::model::{
    Axis, ChartKind, Freeze, Hidden, Labels, LegendPosition, Paint, Run, Stacking, TotalFn,
    TrendKind,
};
use crate::style::{
    Border, BorderStyle, Fill, HAlign, Pattern, Rotation, Script, StyleProps, Underline, VAlign,
};

/// The moment stored as the time of creation when none is given, so that
/// the same input gives the same file: 2000-01-01.
const FIXED_CREATED: f64 = 36526.0;

type R<T> = Result<T, xl::XlsxError>;

fn color(c: Color) -> xl::Color {
    match c {
        Color::Rgb(r, g, b) => {
            let rgb = (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b);
            xl::Color::RGB(shades::plain(rgb))
        }
        Color::Tint(t, share) => xl::Color::RGB(shades::shade(t, share)),
        Color::Theme(t, shade) => xl::Color::Theme(t.column(), shade),
    }
}

fn border(s: BorderStyle) -> xl::FormatBorder {
    use xl::FormatBorder as B;
    match s {
        BorderStyle::None => B::None,
        BorderStyle::Thin => B::Thin,
        BorderStyle::Hair => B::Hair,
        BorderStyle::Medium => B::Medium,
        BorderStyle::Thick => B::Thick,
        BorderStyle::Dashed => B::Dashed,
        BorderStyle::Dotted => B::Dotted,
        BorderStyle::Double => B::Double,
        BorderStyle::MediumDashed => B::MediumDashed,
        BorderStyle::DashDot => B::DashDot,
        BorderStyle::MediumDashDot => B::MediumDashDot,
        BorderStyle::DashDotDot => B::DashDotDot,
        BorderStyle::MediumDashDotDot => B::MediumDashDotDot,
        BorderStyle::SlantDashDot => B::SlantDashDot,
    }
}

fn pattern(p: Pattern) -> xl::FormatPattern {
    use xl::FormatPattern as P;
    match p {
        Pattern::Solid => P::Solid,
        Pattern::Gray50 => P::MediumGray,
        Pattern::Gray75 => P::DarkGray,
        Pattern::Gray25 => P::LightGray,
        Pattern::Gray125 => P::Gray125,
        Pattern::Gray0625 => P::Gray0625,
        Pattern::HorizontalStripe => P::DarkHorizontal,
        Pattern::VerticalStripe => P::DarkVertical,
        Pattern::DiagonalStripe => P::DarkUp,
        Pattern::ReverseDiagonalStripe => P::DarkDown,
        Pattern::Crosshatch => P::DarkGrid,
        Pattern::DiagonalCrosshatch => P::DarkTrellis,
        Pattern::ThinHorizontal => P::LightHorizontal,
        Pattern::ThinVertical => P::LightVertical,
        Pattern::ThinDiagonal => P::LightUp,
        Pattern::ThinReverseDiagonal => P::LightDown,
        Pattern::ThinCrosshatch => P::LightGrid,
        Pattern::ThinDiagonalCrosshatch => P::LightTrellis,
    }
}

/// The font of a look or of a run of rich text.
#[allow(clippy::too_many_arguments)]
fn font(
    theme: &PlanTheme,
    mut f: xl::Format,
    name: Option<&str>,
    size: Option<f64>,
    bold: bool,
    italic: Option<bool>,
    underline: Option<Underline>,
    strike: Option<bool>,
    script: Option<Script>,
    col: Option<Color>,
) -> xl::Format {
    match name {
        Some("heading") => {
            f = f
                .set_font_name(theme.heading.as_deref().unwrap_or("Cambria"))
                .set_font_scheme(xl::FontScheme::Headings);
        }
        Some("body") | None => {
            if let Some(body) = &theme.body {
                f = f.set_font_name(body).set_font_scheme(xl::FontScheme::Body);
            }
        }
        Some(n) => f = f.set_font_name(n),
    }
    if let Some(s) = size {
        f = f.set_font_size(s);
    }
    if bold {
        f = f.set_bold();
    }
    if italic == Some(true) {
        f = f.set_italic();
    }
    match underline {
        Some(Underline::Single) => f = f.set_underline(xl::FormatUnderline::Single),
        Some(Underline::Double) => f = f.set_underline(xl::FormatUnderline::Double),
        Some(Underline::Accounting) => f = f.set_underline(xl::FormatUnderline::SingleAccounting),
        Some(Underline::DoubleAccounting) => {
            f = f.set_underline(xl::FormatUnderline::DoubleAccounting)
        }
        Some(Underline::None) | None => {}
    }
    if strike == Some(true) {
        f = f.set_font_strikethrough();
    }
    match script {
        Some(Script::Super) => f = f.set_font_script(xl::FormatScript::Superscript),
        Some(Script::Sub) => f = f.set_font_script(xl::FormatScript::Subscript),
        Some(Script::None) | None => {}
    }
    if let Some(c) = col {
        f = f.set_font_color(color(c));
    }
    f
}

/// A look as the writer wants it.
fn format(theme: &PlanTheme, p: &StyleProps) -> xl::Format {
    let mut f = font(
        theme,
        xl::Format::new(),
        p.font.as_deref(),
        p.size.map(|s| s.0),
        p.is_bold(),
        p.italic,
        p.underline.map(|u| u.0),
        p.strike,
        p.script,
        p.color,
    );
    if let Some(Fill::Pattern {
        pattern: pat,
        color: c,
        background,
    }) = p.fill
    {
        if pat == Pattern::Solid {
            f = f
                .set_pattern(xl::FormatPattern::Solid)
                .set_background_color(color(c));
        } else {
            f = f.set_pattern(pattern(pat)).set_foreground_color(color(c));
            if let Some(b) = background {
                f = f.set_background_color(color(b));
            }
        }
    }
    if let Some(b) = p.border {
        let side = |s: Option<Border>| s.filter(|b| b.style != BorderStyle::None);
        if let Some(s) = side(b.top) {
            f = f.set_border_top(border(s.style));
            if let Some(c) = s.color {
                f = f.set_border_top_color(color(c));
            }
        }
        if let Some(s) = side(b.bottom) {
            f = f.set_border_bottom(border(s.style));
            if let Some(c) = s.color {
                f = f.set_border_bottom_color(color(c));
            }
        }
        if let Some(s) = side(b.left) {
            f = f.set_border_left(border(s.style));
            if let Some(c) = s.color {
                f = f.set_border_left_color(color(c));
            }
        }
        if let Some(s) = side(b.right) {
            f = f.set_border_right(border(s.style));
            if let Some(c) = s.color {
                f = f.set_border_right_color(color(c));
            }
        }
        let (up, down) = (side(b.diagonal_up), side(b.diagonal_down));
        if let Some(s) = up.or(down) {
            f = f
                .set_border_diagonal(border(s.style))
                .set_border_diagonal_type(match (up, down) {
                    (Some(_), Some(_)) => xl::FormatDiagonalBorder::BorderUpDown,
                    (Some(_), None) => xl::FormatDiagonalBorder::BorderUp,
                    _ => xl::FormatDiagonalBorder::BorderDown,
                });
            if let Some(c) = s.color {
                f = f.set_border_diagonal_color(color(c));
            }
        }
    }
    if let Some(h) = p.halign() {
        f = f.set_align(match h {
            HAlign::General => xl::FormatAlign::General,
            HAlign::Left => xl::FormatAlign::Left,
            HAlign::Center => xl::FormatAlign::Center,
            HAlign::Right => xl::FormatAlign::Right,
            HAlign::Justify => xl::FormatAlign::Justify,
            HAlign::Fill => xl::FormatAlign::Fill,
            HAlign::Distributed => xl::FormatAlign::Distributed,
            HAlign::CenterAcross => xl::FormatAlign::CenterAcross,
        });
    }
    if let Some(v) = p.v_align() {
        f = f.set_align(match v {
            VAlign::Bottom => xl::FormatAlign::Bottom,
            VAlign::Middle => xl::FormatAlign::VerticalCenter,
            VAlign::Top => xl::FormatAlign::Top,
            VAlign::Justify => xl::FormatAlign::VerticalJustify,
            VAlign::Distributed => xl::FormatAlign::VerticalDistributed,
        });
    }
    if p.wrap == Some(true) {
        f = f.set_text_wrap();
    }
    if p.shrink == Some(true) {
        f = f.set_shrink();
    }
    match p.rotate {
        Some(Rotation::Degrees(d)) if d != 0 => f = f.set_rotation(d),
        Some(Rotation::Stacked) => f = f.set_rotation(270),
        _ => {}
    }
    if let Some(i) = p.indent.filter(|i| *i > 0) {
        f = f.set_indent(i);
    }
    if let Some(code) = p
        .format
        .as_deref()
        .filter(|c| !c.eq_ignore_ascii_case("General"))
    {
        f = f.set_num_format(as_stored(code));
    }
    if p.locked == Some(false) {
        f = f.set_unlocked();
    }
    if p.hide_formula == Some(true) {
        f = f.set_hidden();
    }
    f
}

fn run_format(theme: &PlanTheme, r: &Run, base: &StyleProps) -> xl::Format {
    font(
        theme,
        xl::Format::new(),
        r.font.as_deref().or(base.font.as_deref()),
        r.size.or(base.size).map(|s| s.0),
        r.bold.unwrap_or_else(|| base.is_bold()),
        r.italic.or(base.italic),
        r.underline.or(base.underline).map(|u| u.0),
        r.strike.or(base.strike),
        r.script.or(base.script),
        r.color.or(base.color),
    )
}

/// Stands before results the writer would take for something else, until
/// [`post::finish`] takes it away.
const MARK: char = '\u{10FFFD}';

/// Stands for the formula of an error value that has none.
const ALONE: &str = "\u{10FFFD}";
/// Stands after the mark if there is no result.
const NONE: char = '0';
/// Stands after the mark if the result is the text that follows.
const TEXT: char = '1';

/// Whether the result of a formula needs the mark, and which one: it has
/// none, or it is a text that is empty or looks like another value.
fn marked(v: Option<&Value>) -> Option<char> {
    match v {
        None => Some(NONE),
        Some(Value::Text(t)) => (t.is_empty()
            || t.starts_with(MARK)
            || t.starts_with('#')
            || matches!(&**t, "TRUE" | "FALSE")
            || t.parse::<f64>().is_ok())
        .then_some(TEXT),
        Some(_) => None,
    }
}

/// The result of a formula as it is handed to the writer.
fn result_of(v: Option<&Value>) -> String {
    let mut out = String::new();
    if let Some(kind) = marked(v) {
        out.push(MARK);
        out.push(kind);
    }
    out.push_str(&v.map(result_text).unwrap_or_default());
    out
}

/// A value as the cached result of a formula.
fn result_text(v: &Value) -> String {
    match v {
        Value::Num(n) => number_text(*n),
        Value::Text(s) => s.to_string(),
        Value::Bool(true) => "TRUE".into(),
        Value::Bool(false) => "FALSE".into(),
        Value::Err(k) => k.stored().to_owned(),
        _ => String::new(),
    }
}

struct Formats<'a> {
    plan: &'a Plan,
    made: HashMap<u32, xl::Format>,
    plain: Plain,
    /// The plain look of a cell in a row or a column with a look.
    against: xl::Format,
}

/// Which looks are those of a cell without any.
struct Plain(Vec<bool>);

impl Plain {
    fn new(plan: &Plan) -> Self {
        let none = format(&plan.theme, &StyleProps::default());
        let looks = plan.styles.iter();
        Self(looks.map(|p| format(&plan.theme, p) == none).collect())
    }

    /// Whether a cell is plain though its row or column is not. The writer
    /// would give it the look of those.
    fn against(&self, s: &PlanSheet, (r, c): (u32, u32), look: u32) -> bool {
        self.0[look as usize]
            && (s.rows.get(&r).is_some_and(|r| r.style != 0)
                || s.columns.get(&c).is_some_and(|c| c.style != 0))
    }
}

impl Formats<'_> {
    fn get(&mut self, id: u32) -> &xl::Format {
        let plan = self.plan;
        self.made
            .entry(id)
            .or_insert_with(|| format(&plan.theme, &plan.styles[id as usize]))
    }

    /// The look of a cell.
    fn cell(&mut self, s: &PlanSheet, at: (u32, u32), id: u32) -> &xl::Format {
        if self.plain.against(s, at, id) {
            return &self.against;
        }
        self.get(id)
    }
}

const LIGHT: [xl::TableStyle; 21] = {
    use xl::TableStyle::*;
    [
        Light1, Light2, Light3, Light4, Light5, Light6, Light7, Light8, Light9, Light10, Light11,
        Light12, Light13, Light14, Light15, Light16, Light17, Light18, Light19, Light20, Light21,
    ]
};
const MEDIUM: [xl::TableStyle; 28] = {
    use xl::TableStyle::*;
    [
        Medium1, Medium2, Medium3, Medium4, Medium5, Medium6, Medium7, Medium8, Medium9, Medium10,
        Medium11, Medium12, Medium13, Medium14, Medium15, Medium16, Medium17, Medium18, Medium19,
        Medium20, Medium21, Medium22, Medium23, Medium24, Medium25, Medium26, Medium27, Medium28,
    ]
};
const DARK: [xl::TableStyle; 11] = {
    use xl::TableStyle::*;
    [
        Dark1, Dark2, Dark3, Dark4, Dark5, Dark6, Dark7, Dark8, Dark9, Dark10, Dark11,
    ]
};

fn table_style(name: Option<&str>) -> xl::TableStyle {
    let Some(name) = name.and_then(|n| n.strip_prefix("TableStyle")) else {
        return xl::TableStyle::None;
    };
    let pick = |prefix: &str, list: &[xl::TableStyle]| -> Option<xl::TableStyle> {
        let n: usize = name.strip_prefix(prefix)?.parse().ok()?;
        list.get(n.checked_sub(1)?).copied()
    };
    pick("Light", &LIGHT)
        .or_else(|| pick("Medium", &MEDIUM))
        .or_else(|| pick("Dark", &DARK))
        .unwrap_or(xl::TableStyle::Medium2)
}

fn table(t: &PlanTable) -> xl::Table {
    let columns: Vec<xl::TableColumn> = t
        .columns
        .iter()
        .map(|c| {
            let mut col = xl::TableColumn::new().set_header(&c.name);
            if let Some(f) = &c.formula {
                col = col.set_formula(xl::Formula::new(f));
            }
            if let Some(l) = &c.total_label {
                col = col.set_total_label(l);
            } else if let Some(f) = c.total {
                col = col.set_total_function(match f {
                    TotalFn::Sum => xl::TableFunction::Sum,
                    TotalFn::Average => xl::TableFunction::Average,
                    TotalFn::Count => xl::TableFunction::Count,
                    TotalFn::CountNumbers => xl::TableFunction::CountNumbers,
                    TotalFn::Min => xl::TableFunction::Min,
                    TotalFn::Max => xl::TableFunction::Max,
                    TotalFn::StdDev => xl::TableFunction::StdDev,
                    TotalFn::Var => xl::TableFunction::Var,
                });
            } else if let Some(f) = &c.total_formula {
                col = col.set_total_function(xl::TableFunction::Custom(xl::Formula::new(f)));
            }
            col
        })
        .collect();
    xl::Table::new()
        .set_name(&t.name)
        .set_style(table_style(t.style.as_deref()))
        .set_header_row(t.header)
        .set_total_row(t.totals)
        .set_banded_rows(t.banded_rows)
        .set_banded_columns(t.banded_columns)
        .set_first_column(t.first_column)
        .set_last_column(t.last_column)
        .set_autofilter(t.filter)
        .set_columns(&columns)
}

fn chart_type(
    kind: ChartKind,
    stacked: Stacking,
    smooth: Option<bool>,
    markers: Option<bool>,
) -> xl::ChartType {
    use xl::ChartType as T;
    match (kind, stacked) {
        (ChartKind::Column, Stacking::None) => T::Column,
        (ChartKind::Column, Stacking::Stacked) => T::ColumnStacked,
        (ChartKind::Column, Stacking::Percent) => T::ColumnPercentStacked,
        (ChartKind::Bar, Stacking::None) => T::Bar,
        (ChartKind::Bar, Stacking::Stacked) => T::BarStacked,
        (ChartKind::Bar, Stacking::Percent) => T::BarPercentStacked,
        (ChartKind::Line, Stacking::None) => T::Line,
        (ChartKind::Line, Stacking::Stacked) => T::LineStacked,
        (ChartKind::Line, Stacking::Percent) => T::LinePercentStacked,
        (ChartKind::Area, Stacking::None) => T::Area,
        (ChartKind::Area, Stacking::Stacked) => T::AreaStacked,
        (ChartKind::Area, Stacking::Percent) => T::AreaPercentStacked,
        (ChartKind::Pie, _) => T::Pie,
        (ChartKind::Doughnut, _) => T::Doughnut,
        // The writer knows no bubbles; they are written as points and made
        // into bubbles afterwards.
        (ChartKind::Bubble, _) => T::Scatter,
        (ChartKind::Scatter, _) => match (smooth, markers) {
            (None, _) => T::Scatter,
            (Some(true), Some(false)) => T::ScatterSmooth,
            (Some(true), _) => T::ScatterSmoothWithMarkers,
            (Some(false), Some(false)) => T::ScatterStraight,
            (Some(false), _) => T::ScatterStraightWithMarkers,
        },
        (ChartKind::Radar, _) => {
            if markers == Some(true) {
                T::RadarWithMarkers
            } else {
                T::Radar
            }
        }
        (ChartKind::Stock, _) => T::Stock,
        // These are written in a form of their own and never come here.
        (
            ChartKind::Waterfall
            | ChartKind::Treemap
            | ChartKind::Sunburst
            | ChartKind::Histogram
            | ChartKind::Pareto
            | ChartKind::BoxPlot
            | ChartKind::Funnel,
            _,
        ) => T::Column,
    }
}

fn data_label(l: &Labels, kind: ChartKind, stacked: Stacking) -> xl::ChartDataLabel {
    let mut d = xl::ChartDataLabel::new();
    if l.value {
        d.show_value();
    }
    if l.category {
        d.show_category_name();
    }
    if l.series {
        d.show_series_name();
    }
    if l.percent {
        d.show_percentage();
    }
    if let Some(f) = &l.format {
        d.set_num_format(as_stored(f));
    }
    // Labels given for a whole combined chart may stand at a place that one
    // of its kinds does not know.
    let places = label_places(kind, stacked);
    if let Some(p) = l.position.as_ref().filter(|p| places.contains(&p.as_str())) {
        use xl::ChartDataLabelPosition as P;
        d.set_position(match p.as_str() {
            "center" => P::Center,
            "inside-end" => P::InsideEnd,
            "outside-end" => P::OutsideEnd,
            "inside-base" => P::InsideBase,
            "above" => P::Above,
            "below" => P::Below,
            "left" => P::Left,
            "right" => P::Right,
            "best-fit" => P::BestFit,
            _ => P::Default,
        });
    }
    d
}

fn axis(a: &Axis, out: &mut xl::ChartAxis, value_axis: bool) {
    if let Some(t) = &a.title {
        out.set_name(t.as_str());
    }
    if let Some(v) = a.min {
        out.set_min(v);
    }
    if let Some(v) = a.max {
        out.set_max(v);
    }
    if let Some(v) = a.step {
        out.set_major_unit(v);
    }
    if let Some(f) = &a.format {
        out.set_num_format(as_stored(f));
    }
    if let Some(g) = a.gridlines {
        out.set_major_gridlines(g);
    } else if !value_axis {
        out.set_major_gridlines(false);
    }
    if a.reverse {
        out.set_reverse();
    }
    if a.log {
        out.set_log_base(10);
    }
    if a.hidden {
        out.set_hidden(true);
    }
}

/// How many things already stand in a cell.
#[derive(Default)]
struct Places(HashMap<(u32, u32), u32>);

impl Places {
    fn next(&mut self, at: CellRef) -> u32 {
        let n = self.0.entry((at.row, at.col)).or_insert(0);
        *n += 1;
        *n - 1
    }
}

struct Writer<'a> {
    plan: &'a Plan,
    bulk: &'a bulk::Bulk,
    formats: Formats<'a>,
}

impl Writer<'_> {
    fn range(&self, r: ChartRange) -> (&str, u32, u16, u32, u16) {
        (
            self.plan.sheets[r.sheet].name.as_str(),
            r.range.r1,
            r.range.c1 as u16,
            r.range.r2,
            r.range.c2 as u16,
        )
    }

    fn series(
        &self,
        c: &PlanChart,
        s: &PlanSeries,
        index: usize,
        kind: ChartKind,
        out: &mut xl::ChartSeries,
    ) {
        out.set_values(self.range(s.values));
        if let Some(cats) = s.categories {
            out.set_categories(self.range(cats));
        }
        match &s.name {
            Some(SeriesName::Text(t)) => {
                out.set_name(t.as_str());
            }
            Some(SeriesName::Cell(r)) => {
                out.set_name((
                    self.plan.sheets[r.sheet].name.as_str(),
                    r.range.r1,
                    r.range.c1 as u16,
                ));
            }
            None => {}
        }
        if s.secondary {
            out.set_secondary_axis(true);
        }
        let lined = matches!(
            kind,
            ChartKind::Line | ChartKind::Scatter | ChartKind::Radar | ChartKind::Stock
        );
        let col = s.color.or_else(|| {
            if c.colors.is_empty() || matches!(kind, ChartKind::Pie | ChartKind::Doughnut) {
                None
            } else {
                Some(c.colors[index % c.colors.len()])
            }
        });
        if kind == ChartKind::Stock {
            // The series of a stock chart are points on the lines from
            // high to low, not lines of their own. Only the close of a
            // chart without bars is marked.
            out.set_format(xl::ChartFormat::new().set_no_line());
            let last = index + 1 == c.series.len();
            let mut m = xl::ChartMarker::new();
            if last && c.series.len() == 3 {
                m.set_type(xl::ChartMarkerType::ShortDash).set_size(5);
                let tone = col.map_or(xl::Color::RGB(0x40_40_40), color);
                m.set_format(
                    xl::ChartFormat::new()
                        .set_solid_fill(xl::ChartSolidFill::new().set_color(tone))
                        .set_line(xl::ChartLine::new().set_color(tone)),
                );
            } else {
                m.set_none();
            }
            out.set_marker(&m);
        } else if kind == ChartKind::Bubble {
            // Bubbles lie on top of each other, so one can see through them.
            let fill = match col {
                Some(col) => Some(color(col)),
                None if c.style.is_none() => Some(xl::Color::Theme(4 + (index % 6) as u8, 0)),
                None => None,
            };
            let mut f = xl::ChartFormat::new();
            f.set_no_line();
            if let Some(fill) = fill {
                f.set_solid_fill(
                    xl::ChartSolidFill::new()
                        .set_color(fill)
                        .set_transparency(25),
                );
            }
            out.set_format(&mut f);
        } else if col.is_some() || s.line_width.is_some() {
            let mut f = xl::ChartFormat::new();
            if lined {
                let mut line = xl::ChartLine::new();
                if let Some(col) = col {
                    line.set_color(color(col));
                }
                if let Some(w) = s.line_width {
                    line.set_width(w);
                }
                f.set_line(&line);
            } else if let Some(col) = col {
                f.set_solid_fill(xl::ChartSolidFill::new().set_color(color(col)));
            }
            out.set_format(&mut f);
        }
        if matches!(kind, ChartKind::Pie | ChartKind::Doughnut) && !c.colors.is_empty() {
            let n = s.values.range.area().min(4096) as usize;
            let points: Vec<xl::Color> = (0..n)
                .map(|i| color(c.colors[i % c.colors.len()]))
                .collect();
            out.set_point_colors(&points);
        }
        if matches!(
            kind,
            ChartKind::Line | ChartKind::Scatter | ChartKind::Radar
        ) {
            match s.markers.or(c.markers) {
                Some(true) => {
                    let mut m = xl::ChartMarker::new();
                    m.set_automatic();
                    if let (Some(col), ChartKind::Line | ChartKind::Scatter) = (col, kind) {
                        m.set_format(
                            xl::ChartFormat::new()
                                .set_solid_fill(xl::ChartSolidFill::new().set_color(color(col))),
                        );
                    }
                    out.set_marker(&m);
                }
                Some(false) if kind == ChartKind::Line => {
                    out.set_marker(xl::ChartMarker::new().set_none());
                }
                _ => {}
            }
            if kind == ChartKind::Line {
                if let Some(sm) = s.smooth.or(c.smooth) {
                    out.set_smooth(sm);
                }
            }
        }
        if let Some(l) = s.labels.as_ref().or(c.labels.as_ref()) {
            let stacked = if s.kind.is_none() {
                c.stacked
            } else {
                Stacking::None
            };
            out.set_data_label(&data_label(l, kind, stacked));
        }
        if let Some(t) = &s.trendline {
            let mut tl = xl::ChartTrendline::new();
            tl.set_type(match t.kind {
                TrendKind::Linear => xl::ChartTrendlineType::Linear,
                TrendKind::Exponential => xl::ChartTrendlineType::Exponential,
                TrendKind::Logarithmic => xl::ChartTrendlineType::Logarithmic,
                TrendKind::Polynomial => xl::ChartTrendlineType::Polynomial(t.order.unwrap_or(2)),
                TrendKind::Power => xl::ChartTrendlineType::Power,
                TrendKind::MovingAverage => {
                    xl::ChartTrendlineType::MovingAverage(t.period.unwrap_or(2).min(255) as u8)
                }
            });
            if let Some(n) = &t.name {
                tl.set_name(n);
            }
            tl.display_equation(t.equation);
            tl.display_r_squared(t.r_squared);
            if let Some(col) = t.color {
                tl.set_format(
                    xl::ChartFormat::new().set_line(xl::ChartLine::new().set_color(color(col))),
                );
            }
            out.set_trendline(&tl);
        }
        if index == 0 && matches!(kind, ChartKind::Column | ChartKind::Bar) {
            if let Some(g) = c.gap {
                out.set_gap(g);
            }
            if let Some(o) = c.overlap {
                out.set_overlap(o.clamp(-100, 100) as i8);
            } else if c.stacked != Stacking::None {
                out.set_overlap(100);
            }
        }
    }

    /// Whether every cell of a range holds a number.
    fn all_numbers(&self, r: ChartRange) -> bool {
        let cells = &self.plan.sheets[r.sheet].cells;
        r.range.area() <= 100_000
            && (r.range.r1..=r.range.r2).all(|row| {
                (r.range.c1..=r.range.c2).all(|col| match cells.get(&(row, col)) {
                    Some(cell) => match &cell.content {
                        Content::Number(_) => true,
                        Content::Formula(f) => matches!(f.result, Some(Value::Num(_))),
                        _ => false,
                    },
                    None => false,
                })
            })
    }

    fn chart(&self, c: &PlanChart) -> xl::Chart {
        let mut chart = xl::Chart::new(chart_type(c.kind, c.stacked, c.smooth, c.markers));
        let mut index = 0;
        for s in c.series.iter().filter(|s| s.kind.is_none()) {
            self.series(c, s, index, c.kind, chart.add_series());
            index += 1;
        }
        // Series of another kind are charts of their own laid over this one.
        let mut other: Vec<ChartKind> = Vec::new();
        for s in &c.series {
            if let Some(k) = s.kind {
                if !other.contains(&k) {
                    other.push(k);
                }
            }
        }
        for k in other {
            let mut second = xl::Chart::new(chart_type(k, Stacking::None, c.smooth, c.markers));
            for s in c.series.iter().filter(|s| s.kind == Some(k)) {
                self.series(c, s, index, k, second.add_series());
                index += 1;
            }
            chart.combine(&second);
        }
        if c.kind == ChartKind::Stock {
            chart.set_high_low_lines(true);
            if c.series.len() == 4 {
                chart.set_up_down_bars(true);
            }
            // Days on a date axis; anything else, such as names, as texts.
            let dated = c
                .series
                .first()
                .and_then(|s| s.categories)
                .is_some_and(|r| self.all_numbers(r));
            chart.x_axis().set_date_axis(dated);
        }
        match &c.title {
            Some(t) => {
                chart.title().set_name(t.as_str());
            }
            None => {
                chart.title().set_hidden();
            }
        }
        if !matches!(c.kind, ChartKind::Pie | ChartKind::Doughnut) {
            let bar = c.kind == ChartKind::Bar;
            let scatter = matches!(c.kind, ChartKind::Scatter | ChartKind::Bubble);
            if bar {
                // The bars lie: the categories run up the side, which the
                // writer calls the y axis.
                axis(&c.x_axis, chart.y_axis(), false);
                axis(&c.y_axis, chart.x_axis(), true);
            } else {
                axis(&c.x_axis, chart.x_axis(), scatter);
                axis(&c.y_axis, chart.y_axis(), true);
            }
            if c.series.iter().any(|s| s.secondary) {
                axis(&c.y2_axis, chart.y2_axis(), true);
                if c.y2_axis.gridlines.is_none() {
                    chart.y2_axis().set_major_gridlines(false);
                }
            }
        }
        match c.legend {
            LegendPosition::None => {
                chart.legend().set_hidden();
            }
            LegendPosition::Right => {
                chart.legend().set_position(xl::ChartLegendPosition::Right);
            }
            LegendPosition::Left => {
                chart.legend().set_position(xl::ChartLegendPosition::Left);
            }
            LegendPosition::Top => {
                chart.legend().set_position(xl::ChartLegendPosition::Top);
            }
            LegendPosition::Bottom => {
                chart.legend().set_position(xl::ChartLegendPosition::Bottom);
            }
            LegendPosition::TopRight => {
                chart
                    .legend()
                    .set_position(xl::ChartLegendPosition::TopRight);
            }
        }
        if let Some(s) = c.style {
            chart.set_style(s);
        }
        if let (Some(h), ChartKind::Doughnut) = (c.hole, c.kind) {
            chart.set_hole_size(h);
        }
        chart.set_width(c.width.round() as u32);
        chart.set_height(c.height.round() as u32);
        if let Some(a) = &c.alt {
            chart.set_alt_text(a);
        }
        chart
    }

    fn sheet(&mut self, si: usize, ws: &mut xl::Worksheet) -> R<()> {
        let plan = self.plan;
        let s: &PlanSheet = &plan.sheets[si];
        ws.set_name(&s.name)?;
        if si == plan.active {
            ws.set_active(true);
        }
        match s.hidden {
            Hidden::No => {}
            Hidden::Yes => {
                ws.set_hidden(true);
            }
            Hidden::Very => {
                ws.set_very_hidden(true);
            }
        }
        if s.right_to_left {
            ws.set_right_to_left(true);
        }
        if !s.gridlines {
            ws.set_screen_gridlines(false);
        }
        if !s.show_zeros {
            ws.set_hidden_zeroes(true);
        }
        if let Some(c) = s.tab_color {
            ws.set_tab_color(color(c));
        }
        if let Some(z) = s.zoom {
            ws.set_zoom(z);
        }
        // A split is written as a freeze here and changed afterwards.
        let pane = if s.split == Freeze::default() {
            s.freeze
        } else {
            s.split
        };
        if pane.rows > 0 || pane.columns > 0 {
            ws.set_freeze_panes(pane.rows, pane.columns as u16)?;
        }

        // Columns.
        for (&c, col) in &s.columns {
            let c16 = c as u16;
            if let Some(w) = col.width {
                ws.set_column_width(c16, w)?;
            }
            if col.style != 0 {
                ws.set_column_format(c16, self.formats.get(col.style))?;
            }
            if col.hidden {
                ws.set_column_hidden(c16)?;
            }
        }
        for level in 1..=7u8 {
            let mut run: Option<(u32, u32, bool)> = None;
            let mut runs = Vec::new();
            for (&c, col) in &s.columns {
                if col.level >= level {
                    run = match run {
                        Some((a, b, closed)) if b + 1 == c => Some((a, c, closed || col.collapsed)),
                        Some(r) => {
                            runs.push(r);
                            Some((c, c, col.collapsed))
                        }
                        None => Some((c, c, col.collapsed)),
                    };
                }
            }
            runs.extend(run);
            for (a, b, closed) in runs {
                if closed {
                    ws.group_columns_collapsed(a as u16, b as u16)?;
                } else {
                    ws.group_columns(a as u16, b as u16)?;
                }
            }
        }
        // Rows.
        for (&r, row) in &s.rows {
            if let Some(h) = row.height {
                ws.set_row_height(r, h)?;
            }
            if row.style != 0 {
                ws.set_row_format(r, self.formats.get(row.style))?;
            }
            if row.hidden {
                ws.set_row_hidden(r)?;
            }
        }
        for level in 1..=7u8 {
            let mut run: Option<(u32, u32, bool)> = None;
            let mut runs = Vec::new();
            for (&r, row) in &s.rows {
                if row.level >= level {
                    run = match run {
                        Some((a, b, closed)) if b + 1 == r => Some((a, r, closed || row.collapsed)),
                        Some(x) => {
                            runs.push(x);
                            Some((r, r, row.collapsed))
                        }
                        None => Some((r, r, row.collapsed)),
                    };
                }
            }
            runs.extend(run);
            for (a, b, closed) in runs {
                if closed {
                    ws.group_rows_collapsed(a, b)?;
                } else {
                    ws.group_rows(a, b)?;
                }
            }
        }

        // Tables and merged ranges come first: the cells written after
        // them carry the contents and the results.
        for t in &s.tables {
            let r: Range = t.range;
            ws.add_table(r.r1, r.c1 as u16, r.r2, r.c2 as u16, &table(t))?;
        }
        for m in &s.merges {
            let style = s.cells.get(&(m.r1, m.c1)).map_or(0, |c| c.style);
            ws.merge_range(
                m.r1,
                m.c1 as u16,
                m.r2,
                m.c2 as u16,
                "",
                self.formats.cell(s, (m.r1, m.c1), style),
            )?;
        }

        // Cells. Dynamic array formulas first, because the writer fills
        // their ranges with zeros, which the values then replace.
        for (&(r, c), cell) in &s.cells {
            if let Content::Formula(f) = &cell.content {
                if f.dynamic && !self.bulk.has(si, r) {
                    let c16 = c as u16;
                    let range = f.spill.unwrap_or(Range {
                        r1: r,
                        c1: c,
                        r2: r,
                        c2: c,
                    });
                    let mut formula = xl::Formula::new(&f.text);
                    formula = formula.set_result(result_of(f.result.as_ref()));
                    let fmt = self.formats.cell(s, (r, c), cell.style);
                    ws.write_dynamic_array_formula_with_format(
                        r,
                        c16,
                        range.r2.max(r),
                        range.c2.max(c) as u16,
                        formula,
                        fmt,
                    )?;
                }
            }
        }
        for (&(r, c), cell) in &s.cells {
            if self.bulk.has(si, r) {
                continue;
            }
            let c16 = c as u16;
            let link = cell.extra.as_ref().and_then(|e| e.link.as_ref());
            if let Some(l) = link {
                let (target, tip) = match l {
                    PlanLink::Url { url, tip } => (url.clone(), tip.clone()),
                    PlanLink::Place { to, tip } => (format!("internal:{to}"), tip.clone()),
                };
                let text = match &cell.content {
                    Content::Text(t) => t.clone(),
                    _ => String::new(),
                };
                let fmt = self.formats.cell(s, (r, c), cell.style);
                ws.write_url_with_options(
                    r,
                    c16,
                    xl::Url::new(target),
                    text,
                    tip.unwrap_or_default(),
                    Some(fmt),
                )?;
            }
            match &cell.content {
                Content::Blank => {
                    if link.is_none() {
                        ws.write_blank(r, c16, self.formats.cell(s, (r, c), cell.style))?;
                    }
                }
                Content::Number(n) if needs_exponent(*n) => {
                    // The writer would write out every nought, and Excel
                    // cannot read hundreds of them. As with an error, the
                    // formula is taken out afterwards.
                    let f = xl::Formula::new(ALONE).set_result(number_text(*n));
                    ws.write_formula_with_format(
                        r,
                        c16,
                        f,
                        self.formats.cell(s, (r, c), cell.style),
                    )?;
                }
                Content::Number(n) => {
                    ws.write_number_with_format(
                        r,
                        c16,
                        *n,
                        self.formats.cell(s, (r, c), cell.style),
                    )?;
                }
                Content::Text(t) => {
                    if link.is_none() {
                        if t.is_empty() {
                            ws.write_blank(r, c16, self.formats.cell(s, (r, c), cell.style))?;
                        } else {
                            ws.write_string_with_format(
                                r,
                                c16,
                                t,
                                self.formats.cell(s, (r, c), cell.style),
                            )?;
                        }
                    }
                }
                Content::Bool(b) => {
                    ws.write_boolean_with_format(
                        r,
                        c16,
                        *b,
                        self.formats.cell(s, (r, c), cell.style),
                    )?;
                }
                Content::Error(k) => {
                    // The writer has no way to store an error alone; the
                    // formula is taken out afterwards.
                    let f = xl::Formula::new(ALONE).set_result(k.stored());
                    ws.write_formula_with_format(
                        r,
                        c16,
                        f,
                        self.formats.cell(s, (r, c), cell.style),
                    )?;
                }
                Content::Rich(runs) => {
                    let base = &plan.styles[cell.style as usize];
                    if runs.len() == 1 {
                        let own = run_format(&plan.theme, &runs[0], base);
                        let merged = own.merge(self.formats.cell(s, (r, c), cell.style));
                        ws.write_string_with_format(r, c16, &runs[0].text, &merged)?;
                    } else {
                        let made: Vec<xl::Format> = runs
                            .iter()
                            .map(|run| run_format(&plan.theme, run, base))
                            .collect();
                        let parts: Vec<(&xl::Format, &str)> = made
                            .iter()
                            .zip(runs)
                            .map(|(f, run)| (f, run.text.as_str()))
                            .collect();
                        ws.write_rich_string_with_format(
                            r,
                            c16,
                            &parts,
                            self.formats.cell(s, (r, c), cell.style),
                        )?;
                    }
                }
                Content::Formula(f) => {
                    if !f.dynamic {
                        let mut formula = xl::Formula::new(&f.text);
                        formula = formula.set_result(result_of(f.result.as_ref()));
                        ws.write_formula_with_format(
                            r,
                            c16,
                            formula,
                            self.formats.cell(s, (r, c), cell.style),
                        )?;
                    }
                }
                Content::Spilled(v) => match v {
                    Value::Num(n) if needs_exponent(*n) => {
                        let f = xl::Formula::new(ALONE).set_result(number_text(*n));
                        let look = self.formats.cell(s, (r, c), cell.style);
                        ws.write_formula_with_format(r, c16, f, look)?;
                    }
                    Value::Num(n) => {
                        // Adding nothing takes the sign from a zero.
                        let n = &(*n + 0.0);
                        ws.write_number_with_format(
                            r,
                            c16,
                            *n,
                            self.formats.cell(s, (r, c), cell.style),
                        )?;
                    }
                    Value::Text(t) => {
                        ws.write_string_with_format(
                            r,
                            c16,
                            t.as_ref(),
                            self.formats.cell(s, (r, c), cell.style),
                        )?;
                    }
                    Value::Bool(b) => {
                        ws.write_boolean_with_format(
                            r,
                            c16,
                            *b,
                            self.formats.cell(s, (r, c), cell.style),
                        )?;
                    }
                    Value::Err(k) => {
                        let f = xl::Formula::new(ALONE).set_result(k.stored());
                        ws.write_formula_with_format(
                            r,
                            c16,
                            f,
                            self.formats.cell(s, (r, c), cell.style),
                        )?;
                    }
                    _ => {}
                },
            }
            if let Some(n) = cell.extra.as_ref().and_then(|e| e.note.as_ref()) {
                let author = plan.info.author.0.first().map_or("", String::as_str);
                let note = xl::Note::new(n).add_author_prefix(false).set_author(author);
                ws.insert_note(r, c16, &note)?;
            }
            if let Some(c) = cell.extra.as_ref().and_then(|e| e.comment.as_ref()) {
                let (author, text) = comments::note(si, CellRef::new(r, u32::from(c16)), c);
                let note = xl::Note::new(text)
                    .add_author_prefix(false)
                    .set_author(author);
                ws.insert_note(r, c16, &note)?;
            }
        }

        // The writer keeps one chart, picture and box per place; what stands
        // in the same cell is moved by a pixel each, so that nothing is lost.
        let mut taken = Places::default();
        for c in &s.charts {
            let chart = self.chart(c);
            let d = taken.next(c.at);
            ws.insert_chart_with_offset(c.at.row, c.at.col as u16, &chart, d, d)?;
        }
        let mut taken = Places::default();
        for im in &s.images {
            let mut image =
                xl::Image::new_from_buffer(&im.data)?.set_scale_to_size(im.width, im.height, false);
            match im.alt.as_deref() {
                Some("") => image = image.set_decorative(true),
                Some(alt) => image = image.set_alt_text(alt),
                None => {}
            }
            if let Some(l) = &im.link {
                let (target, tip) = match l {
                    PlanLink::Url { url, tip } => (url.clone(), tip.clone()),
                    PlanLink::Place { to, tip } => (format!("internal:{to}"), tip.clone()),
                };
                let mut url = xl::Url::new(target);
                if let Some(tip) = tip {
                    url = url.set_tip(tip);
                }
                image = image.set_url(url)?;
            }
            let d = taken.next(im.at);
            ws.insert_image_with_offset(im.at.row, im.at.col as u16, &image, d, d)?;
        }
        for (t, d, _) in boxes(s) {
            let shape = text_box(&plan.theme, t);
            ws.insert_shape_with_offset(t.at.row, t.at.col as u16, &shape, d, d)?;
        }
        let ends = plan.grouped_ends();
        for (k, p) in s.pivots.iter().enumerate() {
            let src = p.source.range;
            let r2 = match !p.own_fields() {
                true => src.r2,
                // Its source has fields of its own; the writer gives it its
                // own if it seems to have other cells.
                false => ends.get(&(si, k)).copied().unwrap_or(src.r2),
            };
            let mut pivot = xl::PivotTable::new()
                .set_data_source((
                    plan.sheets[p.source.sheet].name.as_str(),
                    src.r1,
                    src.c1 as u16,
                    r2,
                    src.c2 as u16,
                ))
                .set_field_names(&p.fields[..src.cols() as usize]);
            if !p.own_fields() {
                for f in &p.rows {
                    pivot = pivot.add_row_field(f);
                }
                for f in &p.columns {
                    pivot = pivot.add_column_field(f);
                }
                for f in &p.filters {
                    pivot = pivot.add_filter_field(f);
                }
            }
            for v in &p.values {
                use crate::model::PivotFunction as F;
                // A calculated field stands in for a column of the source
                // until its own is put in.
                let name = match v.calc {
                    Some(_) => &p.fields[0],
                    None => &v.field,
                };
                let mut field =
                    xl::PivotTableValueField::new(name).set_function(match v.function {
                        F::Sum => xl::PivotTableFunction::Sum,
                        F::Count => xl::PivotTableFunction::Count,
                        F::Average => xl::PivotTableFunction::Average,
                        F::Max => xl::PivotTableFunction::Max,
                        F::Min => xl::PivotTableFunction::Min,
                        F::Product => xl::PivotTableFunction::Product,
                        F::CountNumbers => xl::PivotTableFunction::CountNumbers,
                        F::StdDev => xl::PivotTableFunction::StdDev,
                        F::StdDevP => xl::PivotTableFunction::StdDevP,
                        F::Var => xl::PivotTableFunction::Var,
                        F::VarP => xl::PivotTableFunction::VarP,
                    });
                if let Some(n) = &v.name {
                    field = field.set_custom_name(n);
                }
                if let Some(f) = &v.format {
                    field = field.set_num_format(as_stored(f));
                }
                pivot = pivot.add_value_field(&field);
            }
            match p.style {
                Some(None) => pivot = pivot.set_style(xl::PivotTableStyle::None),
                Some(Some((tone, n))) => {
                    let list = match tone {
                        'L' => &PIVOT_LIGHT,
                        'M' => &PIVOT_MEDIUM,
                        _ => &PIVOT_DARK,
                    };
                    pivot = pivot.set_style(list[usize::from(n.clamp(1, 28)) - 1].clone());
                }
                None => {}
            }
            pivot = pivot
                .set_layout(match p.layout {
                    crate::model::PivotLayout::Compact => xl::PivotTableLayout::Compact,
                    crate::model::PivotLayout::Outline => xl::PivotTableLayout::Outline,
                    crate::model::PivotLayout::Tabular => xl::PivotTableLayout::Tabular,
                })
                .set_row_grand_totals(p.row_totals)
                .set_column_grand_totals(p.column_totals);
            ws.add_pivot_table(p.at.row, p.at.col as u16, &pivot)?;
        }
        self.extras(si, ws)
    }
}

impl Plan {
    /// The last rows the writer is told pivot tables with groups sum up, by
    /// sheet and place. Those with the same source and groups share one; no
    /// other pivot table over the same columns has it.
    pub(crate) fn grouped_ends(&self) -> HashMap<(usize, usize), u32> {
        let all = || {
            (self.sheets.iter().enumerate())
                .flat_map(|(si, s)| s.pivots.iter().enumerate().map(move |(k, p)| (si, k, p)))
        };
        let columns = |p: &crate::build::PlanPivot| {
            let r = p.source.range;
            (p.source.sheet, r.r1, r.c1, r.c2)
        };
        let mut taken: HashSet<(usize, u32, u32, u32, u32)> = HashSet::new();
        for (_, _, p) in all() {
            let (sheet, r1, c1, c2) = columns(p);
            taken.insert((sheet, r1, c1, c2, p.source.range.r2));
        }
        let mut out = HashMap::new();
        let mut kinds: Vec<(&crate::build::PlanPivot, u32)> = Vec::new();
        for (si, k, p) in all() {
            if !p.own_fields() {
                continue;
            }
            let same = kinds
                .iter()
                .find(|(o, _)| o.source == p.source && o.groups == p.groups && o.calcs == p.calcs);
            let row = match same {
                Some((_, row)) => *row,
                None => {
                    let (sheet, r1, c1, c2) = columns(p);
                    let r2 = p.source.range.r2;
                    let mut rows = (r2 + 1..crate::addr::MAX_ROWS).chain((r1 + 1..r2).rev());
                    let row = rows.find(|x| !taken.contains(&(sheet, r1, c1, c2, *x)));
                    let row = row.unwrap_or(r2);
                    taken.insert((sheet, r1, c1, c2, row));
                    kinds.push((p, row));
                    row
                }
            };
            out.insert((si, k), row);
        }
        out
    }
}

const PIVOT_LIGHT: [xl::PivotTableStyle; 28] = {
    use xl::PivotTableStyle::*;
    [
        Light1, Light2, Light3, Light4, Light5, Light6, Light7, Light8, Light9, Light10, Light11,
        Light12, Light13, Light14, Light15, Light16, Light17, Light18, Light19, Light20, Light21,
        Light22, Light23, Light24, Light25, Light26, Light27, Light28,
    ]
};
const PIVOT_MEDIUM: [xl::PivotTableStyle; 28] = {
    use xl::PivotTableStyle::*;
    [
        Medium1, Medium2, Medium3, Medium4, Medium5, Medium6, Medium7, Medium8, Medium9, Medium10,
        Medium11, Medium12, Medium13, Medium14, Medium15, Medium16, Medium17, Medium18, Medium19,
        Medium20, Medium21, Medium22, Medium23, Medium24, Medium25, Medium26, Medium27, Medium28,
    ]
};
const PIVOT_DARK: [xl::PivotTableStyle; 28] = {
    use xl::PivotTableStyle::*;
    [
        Dark1, Dark2, Dark3, Dark4, Dark5, Dark6, Dark7, Dark8, Dark9, Dark10, Dark11, Dark12,
        Dark13, Dark14, Dark15, Dark16, Dark17, Dark18, Dark19, Dark20, Dark21, Dark22, Dark23,
        Dark24, Dark25, Dark26, Dark27, Dark28,
    ]
};

/// In a filter * and ? stand for any text; here they are meant as they are
/// written.
fn literal(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    for ch in t.chars() {
        if matches!(ch, '*' | '?' | '~') {
            out.push('~');
        }
        out.push(ch);
    }
    out
}

fn custom_filter(
    cond: xl::FilterCondition,
    (op, value): &(FilterOp, FilterValue),
) -> xl::FilterCondition {
    use xl::FilterCriteria as C;
    let criteria = match op {
        FilterOp::Equal => C::EqualTo,
        FilterOp::NotEqual => C::NotEqualTo,
        FilterOp::Greater => C::GreaterThan,
        FilterOp::GreaterEqual => C::GreaterThanOrEqualTo,
        FilterOp::Less => C::LessThan,
        FilterOp::LessEqual => C::LessThanOrEqualTo,
        FilterOp::Contains => C::Contains,
        FilterOp::NotContains => C::DoesNotContain,
        FilterOp::Begins => C::BeginsWith,
        FilterOp::NotBegins => C::DoesNotBeginWith,
        FilterOp::Ends => C::EndsWith,
        FilterOp::NotEnds => C::DoesNotEndWith,
    };
    match value {
        FilterValue::Number(n) => cond.add_custom_filter(criteria, *n),
        FilterValue::Text(t) => cond.add_custom_filter(criteria, literal(t).as_str()),
    }
}

/// What a box of the writer stands for.
#[derive(Clone, Copy)]
enum Floats<'p> {
    Box,
    Shape(&'p PlanShape),
    Slicer(&'p crate::build::PlanSlicer),
    Chart(&'p crate::build::PlanNewChart),
}

/// The text boxes, shapes and slicers of a sheet in the order the writer puts them,
/// with how far each is moved inside its cell.
fn boxes(s: &PlanSheet) -> Vec<(&PlanTextBox, u32, Floats<'_>)> {
    let mut taken = Places::default();
    let mut out: Vec<_> = s
        .text_boxes
        .iter()
        .map(|t| (t, Floats::Box))
        .chain(s.shapes.iter().map(|p| (&p.body, Floats::Shape(p))))
        .chain(s.slicers.iter().map(|p| (&p.body, Floats::Slicer(p))))
        .chain(s.new_charts.iter().map(|p| (&p.body, Floats::Chart(p))))
        .map(|(t, p)| (t, taken.next(t.at), p))
        .collect();
    out.sort_by_key(|(t, d, _)| (t.at.row, t.at.col, *d));
    out
}

/// The smallest width and height of a text box the writer keeps, in pixels.
const SMALLEST: u32 = 5;

fn text_box(theme: &PlanTheme, t: &PlanTextBox) -> xl::Shape {
    let mut shape = xl::Shape::textbox()
        .set_text(&t.text)
        // The writer takes less for its default. A line that is flatter or
        // narrower is put right afterwards.
        .set_width(t.width.max(SMALLEST))
        .set_height(t.height.max(SMALLEST));
    let mut font = xl::ShapeFont::new();
    if let Some(name) = &t.font {
        font = font.set_name(match name.as_str() {
            "heading" => theme.heading.as_deref().unwrap_or("Cambria"),
            "body" => theme.body.as_deref().unwrap_or("Calibri"),
            n => n,
        });
    }
    if let Some(size) = t.size {
        font = font.set_size(size);
    }
    if t.bold {
        font = font.set_bold();
    }
    if t.italic {
        font = font.set_italic();
    }
    if t.underline {
        font = font.set_underline();
    }
    if let Some(c) = t.color {
        font = font.set_color(color(c));
    }
    shape = shape.set_font(&font);
    if t.fill.is_some() || t.line.is_some() || t.line_width.is_some() {
        let mut format = xl::ShapeFormat::new();
        match t.fill {
            Some(Paint::None) => format = format.set_no_fill(),
            Some(Paint::Color(c)) => {
                format = format.set_solid_fill(&xl::ShapeSolidFill::new().set_color(color(c)));
            }
            None => {}
        }
        match (t.line, t.line_width) {
            (Some(Paint::None), _) => format = format.set_no_line(),
            (None, None) => {}
            (line, width) => {
                let mut l = xl::ShapeLine::new();
                if let Some(Paint::Color(c)) = line {
                    l = l.set_color(color(c));
                }
                if let Some(w) = width {
                    l = l.set_width(w);
                }
                format = format.set_line(&l);
            }
        }
        shape = shape.set_format(&format);
    }
    if t.align.is_some() || t.valign.is_some() {
        let mut text = xl::ShapeText::new();
        text = text.set_horizontal_alignment(match t.align {
            Some(HAlign::Center) => xl::ShapeTextHorizontalAlignment::Center,
            Some(HAlign::Right) => xl::ShapeTextHorizontalAlignment::Right,
            Some(HAlign::Left) => xl::ShapeTextHorizontalAlignment::Left,
            _ => xl::ShapeTextHorizontalAlignment::Default,
        });
        text = text.set_vertical_alignment(match t.valign {
            Some(VAlign::Middle) => xl::ShapeTextVerticalAlignment::Middle,
            Some(VAlign::Bottom) => xl::ShapeTextVerticalAlignment::Bottom,
            _ => xl::ShapeTextVerticalAlignment::Top,
        });
        shape = shape.set_text_options(&text);
    }
    if let Some(alt) = &t.alt {
        shape = shape.set_alt_text(alt);
    }
    shape
}

/// Writes the plan as the bytes of an XLSX file.
pub fn write(plan: &Plan) -> Result<Vec<u8>, String> {
    // Should the writer ever change its form, it writes everything itself.
    write_from(plan, bulk::LARGE).or_else(|_| write_from(plan, usize::MAX))
}

/// Writes the workbook. Sheets with that many cells are large.
fn write_from(plan: &Plan, large: usize) -> Result<Vec<u8>, String> {
    let bulk = bulk::Bulk::new(plan, large);
    let (bytes, shades) = shades::with(|| write_inner(plan, &bulk).map_err(|e| e.to_string()));
    post::finish(plan, bytes?, &bulk, &shades)
}

fn write_inner(plan: &Plan, bulk: &bulk::Bulk) -> R<Vec<u8>> {
    let mut wb = xl::Workbook::new();
    let info = &plan.info;
    let serial = plan.created.unwrap_or(FIXED_CREATED);
    let (y, m, d) = crate::date::ymd_from_serial(serial).unwrap_or((2000, 1, 1));
    let (h, min, sec, _) = crate::date::hms_from_serial(serial);
    let created = xl::ExcelDateTime::from_ymd(y.clamp(1900, 9999) as u16, m as u8, d as u8)?
        .and_hms(h as u16, min as u8, f64::from(sec))?;
    let mut props = xl::DocProperties::new().set_creation_datetime(&created);
    if let Some(v) = &info.title {
        props = props.set_title(v);
    }
    if !info.author.0.is_empty() {
        props = props.set_author(info.author.0.join("; "));
    }
    if let Some(v) = &info.subject {
        props = props.set_subject(v);
    }
    if !info.keywords.0.is_empty() {
        props = props.set_keywords(info.keywords.0.join(", "));
    }
    if let Some(v) = &info.comment {
        props = props.set_comment(v);
    }
    if let Some(v) = &info.company {
        props = props.set_company(v);
    }
    if let Some(v) = &info.manager {
        props = props.set_manager(v);
    }
    if let Some(v) = &info.category {
        props = props.set_category(v);
    }
    if let Some(v) = &info.status {
        props = props.set_status(v);
    }
    for (k, v) in &info.custom {
        props = match v {
            serde_json::Value::String(s) => props.set_custom_property(k, s),
            serde_json::Value::Bool(b) => props.set_custom_property(k, *b),
            serde_json::Value::Number(n) => match n.as_i64().and_then(|i| i32::try_from(i).ok()) {
                Some(i) => props.set_custom_property(k, i),
                None => props.set_custom_property(k, n.as_f64().unwrap_or(0.0)),
            },
            _ => props,
        };
    }
    wb.set_properties(&props);

    if plan.theme.body.is_some() {
        let usual = format(&plan.theme, &StyleProps::default());
        wb.set_default_format(&usual, 20, 64)?;
    }
    let mut w = Writer {
        plan,
        bulk,
        formats: Formats {
            plan,
            made: HashMap::new(),
            plain: Plain::new(plan),
            // At the bottom is where cells stand anyway, but for the writer
            // this is a look.
            against: format(&plan.theme, &StyleProps::default()).set_align(xl::FormatAlign::Bottom),
        },
    };
    for si in 0..plan.sheets.len() {
        w.sheet(si, wb.add_worksheet())?;
    }
    for n in &plan.names {
        let name = match n.scope {
            Some(s) => format!(
                "{}!{}",
                crate::addr::quote_sheet(&plan.sheets[s].name),
                n.name
            ),
            None => n.name.clone(),
        };
        wb.define_name(name, &format!("={}", n.formula))?;
    }
    // What a slicer remembers has a name that stands for nothing.
    let caches = plan.sheets.iter().flat_map(|s| &s.slicers);
    for cache in caches.map(|s| &s.cache).collect::<BTreeSet<_>>() {
        wb.define_name(cache.as_str(), "=#N/A")?;
    }
    wb.save_to_buffer()
}

fn plain_range(r: &Range) -> String {
    let a = format!("{}{}", crate::addr::col_name(r.c1), r.r1 + 1);
    if r.area() == 1 {
        a
    } else {
        format!("{a}:{}{}", crate::addr::col_name(r.c2), r.r2 + 1)
    }
}

fn multi_range(ranges: &[Range]) -> String {
    ranges.iter().map(plain_range).collect::<Vec<_>>().join(" ")
}

fn dv_rule(c: &Compare) -> xl::DataValidationRule<xl::Formula> {
    use xl::DataValidationRule as D;
    let f = |s: &String| xl::Formula::new(s);
    match c {
        Compare::Equal(a) => D::EqualTo(f(a)),
        Compare::NotEqual(a) => D::NotEqualTo(f(a)),
        Compare::Greater(a) => D::GreaterThan(f(a)),
        Compare::GreaterEqual(a) => D::GreaterThanOrEqualTo(f(a)),
        Compare::Less(a) => D::LessThan(f(a)),
        Compare::LessEqual(a) => D::LessThanOrEqualTo(f(a)),
        Compare::Between(a, b) => D::Between(f(a), f(b)),
        Compare::NotBetween(a, b) => D::NotBetween(f(a), f(b)),
    }
}

fn cf_rule(c: &Compare) -> xl::ConditionalFormatCellRule<xl::Formula> {
    use xl::ConditionalFormatCellRule as C;
    let f = |s: &String| xl::Formula::new(s);
    match c {
        Compare::Equal(a) => C::EqualTo(f(a)),
        Compare::NotEqual(a) => C::NotEqualTo(f(a)),
        Compare::Greater(a) => C::GreaterThan(f(a)),
        Compare::GreaterEqual(a) => C::GreaterThanOrEqualTo(f(a)),
        Compare::Less(a) => C::LessThan(f(a)),
        Compare::LessEqual(a) => C::LessThanOrEqualTo(f(a)),
        Compare::Between(a, b) => C::Between(f(a), f(b)),
        Compare::NotBetween(a, b) => C::NotBetween(f(a), f(b)),
    }
}

fn icon_type(set: &str) -> xl::ConditionalFormatIconType {
    use xl::ConditionalFormatIconType as I;
    match set {
        "3-arrows-gray" => I::ThreeArrowsGray,
        "3-flags" => I::ThreeFlags,
        "3-traffic-lights" => I::ThreeTrafficLights,
        "3-traffic-lights-rim" => I::ThreeTrafficLightsWithRim,
        "3-signs" => I::ThreeSigns,
        "3-symbols-circled" => I::ThreeSymbolsCircled,
        "3-symbols" => I::ThreeSymbols,
        "3-stars" => I::ThreeStars,
        "3-triangles" => I::ThreeTriangles,
        "4-arrows" => I::FourArrows,
        "4-arrows-gray" => I::FourArrowsGray,
        "4-red-to-black" => I::FourRedToBlack,
        "4-ratings" => I::FourHistograms,
        "4-traffic-lights" => I::FourTrafficLights,
        "5-arrows" => I::FiveArrows,
        "5-arrows-gray" => I::FiveArrowsGray,
        "5-ratings" => I::FiveHistograms,
        "5-quarters" => I::FiveQuadrants,
        "5-boxes" => I::FiveBoxes,
        _ => I::ThreeArrows,
    }
}

/// Adds one conditional format with its ranges and, where it has one, its
/// look.
macro_rules! add_cf {
    ($ws:expr, $c:expr, $fmt:expr, $rule:expr) => {{
        let mut rule = $rule;
        if let Some(f) = $fmt {
            rule = rule.set_format(f);
        }
        if $c.ranges.len() > 1 {
            rule = rule.set_multi_range(multi_range(&$c.ranges));
        }
        let r = $c.ranges[0];
        $ws.add_conditional_format(r.r1, r.c1 as u16, r.r2, r.c2 as u16, &rule)?;
    }};
}

macro_rules! add_cf_plain {
    ($ws:expr, $c:expr, $rule:expr) => {{
        let mut rule = $rule;
        if $c.ranges.len() > 1 {
            rule = rule.set_multi_range(multi_range(&$c.ranges));
        }
        let r = $c.ranges[0];
        $ws.add_conditional_format(r.r1, r.c1 as u16, r.r2, r.c2 as u16, &rule)?;
    }};
}

impl Writer<'_> {
    fn extras(&mut self, si: usize, ws: &mut xl::Worksheet) -> R<()> {
        let plan = self.plan;
        let s = &plan.sheets[si];
        for v in &s.validations {
            let mut dv = xl::DataValidation::new();
            dv = match &v.rule {
                ValidationRule::Any => dv.allow_any_value(),
                ValidationRule::List(items) => dv.allow_list_strings(items)?,
                ValidationRule::ListSource(f) => dv.allow_list_formula(xl::Formula::new(f)),
                ValidationRule::Whole(c) => dv.allow_whole_number_formula(dv_rule(c)),
                ValidationRule::Decimal(c) => dv.allow_decimal_number_formula(dv_rule(c)),
                ValidationRule::Date(c) => dv.allow_date_formula(dv_rule(c)),
                ValidationRule::Time(c) => dv.allow_time_formula(dv_rule(c)),
                ValidationRule::TextLength(c) => dv.allow_text_length_formula(dv_rule(c)),
                ValidationRule::Custom(f) => dv.allow_custom(xl::Formula::new(f)),
            };
            dv = dv.ignore_blank(v.blank).show_dropdown(v.dropdown);
            if let Some((title, text)) = &v.prompt {
                dv = dv.set_input_title(title)?.set_input_message(text)?;
            }
            if let Some((title, text)) = &v.error {
                dv = dv.set_error_title(title)?.set_error_message(text)?;
            }
            dv = dv.set_error_style(match v.error_style {
                ErrorStyle::Stop => xl::DataValidationErrorStyle::Stop,
                ErrorStyle::Warning => xl::DataValidationErrorStyle::Warning,
                ErrorStyle::Information => xl::DataValidationErrorStyle::Information,
            });
            if v.ranges.len() > 1 {
                dv = dv.set_multi_range(multi_range(&v.ranges));
            }
            let r = v.ranges[0];
            ws.add_data_validation(r.r1, r.c1 as u16, r.r2, r.c2 as u16, &dv)?;
        }
        for c in &s.conditional {
            let fmt = (c.style != 0).then(|| self.formats.get(c.style).clone());
            match &c.rule {
                CondRule::Cell(cmp) => add_cf!(
                    ws,
                    c,
                    fmt,
                    xl::ConditionalFormatCell::new().set_rule(cf_rule(cmp))
                ),
                CondRule::Formula(f) => add_cf!(
                    ws,
                    c,
                    fmt,
                    xl::ConditionalFormatFormula::new().set_rule(xl::Formula::new(f))
                ),
                CondRule::Blank { not } => {
                    let rule = xl::ConditionalFormatBlank::new();
                    add_cf!(ws, c, fmt, if *not { rule.invert() } else { rule });
                }
                CondRule::Error { not } => {
                    let rule = xl::ConditionalFormatError::new();
                    add_cf!(ws, c, fmt, if *not { rule.invert() } else { rule });
                }
                CondRule::Duplicate { unique } => {
                    let rule = xl::ConditionalFormatDuplicate::new();
                    add_cf!(ws, c, fmt, if *unique { rule.invert() } else { rule });
                }
                CondRule::Top {
                    count,
                    percent,
                    bottom,
                } => {
                    use xl::ConditionalFormatTopRule as T;
                    let rule = match (bottom, percent) {
                        (false, false) => T::Top(*count),
                        (false, true) => T::TopPercent(*count),
                        (true, false) => T::Bottom(*count),
                        (true, true) => T::BottomPercent(*count),
                    };
                    add_cf!(ws, c, fmt, xl::ConditionalFormatTop::new().set_rule(rule));
                }
                CondRule::Average { above } => {
                    let rule = if *above {
                        xl::ConditionalFormatAverageRule::AboveAverage
                    } else {
                        xl::ConditionalFormatAverageRule::BelowAverage
                    };
                    add_cf!(
                        ws,
                        c,
                        fmt,
                        xl::ConditionalFormatAverage::new().set_rule(rule)
                    );
                }
                CondRule::Text(when, text) => {
                    use xl::ConditionalFormatTextRule as T;
                    let rule = match when {
                        When::NotContains => T::DoesNotContain(text.clone()),
                        When::BeginsWith => T::BeginsWith(text.clone()),
                        When::EndsWith => T::EndsWith(text.clone()),
                        _ => T::Contains(text.clone()),
                    };
                    add_cf!(ws, c, fmt, xl::ConditionalFormatText::new().set_rule(rule));
                }
                CondRule::Date(when) => {
                    use xl::ConditionalFormatDateRule as D;
                    let rule = match when {
                        When::Yesterday => D::Yesterday,
                        When::Tomorrow => D::Tomorrow,
                        When::Last7Days => D::Last7Days,
                        When::LastWeek => D::LastWeek,
                        When::ThisWeek => D::ThisWeek,
                        When::NextWeek => D::NextWeek,
                        When::LastMonth => D::LastMonth,
                        When::ThisMonth => D::ThisMonth,
                        When::NextMonth => D::NextMonth,
                        _ => D::Today,
                    };
                    add_cf!(ws, c, fmt, xl::ConditionalFormatDate::new().set_rule(rule));
                }
                CondRule::Scale(colors) => {
                    if colors.len() == 2 {
                        add_cf_plain!(
                            ws,
                            c,
                            xl::ConditionalFormat2ColorScale::new()
                                .set_minimum_color(color(colors[0]))
                                .set_maximum_color(color(colors[1]))
                        );
                    } else {
                        add_cf_plain!(
                            ws,
                            c,
                            xl::ConditionalFormat3ColorScale::new()
                                .set_minimum_color(color(colors[0]))
                                .set_midpoint_color(color(colors[1]))
                                .set_maximum_color(color(colors[2]))
                        );
                    }
                }
                CondRule::Bar {
                    color: col,
                    negative,
                    solid,
                    only,
                } => {
                    let mut bar = xl::ConditionalFormatDataBar::new()
                        .set_solid_fill(*solid)
                        .set_bar_only(*only);
                    if let Some(col) = col {
                        bar = bar
                            .set_fill_color(color(*col))
                            .set_border_color(color(*col));
                    }
                    if let Some(n) = negative {
                        bar = bar
                            .set_negative_fill_color(color(*n))
                            .set_negative_border_color(color(*n));
                    }
                    add_cf_plain!(ws, c, bar);
                }
                CondRule::Icons { set, reverse, only } => {
                    add_cf_plain!(
                        ws,
                        c,
                        xl::ConditionalFormatIconSet::new()
                            .set_icon_type(icon_type(set))
                            .reverse_icons(*reverse)
                            .show_icons_only(*only)
                    );
                }
            }
        }
        for sp in &s.sparklines {
            let d = sp.data;
            let mut line = xl::Sparkline::new()
                .set_range((
                    plan.sheets[d.sheet].name.as_str(),
                    d.range.r1,
                    d.range.c1 as u16,
                    d.range.r2,
                    d.range.c2 as u16,
                ))
                .set_type(match sp.kind {
                    SparkKind::Line => xl::SparklineType::Line,
                    SparkKind::Column => xl::SparklineType::Column,
                    SparkKind::WinLoss => xl::SparklineType::WinLose,
                })
                .show_markers(sp.marks[0])
                .show_high_point(sp.marks[1])
                .show_low_point(sp.marks[2])
                .show_first_point(sp.marks[3])
                .show_last_point(sp.marks[4])
                .show_negative_points(sp.marks[5])
                .show_axis(sp.axis);
            if let Some(col) = sp.color {
                line = line.set_sparkline_color(color(col));
            }
            if let Some(w) = sp.line_width {
                line = line.set_line_weight(w);
            }
            if sp.same_scale {
                line = line.set_group_max(true).set_group_min(true);
            }
            if sp.at.area() == 1 {
                ws.add_sparkline(sp.at.r1, sp.at.c1 as u16, &line)?;
            } else {
                line = line.set_column_order(sp.by_column);
                ws.add_sparkline_group(
                    sp.at.r1,
                    sp.at.c1 as u16,
                    sp.at.r2,
                    sp.at.c2 as u16,
                    &line,
                )?;
            }
        }
        if let Some(filter) = &s.filter {
            let f = filter.range;
            ws.autofilter(f.r1, f.c1 as u16, f.r2, f.c2 as u16)?;
            // The plan has already hidden the rows that do not pass.
            ws.filter_automatic_off();
            for (col, rule) in &filter.columns {
                let mut cond = xl::FilterCondition::new();
                match rule {
                    FilterRule::List { values, blanks } => {
                        for v in values {
                            cond = cond.add_list_filter(v.as_str());
                        }
                        if *blanks {
                            cond = cond.add_list_blanks_filter();
                        }
                    }
                    FilterRule::NotBlank => {
                        cond = cond.add_custom_filter(xl::FilterCriteria::NotEqualTo, " ");
                    }
                    FilterRule::Custom { first, second, or } => {
                        cond = custom_filter(cond, first);
                        if let Some(second) = second {
                            cond = custom_filter(cond, second);
                            if *or {
                                cond = cond.add_custom_boolean_or();
                            }
                        }
                    }
                }
                ws.filter_column(*col as u16, &cond)?;
            }
        }
        let p = &s.print;
        match p.landscape {
            Some(true) => {
                ws.set_landscape();
            }
            Some(false) => {
                ws.set_portrait();
            }
            None => {}
        }
        if let Some(code) = p.paper {
            ws.set_paper_size(code);
        }
        if let Some(m) = p.margins {
            ws.set_margins(m[0], m[1], m[2], m[3], m[4], m[5]);
        }
        if let Some(sc) = p.scale {
            ws.set_print_scale(sc);
        }
        if let Some((w, h)) = p.fit {
            ws.set_print_fit_to_pages(w, h);
        }
        if let Some(a) = p.area {
            ws.set_print_area(a.r1, a.c1 as u16, a.r2, a.c2 as u16)?;
        }
        if let Some((a, b)) = p.repeat_rows {
            ws.set_repeat_rows(a, b)?;
        }
        if let Some((a, b)) = p.repeat_columns {
            ws.set_repeat_columns(a as u16, b as u16)?;
        }
        if let Some(h) = &p.header {
            ws.set_header(h);
        }
        if let Some(f) = &p.footer {
            ws.set_footer(f);
        }
        if p.gridlines {
            ws.set_print_gridlines(true);
        }
        if p.headings {
            ws.set_print_headings(true);
        }
        if p.center.0 {
            ws.set_print_center_horizontally(true);
        }
        if p.center.1 {
            ws.set_print_center_vertically(true);
        }
        if !p.row_breaks.is_empty() {
            ws.set_page_breaks(&p.row_breaks)?;
        }
        if !p.column_breaks.is_empty() {
            ws.set_vertical_page_breaks(&p.column_breaks)?;
        }
        if let Some(n) = p.first_page {
            ws.set_print_first_page_number(n);
        }
        if p.across_first {
            ws.set_page_order(false);
        }
        if p.black_and_white {
            ws.set_print_black_and_white(true);
        }
        if let Some(pr) = &s.protect {
            let on = |w: &str| pr.allow.iter().any(|a| a == w);
            let options = xl::ProtectionOptions {
                select_locked_cells: on("select-locked"),
                select_unlocked_cells: on("select-unlocked"),
                format_cells: on("format-cells"),
                format_columns: on("format-columns"),
                format_rows: on("format-rows"),
                insert_columns: on("insert-columns"),
                insert_rows: on("insert-rows"),
                insert_links: on("insert-links"),
                delete_columns: on("delete-columns"),
                delete_rows: on("delete-rows"),
                sort: on("sort"),
                use_autofilter: on("filter"),
                use_pivot_tables: on("pivot"),
                edit_scenarios: on("scenarios"),
                edit_objects: on("objects"),
                contents: true,
            };
            if let Some(pw) = &pr.password {
                ws.protect_with_password(pw);
            }
            ws.protect_with_options(&options);
        }
        Ok(())
    }
}
