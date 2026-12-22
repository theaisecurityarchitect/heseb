//! What the writer does not know, added to the file it wrote.

use std::collections::BTreeMap;

use crate::addr::{CellRef, MAX_COLS, MAX_ROWS, Range, quote_sheet};
use crate::book::relationships;
use crate::build::{
    Against, ChartRange, Content, DEGREE, Dash, FilterOp, FilterRule, FilterValue, PivotLabel,
    PivotLine, PivotLineKind, Plan, PlanChart, PlanGroup, PlanPivot, PlanSeries, PlanShape,
    PlanSheet, PlanTable, PlanTheme,
};
use crate::caches::{Caches, Cells, Shown};
use crate::edit::patch::{cell_text, coded, number_text};
use crate::formula::Value;
use crate::formula::functions::pivot::Label;
use crate::model::{ChartKind, Labels, LineEnd, Stacking};
use crate::package::{Package, PackageLimits};
use crate::steps::Steps;
use crate::xml::{escape_attr, escape_text};

/// The width of a column in pixels, from its width in characters.
pub(crate) fn column_pixels(width: f64) -> f64 {
    if width <= 0.0 {
        0.0
    } else if width < 1.0 {
        (width * 12.0).round()
    } else {
        (width * 7.0).round() + 5.0
    }
}

/// How far the split is from the corner of the window, in twentieths of a
/// point, with the headings of rows and columns.
fn split_at(s: &PlanSheet) -> (u32, u32) {
    let mut width = 0.0;
    for c in 0..s.split.columns {
        let col = s.columns.get(&c);
        if !col.is_some_and(|c| c.hidden) {
            width += col.and_then(|c| c.width).map_or(64.0, column_pixels);
        }
    }
    let mut height = 0.0;
    for r in 0..s.split.rows {
        let row = s.rows.get(&r);
        if !row.is_some_and(|r| r.hidden) {
            height += row.and_then(|r| r.height).unwrap_or(15.0);
        }
    }
    let x = if s.split.columns == 0 {
        0.0
    } else {
        width * 15.0 + 390.0
    };
    let y = if s.split.rows == 0 {
        0.0
    } else {
        height * 20.0 + 300.0
    };
    (x as u32, y as u32)
}

fn pane(s: &PlanSheet, xml: &str) -> Result<String, String> {
    let lost = || "the split of the window found no place in the sheet".to_owned();
    let start = xml.find("<pane ").ok_or_else(lost)?;
    let end = start + xml[start..].find("/>").ok_or_else(lost)? + 2;
    let (x, y) = split_at(s);
    let first = CellRef::new(s.split.rows, s.split.columns);
    let active = match (x, y) {
        (0, _) => "bottomLeft",
        (_, 0) => "topRight",
        _ => "bottomRight",
    };
    let mut tag = String::from("<pane");
    if x > 0 {
        tag.push_str(&format!(" xSplit=\"{x}\""));
    }
    if y > 0 {
        tag.push_str(&format!(" ySplit=\"{y}\""));
    }
    tag.push_str(&format!(
        " topLeftCell=\"{first}\" activePane=\"{active}\"/>"
    ));
    Ok(format!("{}{tag}{}", &xml[..start], &xml[end..]))
}

/// Puts `new` between two marks, the first time they occur after `from`.
fn between(xml: &str, from: &str, open: &str, close: &str, new: &str) -> Result<String, String> {
    let find = || {
        let base = xml.find(from)?;
        let a = base + xml[base..].find(open)? + open.len();
        let b = a + xml[a..].find(close)?;
        Some((a, b))
    };
    let (a, b) = find().ok_or("the theme has an unknown form")?;
    Ok(format!("{}{new}{}", &xml[..a], &xml[b..]))
}

fn theme(t: &PlanTheme, mut xml: String) -> Result<String, String> {
    let name = escape_attr(t.name.as_deref().unwrap_or("Custom")).into_owned();
    xml = between(&xml, "<a:theme ", " name=\"", "\"", &name)?;
    if !t.colors.is_empty() {
        xml = between(&xml, "<a:clrScheme ", "name=\"", "\"", &name)?;
    }
    for (element, [r, g, b]) in &t.colors {
        xml = between(
            &xml,
            "<a:clrScheme ",
            &format!("<a:{element}>"),
            &format!("</a:{element}>"),
            &format!("<a:srgbClr val=\"{r:02X}{g:02X}{b:02X}\"/>"),
        )?;
    }
    if t.heading.is_some() || t.body.is_some() {
        xml = between(&xml, "<a:fontScheme ", "name=\"", "\"", &name)?;
    }
    for (part, font) in [("<a:majorFont>", &t.heading), ("<a:minorFont>", &t.body)] {
        if let Some(font) = font {
            xml = between(&xml, part, "<a:latin typeface=\"", "\"", &escape_attr(font))?;
        }
    }
    Ok(xml)
}

fn custom(out: &mut String, (op, value): &(FilterOp, FilterValue)) {
    let operator = match op {
        FilterOp::NotEqual | FilterOp::NotContains | FilterOp::NotBegins | FilterOp::NotEnds => {
            " operator=\"notEqual\""
        }
        FilterOp::Greater => " operator=\"greaterThan\"",
        FilterOp::GreaterEqual => " operator=\"greaterThanOrEqual\"",
        FilterOp::Less => " operator=\"lessThan\"",
        FilterOp::LessEqual => " operator=\"lessThanOrEqual\"",
        _ => "",
    };
    let value = match value {
        FilterValue::Number(n) => number_text(*n),
        FilterValue::Text(t) => {
            let t = super::literal(t);
            match op {
                FilterOp::Contains | FilterOp::NotContains => format!("*{t}*"),
                FilterOp::Begins | FilterOp::NotBegins => format!("{t}*"),
                FilterOp::Ends | FilterOp::NotEnds => format!("*{t}"),
                _ => t,
            }
        }
    };
    out.push_str(&format!(
        "<customFilter{operator} val=\"{}\"/>",
        escape_attr(&value)
    ));
}

fn rule(out: &mut String, column: u32, rule: &FilterRule) {
    out.push_str(&format!("<filterColumn colId=\"{column}\">"));
    match rule {
        FilterRule::List { values, blanks } => {
            out.push_str(if *blanks {
                "<filters blank=\"1\">"
            } else {
                "<filters>"
            });
            for v in values {
                out.push_str(&format!("<filter val=\"{}\"/>", escape_attr(v)));
            }
            out.push_str("</filters>");
        }
        FilterRule::NotBlank => {
            out.push_str(
                "<customFilters><customFilter operator=\"notEqual\" val=\" \"/></customFilters>",
            );
        }
        FilterRule::Custom { first, second, or } => {
            out.push_str(if second.is_some() && !or {
                "<customFilters and=\"1\">"
            } else {
                "<customFilters>"
            });
            custom(out, first);
            if let Some(second) = second {
                custom(out, second);
            }
            out.push_str("</customFilters>");
        }
    }
    out.push_str("</filterColumn>");
}

/// The conditions of a table's filter, and what its rows are sorted by.
fn table(t: &PlanTable, xml: &str) -> Result<String, String> {
    let lost = || format!("the table \"{}\" was written in an unknown form", t.name);
    if !xml.contains(&format!(" displayName=\"{}\"", escape_attr(&t.name))) {
        return Err(lost());
    }
    let columns = xml.find("<tableColumns").ok_or_else(lost)?;
    let mut filter = String::new();
    if !t.rules.is_empty() {
        for (column, r) in &t.rules {
            rule(&mut filter, *column, r);
        }
    }
    let mut sort = String::new();
    if !t.sort.is_empty() {
        let r1 = t.range.r1 + u32::from(t.header);
        let r2 = t.range.r2 - u32::from(t.totals);
        let area = |c1: u32, c2: u32| format!("{}:{}", CellRef::new(r1, c1), CellRef::new(r2, c2));
        sort.push_str(&format!(
            "<sortState ref=\"{}\">",
            area(t.range.c1, t.range.c2)
        ));
        for (column, descending) in &t.sort {
            let c = t.range.c1 + column;
            sort.push_str(&format!(
                "<sortCondition{} ref=\"{}\"/>",
                if *descending { " descending=\"1\"" } else { "" },
                area(c, c)
            ));
        }
        sort.push_str("</sortState>");
    }
    let head = &xml[..columns];
    let head = if filter.is_empty() {
        head.to_owned()
    } else {
        let start = head.find("<autoFilter ").ok_or_else(lost)?;
        let end = start + head[start..].find("/>").ok_or_else(lost)?;
        format!("{}>{filter}</autoFilter>{}", &head[..end], &head[end + 2..])
    };
    Ok(format!("{head}{sort}{}", &xml[columns..]))
}

/// The series of a chart in the order the writer puts them: those of the
/// chart's own kind before the others, and in each the first axis before the
/// second.
fn series_in_order(c: &PlanChart) -> Vec<&PlanSeries> {
    let mut out: Vec<&PlanSeries> = c.series.iter().collect();
    out.sort_by_key(|s| (s.kind.is_some(), s.secondary));
    out
}

fn labels_of<'a>(c: &'a PlanChart, s: &'a PlanSeries) -> Option<&'a Labels> {
    s.labels.as_ref().or(c.labels.as_ref())
}

/// Whether the writer shows the value although only something else was
/// asked for.
fn value_unasked(l: &Labels) -> bool {
    (l.series || l.size) && !(l.value || l.category || l.percent)
}

/// The sizes of bubbles: the cells, and the numbers in them.
fn sizes(plan: &Plan, r: ChartRange) -> String {
    let sheet = &plan.sheets[r.sheet];
    let mut out = format!(
        "<c:bubbleSize><c:numRef><c:f>{}!{}</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val=\"{}\"/>",
        escape_text(&quote_sheet(&sheet.name)),
        r.range.absolute(),
        r.range.area()
    );
    let last = sheet.cells.keys().next_back().map_or(0, |k| k.0);
    let mut i = 0u64;
    for row in r.range.r1..=r.range.r2.min(last) {
        for col in r.range.c1..=r.range.c2 {
            let value = match sheet.cells.get(&(row, col)).map(|c| &c.content) {
                None | Some(Content::Blank) => None,
                Some(Content::Number(n)) => Some(*n),
                Some(Content::Spilled(Value::Num(n))) => Some(*n),
                Some(Content::Formula(f)) => match &f.result {
                    Some(Value::Num(n)) => Some(*n),
                    _ => Some(0.0),
                },
                // Excel takes anything else for zero.
                Some(_) => Some(0.0),
            };
            if let Some(v) = value {
                out.push_str(&format!(
                    "<c:pt idx=\"{i}\"><c:v>{}</c:v></c:pt>",
                    number_text(v)
                ));
            }
            i += 1;
        }
    }
    out.push_str("</c:numCache></c:numRef></c:bubbleSize><c:bubble3D val=\"0\"/>");
    out
}

/// Takes out the first element from `open` to `close`.
fn without(xml: &mut String, open: &str, close: &str) {
    if let Some(a) = xml.find(open) {
        if let Some(b) = xml[a..].find(close) {
            xml.replace_range(a..a + b + close.len(), "");
        }
    }
}

/// One series: the labels as they were asked for, and points made bubbles.
fn chart_series(plan: &Plan, c: &PlanChart, s: &PlanSeries, xml: &str) -> Option<String> {
    let mut xml = xml.to_owned();
    if let Some(l) = labels_of(c, s) {
        let a = xml.find("<c:dLbls>")?;
        let b = a + xml[a..].find("</c:dLbls>")?;
        let mut labels = xml[a..b].to_owned();
        if value_unasked(l) {
            without(&mut labels, "<c:showVal ", "/>");
        }
        // What is not said is shown by some programs and not by others.
        let mut shown = String::new();
        let size = if l.size { "1" } else { "0" };
        for part in ["LegendKey", "Val", "CatName", "SerName", "Percent"] {
            let open = format!("<c:show{part} val=\"");
            let on = labels.contains(&format!("{open}1\""));
            without(&mut labels, &open, "/>");
            shown.push_str(&format!("{open}{}\"/>", u8::from(on)));
        }
        shown.push_str(&format!("<c:showBubbleSize val=\"{size}\"/>"));
        let after = ["<c:separator>", "<c:showLeaderLines "];
        let at = after.iter().filter_map(|p| labels.find(p)).min();
        labels.insert_str(at.unwrap_or(labels.len()), &shown);
        xml.replace_range(a..b, &labels);
    }
    if c.kind == ChartKind::Bubble {
        let shape = xml.find("</c:spPr>")? + "</c:spPr>".len();
        xml.insert_str(shape, "<c:invertIfNegative val=\"0\"/>");
        let y = xml.rfind("</c:yVal>")? + "</c:yVal>".len();
        xml.insert_str(y, &sizes(plan, s.sizes?));
    }
    // A line that does not say whether it is smoothed is straight in Excel and
    // smoothed in Numbers.
    let kind = s.kind.unwrap_or(c.kind);
    let has_lines = matches!(
        kind,
        ChartKind::Line | ChartKind::Scatter | ChartKind::Stock
    );
    if has_lines && !xml.contains("<c:smooth ") {
        let end = xml.rfind("</c:ser>")?;
        xml.insert_str(end, "<c:smooth val=\"0\"/>");
    }
    Some(xml)
}

/// The number format of the first cell of a range that is there. It is looked
/// for among the first only.
fn format_at(plan: &Plan, r: ChartRange) -> Option<&str> {
    let cells = &plan.sheets[r.sheet].cells;
    let rows = r.range.r1..=r.range.r2;
    let mut places = rows.flat_map(|row| (r.range.c1..=r.range.c2).map(move |c| (row, c)));
    let cell = places.by_ref().take(1000).find_map(|at| cells.get(&at))?;
    plan.styles.get(cell.style as usize)?.format.as_deref()
}

/// Axes that take the format of their cells name it as well: not every
/// program looks it up there.
fn axis_formats(plan: &Plan, c: &PlanChart, xml: &mut String) {
    const LINKED: &str = "<c:numFmt formatCode=\"General\" sourceLinked=\"1\"/>";
    if matches!(c.kind, ChartKind::Scatter | ChartKind::Bubble) {
        return;
    }
    let values = |second: bool| {
        let s = c.series.iter().find(|s| s.secondary == second)?;
        format_at(plan, s.values)
    };
    let names = c.series.iter().find_map(|s| s.categories);
    let names = names.and_then(|r| format_at(plan, r));
    let mut seen = 0;
    let mut at = 0;
    while let Some(found) = xml[at..].find("Ax><c:axId ") {
        let start = at + found;
        let next = xml[start + 2..].find("Ax><c:axId ");
        let end = next.map_or(xml.len(), |n| start + 2 + n);
        let of_values = xml[..start].ends_with("<c:val");
        let code = if of_values {
            seen += 1;
            if c.stacked == Stacking::Percent {
                None
            } else {
                values(seen == 2)
            }
        } else {
            names
        };
        at = start + 2;
        if let (Some(code), Some(n)) = (code, xml[start..end].find(LINKED)) {
            let new = format!(
                "<c:numFmt formatCode=\"{}\" sourceLinked=\"1\"/>",
                escape_attr(&crate::numfmt::as_stored(code))
            );
            xml.replace_range(start + n..start + n + LINKED.len(), &new);
        }
    }
}

fn chart(plan: &Plan, c: &PlanChart, xml: &str) -> Result<String, String> {
    const OPEN: &str = "<c:ser>";
    const CLOSE: &str = "</c:ser>";
    let lost = || "a chart was written in an unknown form".to_owned();
    let mut out = String::with_capacity(xml.len() + 1024);
    let mut rest = xml;
    for s in series_in_order(c) {
        let a = rest.find(OPEN).ok_or_else(lost)?;
        let b = a + rest[a..].find(CLOSE).ok_or_else(lost)? + CLOSE.len();
        out.push_str(&rest[..a]);
        out.push_str(&chart_series(plan, c, s, &rest[a..b]).ok_or_else(lost)?);
        rest = &rest[b..];
    }
    if rest.contains(OPEN) {
        return Err(lost());
    }
    out.push_str(rest);
    axis_formats(plan, c, &mut out);
    if c.kind == ChartKind::Bubble {
        // Texts cannot hold these marks: their < is escaped.
        let style = "<c:scatterStyle val=\"lineMarker\"/>";
        if !out.contains(style) {
            return Err(lost());
        }
        out = out
            .replace(style, "<c:varyColors val=\"0\"/>")
            .replace("<c:scatterChart>", "<c:bubbleChart>")
            .replace("</c:scatterChart>", "</c:bubbleChart>")
            .replace(
                "</c:ser><c:axId ",
                &format!(
                    "</c:ser><c:bubbleScale val=\"{}\"/><c:showNegBubbles val=\"{}\"/><c:axId ",
                    c.bubbles.0,
                    u8::from(c.bubbles.1)
                ),
            );
    }
    Ok(short_numbers(&out))
}

/// Writes the limits of axes with an exponent where they are long without:
/// Excel cannot read hundreds of noughts. Texts cannot hold the quotes.
fn short_numbers(xml: &str) -> String {
    const OPEN: &str = " val=\"";
    let mut out = String::with_capacity(xml.len());
    for (i, part) in xml.split(OPEN).enumerate() {
        if i > 0 {
            out.push_str(OPEN);
        }
        let end = part.find('"').unwrap_or(0);
        let digits = |b: u8| b.is_ascii_digit() || matches!(b, b'.' | b'-');
        let long = end > 21 && part[..end].bytes().all(digits);
        match part[..end].parse() {
            Ok(n) if i > 0 && long => {
                out.push_str(&number_text(n));
                out.push_str(&part[end..]);
            }
            _ => out.push_str(part),
        }
    }
    out
}

/// Where the columns and rows of a sheet start, in pixels.
struct Grid {
    cols: Steps,
    rows: Steps,
}

impl Grid {
    fn new(s: &PlanSheet) -> Self {
        let cols = s.columns.iter().map(|(at, col)| {
            let size = match col.width {
                _ if col.hidden => 0.0,
                Some(w) => column_pixels(w),
                None => 64.0,
            };
            (*at, size)
        });
        let rows = s.rows.iter().map(|(at, row)| {
            let size = match row.height {
                _ if row.hidden => 0.0,
                Some(h) => h / 0.75,
                None => 20.0,
            };
            (*at, size)
        });
        Self {
            cols: Steps::new(64.0, cols),
            rows: Steps::new(20.0, rows),
        }
    }

    /// The top left corner of a cell.
    fn corner(&self, c: CellRef) -> (f64, f64) {
        (self.cols.start(c.col), self.rows.start(c.row))
    }
}

/// The number inside the first element of a name in a piece of XML.
fn number_in(xml: &str, name: &str) -> Option<u64> {
    let open = format!("<xdr:{name}>");
    let a = xml.find(&open)? + open.len();
    let b = a + xml[a..].find('<')?;
    xml[a..b].parse().ok()
}

/// A text box as the writer wrote it, made the shape it stands for.
fn shape(grid: &Grid, p: &PlanShape, anchor: &str) -> Option<String> {
    let mut xml = anchor.to_owned();
    let mut swap = |from: &str, to: &str| -> Option<()> {
        let at = xml.find(from)?;
        xml.replace_range(at..at + from.len(), to);
        Some(())
    };
    let is_line = p.preset == "line";
    swap("<xdr:cNvSpPr txBox=\"1\"/>", "<xdr:cNvSpPr/>")?;
    swap(
        " name=\"TextBox ",
        if is_line {
            " name=\"Line "
        } else {
            " name=\"Shape "
        },
    )?;
    swap(
        "<a:prstGeom prst=\"rect\"><a:avLst/>",
        &if p.pill {
            "<a:prstGeom prst=\"roundRect\"><a:avLst><a:gd name=\"adj\" fmla=\"val 50000\"/></a:avLst>"
                .to_owned()
        } else {
            format!("<a:prstGeom prst=\"{}\"><a:avLst/>", p.preset)
        },
    )?;
    let mut flips = String::new();
    if p.turn > 0 {
        flips.push_str(&format!(" rot=\"{}\"", p.turn));
    }
    if p.flip_h {
        flips.push_str(" flipH=\"1\"");
    }
    if p.flip_v {
        flips.push_str(" flipV=\"1\"");
    }
    swap("<a:xfrm>", &format!("<a:xfrm{flips}>"))?;
    let mut tail = String::new();
    match p.dash {
        Dash::Solid => {}
        Dash::Dotted => tail.push_str("<a:prstDash val=\"sysDot\"/>"),
        Dash::Dashed => tail.push_str("<a:prstDash val=\"dash\"/>"),
        Dash::DashDotted => tail.push_str("<a:prstDash val=\"dashDot\"/>"),
        Dash::LongDashed => tail.push_str("<a:prstDash val=\"lgDash\"/>"),
    }
    for (element, end) in [("headEnd", p.start), ("tailEnd", p.end)] {
        let kind = match end {
            LineEnd::None => continue,
            LineEnd::Arrow => "arrow",
            LineEnd::Triangle => "triangle",
            LineEnd::Circle => "oval",
            LineEnd::Diamond => "diamond",
        };
        tail.push_str(&format!("<a:{element} type=\"{kind}\"/>"));
    }
    swap("</a:ln>", &format!("{tail}</a:ln>"))?;
    const PIXEL: u64 = 9525;
    let mut put = |open: &str, close: &str, new: &str| -> Option<()> {
        let a = xml.find(open)?;
        let b = a + xml[a..].find(close)? + close.len();
        xml.replace_range(a..b, new);
        Some(())
    };
    let corner = |name: &str, col: u64, x: u64, row: u64, y: u64| {
        format!(
            "<xdr:{name}><xdr:col>{col}</xdr:col><xdr:colOff>{x}</xdr:colOff><xdr:row>{row}</xdr:row><xdr:rowOff>{y}</xdr:rowOff></xdr:{name}>"
        )
    };
    if let Some(to) = p.to {
        // From the corner of one cell to that of another, whatever else
        // stands there and whether or not the cells are shown.
        let from = p.body.at;
        let (x, y) = grid.corner(from);
        let (x2, y2) = grid.corner(to);
        let emu = |v: f64| (v * PIXEL as f64).round() as u64;
        let at = |name: &str, c: CellRef| corner(name, c.col.into(), 0, c.row.into(), 0);
        put("<xdr:from>", "</xdr:from>", &at("from", from))?;
        put("<xdr:to>", "</xdr:to>", &at("to", to))?;
        put(
            "<a:off ",
            "/>",
            &format!("<a:off x=\"{}\" y=\"{}\"/>", emu(x), emu(y)),
        )?;
        put(
            "<a:ext ",
            "/>",
            &format!("<a:ext cx=\"{}\" cy=\"{}\"/>", emu(x2 - x), emu(y2 - y)),
        )?;
    } else if is_line {
        // The writer has a smallest size; a line may be smaller.
        let a = anchor.find("<xdr:from>")?;
        let from = &anchor[a..anchor.find("<xdr:to>")?];
        let end = |cell: &str, off: &str, size: u32, steps: &Steps, count: u32| {
            let (n, more) = (number_in(from, cell)?, number_in(from, off)?);
            let start = steps.start(u32::try_from(n).ok()?) + more as f64 / PIXEL as f64;
            let place = start + f64::from(size);
            let last = steps.at(place, count);
            let more = (place - steps.start(last)) * PIXEL as f64;
            Some((u64::from(last), more.round() as u64))
        };
        let (w, h) = (p.body.width, p.body.height);
        let (col, x) = end("col", "colOff", w, &grid.cols, MAX_COLS)?;
        let (row, y) = end("row", "rowOff", h, &grid.rows, MAX_ROWS)?;
        put("<xdr:to>", "</xdr:to>", &corner("to", col, x, row, y))?;
        let (w, h) = (u64::from(w) * PIXEL, u64::from(h) * PIXEL);
        put("<a:ext ", "/>", &format!("<a:ext cx=\"{w}\" cy=\"{h}\"/>"))?;
    }
    if p.turn > 0 {
        // The corners are those of the shape before it is turned. If it lies
        // rather on its side, they are those it has after a quarter turn,
        // around the same middle.
        let a = anchor.find("<xdr:from>")?;
        let from = &anchor[a..anchor.find("<xdr:to>")?];
        let start = |cell: &str, off: &str, steps: &Steps| {
            let n = u32::try_from(number_in(from, cell)?).ok()?;
            Some(steps.start(n) + number_in(from, off)? as f64 / PIXEL as f64)
        };
        let (w, h) = (f64::from(p.body.width), f64::from(p.body.height));
        let mut x = start("col", "colOff", &grid.cols)?;
        let mut y = start("row", "rowOff", &grid.rows)?;
        let eighth = p.turn / (45 * DEGREE);
        if matches!(eighth, 1 | 2 | 5 | 6) {
            let (left, top) = (x + (w - h) / 2.0, y + (h - w) / 2.0);
            // Nothing stands outside the sheet: there it is moved in.
            (x, y) = (x + (left.max(0.0) - left), y + (top.max(0.0) - top));
            let (left, top) = (left.max(0.0), top.max(0.0));
            let at = |name: &str, x: f64, y: f64| {
                let (col, row) = (grid.cols.at(x, MAX_COLS), grid.rows.at(y, MAX_ROWS));
                let off = |v: f64| (v * PIXEL as f64).round() as u64;
                let (dx, dy) = (x - grid.cols.start(col), y - grid.rows.start(row));
                corner(name, col.into(), off(dx), row.into(), off(dy))
            };
            put("<xdr:from>", "</xdr:from>", &at("from", left, top))?;
            put("<xdr:to>", "</xdr:to>", &at("to", left + h, top + w))?;
        }
        let emu = |v: f64| (v * PIXEL as f64).round() as i64;
        put(
            "<a:off ",
            "/>",
            &format!("<a:off x=\"{}\" y=\"{}\"/>", emu(x), emu(y)),
        )?;
    }
    if is_line {
        let a = xml.find("<xdr:txBody>")?;
        let b = xml.find("</xdr:txBody>")? + "</xdr:txBody>".len();
        xml.replace_range(a..b, "");
    }
    Some(xml)
}

/// The drawing of a sheet, with its shapes.
///
/// `n` is the number of charts of the newer kinds written before; those of this
/// sheet are given back in their order.
fn drawing<'p>(
    s: &'p PlanSheet,
    n: usize,
    xml: &str,
) -> Result<(String, Vec<&'p crate::build::PlanNewChart>), String> {
    const OPEN: &str = "<xdr:twoCellAnchor";
    const CLOSE: &str = "</xdr:twoCellAnchor>";
    let lost = || "a shape was written in an unknown form".to_owned();
    let grid = Grid::new(s);
    let mut waiting = super::boxes(s).into_iter();
    let mut charts = Vec::new();
    let mut out = String::with_capacity(xml.len() + 1024);
    let mut rest = xml;
    while let Some(a) = rest.find(OPEN) {
        let b = a + rest[a..].find(CLOSE).ok_or_else(lost)? + CLOSE.len();
        out.push_str(&rest[..a]);
        let anchor = &rest[a..b];
        // Charts and pictures stand in the same list.
        let floats = if anchor.contains("<xdr:sp ") {
            waiting.next().ok_or_else(lost)?.2
        } else {
            super::Floats::Box
        };
        match floats {
            super::Floats::Shape(p) => {
                out.push_str(&shape(&grid, p, anchor).ok_or_else(lost)?);
            }
            super::Floats::Slicer(p) => {
                out.push_str(&super::slicers::anchor(p, anchor).ok_or_else(lost)?);
            }
            super::Floats::Chart(c) => {
                charts.push(c);
                let n = n + charts.len();
                out.push_str(&super::newer::anchor(c, n, anchor).ok_or_else(lost)?);
            }
            super::Floats::Box => out.push_str(anchor),
        }
        rest = &rest[b..];
    }
    if waiting.next().is_some() {
        return Err(lost());
    }
    out.push_str(rest);
    Ok((out, charts))
}

/// A pivot table that says which cells it fills.
fn pivot(p: &PlanPivot, body: Range, xml: &str) -> Result<String, String> {
    let lost = || "a pivot table was written in an unknown form".to_owned();
    let cells = format!("{}:{}", body.first(), body.last());
    let first = p
        .first_number()
        .map_or(0, |at| at.col - body.c1)
        .to_string();
    let mut set = vec![("ref", cells.as_str()), ("firstDataCol", first.as_str())];
    if p.columns.is_empty() && p.values.len() == 1 {
        // The heading of the value stands in one row with the others.
        set.extend([("firstHeaderRow", "0"), ("firstDataRow", "1")]);
    }
    let mut xml = crate::edit::patch::set_attributes(xml, 1, "location", &set)
        .ok()
        .flatten()
        .ok_or_else(lost)?;
    let Some(shape) = &p.shape else {
        return Ok(xml);
    };
    // The labels of each field, in the order shown.
    let mut fields: Vec<&[PivotLabel]> = vec![&[]; p.fields.len()];
    for (i, labels) in &shape.labels {
        fields[*i] = labels;
    }
    let open = "<pivotField ";
    let mut parts = xml.split(open);
    let mut out = parts.next().unwrap_or_default().to_owned();
    for (i, part) in parts.enumerate() {
        out.push_str(open);
        let labels = fields.get(i).copied().ok_or_else(lost)?;
        if labels.is_empty() {
            out.push_str(part);
            continue;
        }
        let usual = "<items count=\"1\"><item t=\"default\"/></items>";
        let hidden = labels.iter().any(|l| l.hidden);
        let (before, after, close) = match part.split_once(usual) {
            Some((before, after)) => (before.to_owned(), after, ""),
            // A field that stands nowhere but has a slicer.
            None => {
                let (before, after) = part.split_once("/>").ok_or_else(lost)?;
                (format!("{before}>"), after, "</pivotField>")
            }
        };
        if hidden && before.contains("axis=\"axisPage\"") {
            out.push_str("multipleItemSelectionAllowed=\"1\" ");
        }
        if all_dates(labels) {
            out.push_str("numFmtId=\"14\" ");
        }
        out.push_str(&before);
        out.push_str(&format!("<items count=\"{}\">", labels.len() + 1));
        for l in labels {
            let hidden = if l.hidden { "h=\"1\" " } else { "" };
            out.push_str(&format!("<item {hidden}x=\"{}\"/>", l.found));
        }
        out.push_str("<item t=\"default\"/></items>");
        out.push_str(close);
        out.push_str(after);
    }
    xml = out;
    for (name, some, lines, values) in [
        ("rowItems", !p.rows.is_empty(), &shape.rows, 1),
        (
            "colItems",
            !p.columns.is_empty(),
            &shape.columns,
            p.values.len(),
        ),
    ] {
        // Without fields there is one line, or one for each value.
        if some {
            let (a, b) = (format!("<{name} "), format!("</{name}>"));
            let place = match xml.find(&a) {
                Some(a) => a..a + xml[a..].find(&b).ok_or_else(lost)? + b.len(),
                // The writer leaves the list out where there are no totals.
                None => {
                    let fields = format!("</{}>", name.replace("Items", "Fields"));
                    let end = xml.find(&fields).ok_or_else(lost)? + fields.len();
                    end..end
                }
            };
            // A list has at least one line; where nothing is left, there is
            // no list.
            let list = match lines.is_empty() {
                true => String::new(),
                false => pivot_lines(name, lines, values),
            };
            xml.replace_range(place, &list);
        }
    }
    Ok(xml)
}

/// The fields of a pivot table with groups, which the writer does not know.
fn lay_out(p: &PlanPivot, xml: &str) -> Result<String, String> {
    use crate::model::PivotLayout as L;
    let lost = || "a pivot table was written in an unknown form".to_owned();
    let place = |name: &String| p.fields.iter().position(|f| f == name);
    let places = |list: &[String]| list.iter().filter_map(place).collect::<Vec<_>>();
    let (rows, columns, filters) = (places(&p.rows), places(&p.columns), places(&p.filters));
    let summed: Vec<usize> = p.values.iter().filter_map(|v| place(&v.field)).collect();
    let calculated = |f: usize| p.calcs.iter().any(|c| c.field == f);
    let mut out = format!("<pivotFields count=\"{}\">", p.fields.len());
    for f in 0..p.fields.len() {
        out.push_str("<pivotField");
        let axis = if rows.contains(&f) {
            Some("axisRow")
        } else if columns.contains(&f) {
            Some("axisCol")
        } else if filters.contains(&f) {
            Some("axisPage")
        } else {
            None
        };
        if let Some(a) = axis {
            out.push_str(&format!(" axis=\"{a}\""));
        }
        if summed.contains(&f) {
            out.push_str(" dataField=\"1\"");
        }
        match p.layout {
            L::Compact => {}
            L::Outline => out.push_str(" compact=\"0\""),
            L::Tabular => out.push_str(" compact=\"0\" outline=\"0\""),
        }
        if calculated(f) {
            // It is only summed up, and has no labels.
            out.push_str(" dragToRow=\"0\" dragToCol=\"0\" dragToPage=\"0\" showAll=\"0\" defaultSubtotal=\"0\"/>");
            continue;
        }
        out.push_str(" showAll=\"0\"");
        match axis {
            Some(_) => {
                out.push_str("><items count=\"1\"><item t=\"default\"/></items></pivotField>")
            }
            None => out.push_str("/>"),
        }
    }
    out.push_str("</pivotFields>");
    let list = |name: &str, all: &[usize], more: bool| {
        let mut out = format!("<{name} count=\"{}\">", all.len() + usize::from(more));
        for f in all {
            out.push_str(&format!("<field x=\"{f}\"/>"));
        }
        if more {
            out.push_str("<field x=\"-2\"/>");
        }
        out.push_str(&format!("</{name}>"));
        out
    };
    if !rows.is_empty() {
        out.push_str(&list("rowFields", &rows, false));
    }
    let start = xml.find("<pivotFields ").ok_or_else(lost)?;
    let end = xml.find("</pivotFields>").ok_or_else(lost)? + "</pivotFields>".len();
    let mut xml = format!("{}{out}{}", &xml[..start], &xml[end..]);
    // The writer knew of the values only.
    let several = p.values.len() > 1;
    let fields = match (columns.is_empty(), several) {
        (true, false) => String::new(),
        _ => list("colFields", &columns, several),
    };
    if let Some(at) = xml.find("<colFields ") {
        let end = xml[at..].find("</colFields>").ok_or_else(lost)? + at + 12;
        xml.replace_range(at..end, &fields);
    } else {
        let at = xml
            .find("<colItems ")
            .or_else(|| xml.find("<dataFields "))
            .ok_or_else(lost)?;
        xml.insert_str(at, &fields);
    }
    if !filters.is_empty() {
        let mut pages = format!("<pageFields count=\"{}\">", filters.len());
        for f in &filters {
            pages.push_str(&format!("<pageField fld=\"{f}\" hier=\"-1\"/>"));
        }
        pages.push_str("</pageFields>");
        let at = xml.find("<dataFields ").ok_or_else(lost)?;
        xml.insert_str(at, &pages);
    }
    // Where the table begins, as the writer says it.
    let first_data_row = format!("{}", 1 + columns.len() + usize::from(several));
    let first_col = match (rows.is_empty() && columns.is_empty(), p.layout) {
        (true, _) => 0,
        (false, L::Compact) => 1,
        (false, _) => rows.len().max(1),
    }
    .to_string();
    let pages = filters.len().to_string();
    let mut set = vec![
        ("firstHeaderRow", "1"),
        ("firstDataRow", first_data_row.as_str()),
        ("firstDataCol", first_col.as_str()),
    ];
    if !filters.is_empty() {
        set.extend([("rowPageCount", pages.as_str()), ("colPageCount", "1")]);
    }
    let xml = crate::edit::patch::set_attributes(&xml, 1, "location", &set)
        .ok()
        .flatten()
        .ok_or_else(lost)?;
    // The writer was told of a column in place of each calculated field.
    let mut parts = xml.split("<dataField ");
    let mut out = parts.next().unwrap_or_default().to_owned();
    for (part, v) in parts.zip(&p.values) {
        out.push_str("<dataField ");
        match v.calc.as_ref() {
            Some(c) => {
                let (head, rest) = part.split_once(" fld=\"").ok_or_else(lost)?;
                let (_, rest) = rest.split_once('"').ok_or_else(lost)?;
                out.push_str(&format!("{head} fld=\"{}\"{rest}", c.field));
            }
            None => out.push_str(part),
        }
    }
    Ok(out)
}

/// The groups of a field of the source of a pivot table.
fn field_group(g: &PlanGroup) -> String {
    use crate::build::GroupBy;
    let mut range = String::from("<rangePr");
    if !g.auto[0] {
        range.push_str(" autoStart=\"0\"");
    }
    if !g.auto[1] {
        range.push_str(" autoEnd=\"0\"");
    }
    match g.by {
        GroupBy::Steps(n) => {
            range.push_str(&format!(
                " startNum=\"{}\" endNum=\"{}\"",
                number_text(g.start),
                number_text(g.end)
            ));
            if n != 1.0 {
                range.push_str(&format!(" groupInterval=\"{}\"", number_text(n)));
            }
        }
        GroupBy::Days(_) | GroupBy::Unit(_) => {
            let by = match g.by {
                GroupBy::Unit(u) => u.as_str(),
                _ => "days",
            };
            range.push_str(&format!(
                " groupBy=\"{by}\" startDate=\"{}\" endDate=\"{}\"",
                moment(g.start),
                moment(g.end)
            ));
            if let GroupBy::Days(n) = g.by
                && n != 1.0
            {
                range.push_str(&format!(" groupInterval=\"{}\"", number_text(n)));
            }
        }
    }
    let mut out = format!(
        "<fieldGroup base=\"{}\">{range}/><groupItems count=\"{}\">",
        g.base,
        g.labels.len()
    );
    for l in &g.labels {
        let l = cell_text(l).replace('"', "&quot;");
        out.push_str(&format!("<s v=\"{l}\"/>"));
    }
    out.push_str("</groupItems></fieldGroup>");
    out
}

/// The values of a pivot table that are shown as something else than their
/// number.
fn shown_as(p: &PlanPivot, xml: &str) -> Result<String, String> {
    use crate::model::PivotShow as S;
    let lost = || "a pivot table was written in an unknown form".to_owned();
    let mut parts = xml.split("<dataField ");
    let mut out = parts.next().unwrap_or_default().to_owned();
    for (part, v) in parts.zip(&p.values) {
        out.push_str("<dataField ");
        let Some(show) = &v.show else {
            out.push_str(part);
            continue;
        };
        let (attrs, rest) = part.split_once("/>").ok_or_else(lost)?;
        // The names of the first ones are from 2007, those of the others
        // from 2010.
        let (old, new) = match show.kind {
            S::PercentOfTotal => ("percentOfTotal", ""),
            S::PercentOfRow => ("percentOfRow", ""),
            S::PercentOfColumn => ("percentOfCol", ""),
            S::PercentOf => ("percent", ""),
            S::Difference => ("difference", ""),
            S::PercentDifference => ("percentDiff", ""),
            S::RunningTotal => ("runTotal", ""),
            S::Index => ("index", ""),
            S::PercentOfParentRow => ("", "percentOfParentRow"),
            S::PercentOfParentColumn => ("", "percentOfParentCol"),
            S::PercentOfParent => ("", "percentOfParent"),
            S::RunningPercent => ("", "percentOfRunningTotal"),
            S::RankSmallest => ("", "rankAscending"),
            S::RankLargest => ("", "rankDescending"),
        };
        let item = match &show.against {
            Against::Previous => 1_048_828,
            Against::Next => 1_048_829,
            Against::Labels(all) => {
                // Its place among the labels in the order shown.
                let shape = p.shape.as_ref();
                let labels = shape.and_then(|s| s.labels.iter().find(|l| Some(l.0) == show.along));
                let grouped = p.groups.iter().any(|g| Some(g.field) == show.along);
                let label = |l: &PivotLabel| match &l.content {
                    _ if grouped => Label::Group(l.found),
                    Content::Number(n) => Label::of(&Value::Num(*n)),
                    Content::Text(t) => Label::of(&Value::text(t)),
                    Content::Bool(b) => Label::Bool(*b),
                    Content::Error(e) => Label::Error(*e),
                    _ => Label::Blank,
                };
                let at = labels.and_then(|l| l.1.iter().position(|l| all.contains(&label(l))));
                at.ok_or("a pivot table compares with a label it was not filled with")?
            }
        };
        let compares = matches!(
            show.kind,
            S::PercentOf | S::Difference | S::PercentDifference
        );
        let mut attrs = attrs
            .replace(" baseField=\"0\"", "")
            .replace(" baseItem=\"0\"", "");
        if !old.is_empty() {
            attrs.push_str(&format!(" showDataAs=\"{old}\""));
        }
        let field = show.along.unwrap_or(0);
        let item = if compares { item } else { 0 };
        attrs.push_str(&format!(" baseField=\"{field}\" baseItem=\"{item}\""));
        // The number format comes last.
        if let Some(at) = attrs.find(" numFmtId=") {
            let end = at + attrs[at + 11..].find('"').ok_or_else(lost)? + 12;
            let format = attrs[at..end].to_owned();
            attrs.replace_range(at..end, "");
            attrs.push_str(&format);
        }
        out.push_str(&attrs);
        if new.is_empty() {
            out.push_str("/>");
        } else {
            out.push_str(&format!("><extLst><ext uri=\"{{E15A36E0-9728-4e99-A89B-3F7291B0FE68}}\" xmlns:x14=\"http://schemas.microsoft.com/office/spreadsheetml/2009/9/main\"><x14:dataField pivotShowAs=\"{new}\"/></ext></extLst></dataField>"));
        }
        out.push_str(rest);
    }
    Ok(out)
}

/// The lines of a pivot table as a list.
fn pivot_lines(name: &str, lines: &[PivotLine], values: usize) -> String {
    let item = |v: usize| match v {
        0 => "<x/>".to_owned(),
        v => format!("<x v=\"{v}\"/>"),
    };
    let mut out = format!("<{name} count=\"{}\">", lines.len() * values);
    for l in lines {
        for v in 0..values {
            let group = l.kind == PivotLineKind::Group;
            // The second value of a group repeats all its labels.
            let repeats = match l.repeats as usize {
                r if group && v > 0 => r + l.labels.len(),
                r => r,
            };
            out.push_str(match l.kind {
                PivotLineKind::Group => "<i",
                PivotLineKind::Total => "<i t=\"default\"",
                PivotLineKind::Grand => "<i t=\"grand\"",
            });
            if repeats > 0 {
                out.push_str(&format!(" r=\"{repeats}\""));
            }
            if v > 0 {
                out.push_str(&format!(" i=\"{v}\""));
            }
            out.push('>');
            if l.labels.is_empty() {
                out.push_str("<x/>");
            }
            if v == 0 || !group {
                l.labels
                    .iter()
                    .for_each(|x| out.push_str(&item(*x as usize)));
            }
            if group && values > 1 {
                out.push_str(&item(v));
            }
            out.push_str("</i>");
        }
    }
    out.push_str(&format!("</{name}>"));
    out
}

/// Whether the labels of a field are dates, but for empty cells.
fn all_dates(labels: &[PivotLabel]) -> bool {
    let mut full = labels.iter().filter(|l| l.content != Content::Blank);
    if full.clone().next().is_none() || !full.clone().all(|l| l.date) {
        return false;
    }
    // Moments are written by the second. Two in the same one would be the
    // same label twice; as numbers they are not.
    let mut seen = std::collections::HashSet::new();
    full.all(|l| match &l.content {
        Content::Number(n) => seen.insert(moment(*n)),
        _ => false,
    })
}

/// The 31st of December 9999, the last day there is.
const LAST_DAY: f64 = 2_958_465.0;

/// A moment as the labels of pivot tables write it.
fn moment(serial: f64) -> String {
    let (y, m, d, h, min, s) = crate::date::moment(serial).unwrap_or((1900, 1, 1, 0, 0, 0));
    format!("{y:04}-{m:02}-{d:02}T{h:02}:{min:02}:{s:02}")
}

/// The labels of a field in the order of the source, and what kinds of
/// values are among them.
pub(crate) fn shared_items(labels: &[PivotLabel]) -> String {
    let dates = all_dates(labels);
    let mut order: Vec<&PivotLabel> = labels.iter().collect();
    order.sort_by_key(|l| l.found);
    let (mut blank, mut long) = (false, false);
    // Texts, numbers, true and false, errors.
    let mut kinds = [false; 4];
    let (mut least, mut most, mut whole) = (f64::INFINITY, f64::NEG_INFINITY, true);
    let mut items = String::new();
    for l in order {
        match &l.content {
            Content::Number(n) => {
                kinds[1] = true;
                least = least.min(*n);
                most = most.max(*n);
                whole &= n.fract() == 0.0;
                if dates {
                    items.push_str(&format!("<d v=\"{}\"/>", moment(*n)));
                } else {
                    items.push_str(&format!("<n v=\"{}\"/>", number_text(*n)));
                }
            }
            Content::Text(t) => {
                kinds[0] = true;
                long |= crate::build::utf16_len(t) > 255;
                let t = cell_text(t).replace('"', "&quot;");
                let t = t.replace('\n', "_x000a_").replace('\t', "_x0009_");
                items.push_str(&format!("<s v=\"{t}\"/>"));
            }
            Content::Bool(b) => {
                kinds[2] = true;
                items.push_str(&format!("<b v=\"{}\"/>", u8::from(*b)));
            }
            Content::Error(e) => {
                kinds[3] = true;
                items.push_str(&format!("<e v=\"{}\"/>", e.stored()));
            }
            _ => {
                blank = true;
                items.push_str("<m/>");
            }
        }
    }
    let mut out = String::from("<sharedItems");
    let mut say = |name: &str, v: String| out.push_str(&format!(" {name}=\"{v}\""));
    let only_numbers = kinds == [false, true, false, false];
    if only_numbers && !blank {
        say("containsSemiMixedTypes", "0".into());
    }
    if dates {
        say("containsNonDate", "0".into());
        say("containsDate", "1".into());
    }
    if only_numbers {
        say("containsString", "0".into());
    }
    if blank {
        say("containsBlank", "1".into());
    }
    if kinds.iter().filter(|k| **k).count() > 1 {
        say("containsMixedTypes", "1".into());
    }
    if dates {
        say("minDate", moment(least.floor()));
        // The day after the last.
        say("maxDate", moment((most.floor() + 1.0).min(LAST_DAY)));
    } else if kinds[1] {
        say("containsNumber", "1".into());
        if whole {
            say("containsInteger", "1".into());
        }
        say("minValue", number_text(least));
        say("maxValue", number_text(most));
    }
    say("count", labels.len().to_string());
    if long {
        say("longText", "1".into());
    }
    out.push_str(&format!(">{items}</sharedItems>"));
    out
}

/// The source of a pivot table, with the labels of its fields.
fn pivot_source(
    all: &BTreeMap<usize, &[PivotLabel]>,
    grouped: Option<&PlanPivot>,
    xml: &str,
) -> Result<String, String> {
    let groups = grouped.map_or(&[][..], |p| p.groups.as_slice());
    let lost = || "the source of a pivot table was written in an unknown form".to_owned();
    let usual = "<sharedItems/>";
    let mut parts = xml.split(usual);
    let mut out = parts.next().unwrap_or_default().to_owned();
    for (i, part) in parts.enumerate() {
        match all.get(&i) {
            Some(labels) if !labels.is_empty() => {
                if all_dates(labels) {
                    let plain = "numFmtId=\"0\"";
                    let at = out.rfind(plain).ok_or_else(lost)?;
                    out.replace_range(at..at + plain.len(), "numFmtId=\"14\"");
                }
                out.push_str(&shared_items(labels));
            }
            _ => out.push_str(usual),
        }
        // Numbers are put together in their own field, dates in new ones.
        if let Some(g) = groups.iter().find(|g| g.field == i) {
            out.push_str(&field_group(g));
        } else if let Some(g) = groups.iter().rev().find(|g| g.base == i) {
            out.push_str(&format!("<fieldGroup par=\"{}\"/>", g.field));
        }
        out.push_str(part);
    }
    let Some(p) = grouped else {
        return Ok(out);
    };
    // The fields behind the columns of the source, in their order.
    let mut more: Vec<(usize, String)> = Vec::new();
    for g in groups.iter().filter(|g| g.field != g.base) {
        more.push((
            g.field,
            format!(
                "<cacheField name=\"{}\" numFmtId=\"0\" databaseField=\"0\">{}</cacheField>",
                escape_attr(&coded(&p.fields[g.field])),
                field_group(g)
            ),
        ));
    }
    for c in &p.calcs {
        more.push((
            c.field,
            format!(
                "<cacheField name=\"{}\" numFmtId=\"0\" formula=\"{}\" databaseField=\"0\"/>",
                escape_attr(&coded(&p.fields[c.field])),
                escape_attr(&coded(&c.text))
            ),
        ));
    }
    if more.is_empty() {
        return Ok(out);
    }
    more.sort_by_key(|m| m.0);
    let close = "</cacheFields>";
    let at = out.find(close).ok_or_else(lost)?;
    let all: String = more.iter().map(|m| m.1.as_str()).collect();
    out.insert_str(at, &all);
    let count = out.find("<cacheFields count=\"").ok_or_else(lost)? + 20;
    let end = count + out[count..].find('"').ok_or_else(lost)?;
    let n: usize = out[count..end].parse().map_err(|_| lost())?;
    out.replace_range(count..end, &(n + more.len()).to_string());
    Ok(out)
}

/// The cells of a new workbook, for the copies charts have of them.
struct Planned<'a> {
    plan: &'a Plan,
}

impl Cells for Planned<'_> {
    fn sheet(&mut self, name: &str) -> Option<usize> {
        let name = name.to_lowercase();
        let mut all = self.plan.sheets.iter();
        all.position(|s| s.name.to_lowercase() == name)
    }

    fn name(&mut self, _: &str, _: Option<usize>) -> Option<String> {
        // Charts of new workbooks name their cells themselves.
        None
    }

    fn cell(&mut self, sheet: usize, row: u32, col: u32) -> Result<Shown, String> {
        let cell = self.plan.sheets[sheet].cells.get(&(row, col));
        let value = cell.map_or(Some(Value::Empty), |c| match &c.content {
            Content::Blank => Some(Value::Empty),
            Content::Number(n) => Some(Value::Num(*n)),
            Content::Text(t) => Some(Value::text(t)),
            Content::Bool(b) => Some(Value::Bool(*b)),
            Content::Error(k) => Some(Value::Err(*k)),
            Content::Rich(runs) => {
                let all: String = runs.iter().map(|r| r.text.as_str()).collect();
                Some(Value::text(all))
            }
            Content::Formula(f) => f.result.clone(),
            Content::Spilled(v) => Some(v.clone()),
        });
        let style = cell.and_then(|c| self.plan.styles.get(c.style as usize));
        let code = style.and_then(|s| s.format.clone());
        let code = code.or_else(|| self.plan.base.format.clone());
        Ok(Shown {
            value,
            code: Some(code.unwrap_or_else(|| "General".into())),
            touched: true,
        })
    }

    fn row_hidden(&mut self, sheet: usize, row: u32) -> Result<bool, String> {
        let row = self.plan.sheets[sheet].rows.get(&row);
        Ok(row.is_some_and(|r| r.hidden || r.height == Some(0.0)))
    }

    fn col_hidden(&mut self, sheet: usize, col: u32) -> Result<bool, String> {
        let col = self.plan.sheets[sheet].columns.get(&col);
        Ok(col.is_some_and(|c| c.hidden || c.width == Some(0.0)))
    }
}

/// Whether a sheet holds results the writer was given with a mark.
fn has_marks(s: &PlanSheet) -> bool {
    s.cells.values().any(|c| match &c.content {
        Content::Formula(f) => super::marked(f.result.as_ref()).is_some(),
        Content::Spilled(Value::Num(n)) | Content::Number(n) => super::needs_exponent(*n),
        Content::Spilled(v) => matches!(v, Value::Err(_)),
        Content::Error(_) => true,
        _ => false,
    })
}

/// Takes the marks of results away, and all of a result that is not known:
/// the writer would store a 0. Takes the formula away where only its result
/// is meant.
fn results(xml: &str) -> String {
    let formula = format!("<f>{}</f>", super::ALONE);
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(at) = rest.find(super::MARK) {
        let (before, after) = rest.split_at(at);
        out.push_str(before);
        rest = &after[super::MARK.len_utf8()..];
        if out.ends_with("<f>") && after.starts_with(&formula[3..]) {
            out.truncate(out.len() - 3);
            rest = &after[formula.len() - 3..];
            continue;
        }
        if !out.ends_with("<v>") {
            // It belongs to the text.
            out.push(super::MARK);
            continue;
        }
        if let Some(known) = rest.strip_prefix(super::TEXT) {
            rest = known;
            // What follows is the text, with whatever is in it.
            let end = rest.find('<').unwrap_or(rest.len());
            out.push_str(&rest[..end]);
            rest = &rest[end..];
            continue;
        }
        rest = rest
            .strip_prefix(super::NONE)
            .and_then(|r| r.strip_prefix("</v>"))
            .unwrap_or(rest);
        out.truncate(out.len() - 3);
        let cell = out.rfind("<c ").unwrap_or(0);
        let kind = " t=\"str\"";
        if let Some(k) = out[cell..].find(kind) {
            out.replace_range(cell + k..cell + k + kind.len(), "");
        }
    }
    out.push_str(rest);
    out
}

/// Adds to the written file what the writer left out.
pub(super) fn finish(
    plan: &Plan,
    bytes: Vec<u8>,
    bulk: &super::bulk::Bulk,
    shades: &super::shades::Shades,
) -> Result<Vec<u8>, String> {
    let splits = plan.sheets.iter().any(|s| s.split != Default::default());
    let tables = plan
        .sheets
        .iter()
        .flat_map(|s| &s.tables)
        .any(|t| !t.rules.is_empty() || !t.sort.is_empty());
    let charts = plan.sheets.iter().any(|s| !s.charts.is_empty());
    let shapes = plan
        .sheets
        .iter()
        .any(|s| !s.shapes.is_empty() || !s.slicers.is_empty())
        || super::newer::any(plan);
    let own_name = |i: usize, p: &PlanPivot| p.name != format!("PivotTable{}", i + 1);
    let mut all = plan.sheets.iter().flat_map(|s| &s.pivots).enumerate();
    let shown = |p: &PlanPivot| p.values.iter().any(|v| v.show.is_some());
    let pivots = all.any(|(i, p)| p.body.is_some() || own_name(i, p) || shown(p));
    let comments = super::comments::any(plan);
    let marks = plan.sheets.iter().any(has_marks);
    let more = plan.theme.is_set() || splits || tables || charts || shapes || shades.any();
    if !(more || pivots || comments || marks || bulk.any()) {
        return Ok(bytes);
    }
    // The file is our own; it may be as large as it came out.
    let limits = PackageLimits {
        file_bytes: usize::MAX,
        parts: usize::MAX,
        part_bytes: u64::from(u32::MAX),
        total_bytes: u64::MAX,
    };
    let mut pkg = Package::open(&bytes, &limits)?;
    if shades.any() {
        shades.put(&mut pkg)?;
    }
    if plan.theme.is_set() {
        let part = "xl/theme/theme1.xml";
        let xml = theme(&plan.theme, pkg.read_text(part)?)?;
        pkg.write(part, xml.into_bytes());
    }
    if bulk.any() {
        bulk.put(plan, &mut pkg)?;
    }
    for (i, s) in plan.sheets.iter().enumerate() {
        if has_marks(s) {
            let part = format!("xl/worksheets/sheet{}.xml", i + 1);
            let xml = results(&pkg.read_text(&part)?);
            pkg.write(&part, xml.into_bytes());
        }
        if s.split != Default::default() {
            let part = format!("xl/worksheets/sheet{}.xml", i + 1);
            let xml = pane(s, &pkg.read_text(&part)?)?;
            pkg.write(&part, xml.into_bytes());
        }
    }
    for (i, t) in plan.sheets.iter().flat_map(|s| &s.tables).enumerate() {
        if !t.rules.is_empty() || !t.sort.is_empty() {
            let part = format!("xl/tables/table{}.xml", i + 1);
            let xml = table(t, &pkg.read_text(&part)?)?;
            pkg.write(&part, xml.into_bytes());
        }
    }
    let mut newer = 0;
    for (i, s) in plan.sheets.iter().enumerate() {
        if s.shapes.is_empty() && s.slicers.is_empty() && s.new_charts.is_empty() {
            continue;
        }
        let sheet = format!("xl/worksheets/sheet{}.xml", i + 1);
        let part = relationships(&mut pkg, &sheet)?
            .into_iter()
            .find(|(_, kind, _)| kind.ends_with("/drawing"))
            .map(|(_, _, target)| target)
            .ok_or("the shapes of a sheet were not written")?;
        let (xml, charts) = drawing(s, newer, &pkg.read_text(&part)?)?;
        pkg.write(&part, xml.into_bytes());
        if !charts.is_empty() {
            super::newer::put(plan, &charts, newer, &part, &mut pkg)?;
            newer += charts.len();
        }
    }
    type Labels<'a> = BTreeMap<usize, &'a [PivotLabel]>;
    let mut sources: BTreeMap<String, (Labels, Option<&PlanPivot>)> = BTreeMap::new();
    for (i, p) in plan.sheets.iter().flat_map(|s| &s.pivots).enumerate() {
        if own_name(i, p) {
            let part = format!("xl/pivotTables/pivotTable{}.xml", i + 1);
            let name = crate::edit::patch::coded(&p.name);
            let set = [("name", name.as_ref())];
            let xml = pkg.read_text(&part)?;
            let xml = crate::edit::patch::set_attributes(&xml, 0, "pivotTableDefinition", &set)
                .ok()
                .flatten()
                .ok_or("a pivot table was written in an unknown form")?;
            pkg.write(&part, xml.into_bytes());
        }
        if p.values.iter().any(|v| v.show.is_some()) {
            let part = format!("xl/pivotTables/pivotTable{}.xml", i + 1);
            let mut xml = shown_as(p, &pkg.read_text(&part)?)?;
            if xml.contains("<x14:dataField ") {
                // Excel reads what is from 2010 only in tables of that time.
                let set = [("updatedVersion", "4"), ("createdVersion", "4")];
                let new = crate::edit::patch::set_attributes(&xml, 0, "pivotTableDefinition", &set);
                xml = new
                    .ok()
                    .flatten()
                    .ok_or("a pivot table was written in an unknown form")?;
                let mut all = relationships(&mut pkg, &part)?.into_iter();
                if let Some((_, _, source)) =
                    all.find(|(_, kind, _)| kind.ends_with("/pivotCacheDefinition"))
                {
                    let set = [("createdVersion", "4"), ("refreshedVersion", "4")];
                    let text = pkg.read_text(&source)?;
                    let new =
                        crate::edit::patch::set_attributes(&text, 0, "pivotCacheDefinition", &set);
                    let new = new
                        .ok()
                        .flatten()
                        .ok_or("the source of a pivot table was written in an unknown form")?;
                    pkg.write(&source, new.into_bytes());
                }
            }
            pkg.write(&part, xml.into_bytes());
        }
        if let Some(body) = p.body {
            let part = format!("xl/pivotTables/pivotTable{}.xml", i + 1);
            let mut xml = pkg.read_text(&part)?;
            if p.own_fields() {
                xml = lay_out(p, &xml)?;
            }
            let xml = pivot(p, body, &xml)?;
            pkg.write(&part, xml.into_bytes());
            let mut all = relationships(&mut pkg, &part)?.into_iter();
            let source = all.find(|(_, kind, _)| kind.ends_with("/pivotCacheDefinition"));
            if let (Some((_, _, part)), Some(shape)) = (source, &p.shape) {
                // Tables over the same cells share their source.
                let (labels, grouped) = sources.entry(part).or_default();
                labels.extend(shape.labels.iter().map(|(f, l)| (*f, l.as_slice())));
                if p.own_fields() {
                    // Numbers that are put together are there as they are.
                    labels.extend(shape.raws.iter().map(|(f, l)| (*f, l.as_slice())));
                    *grouped = Some(p);
                }
            }
        }
    }
    for (part, (labels, grouped)) in sources {
        let mut xml = pivot_source(&labels, grouped, &pkg.read_text(&part)?)?;
        if let Some(p) = grouped {
            // The writer was told of other cells.
            let r = p.source.range;
            let cells = format!("{}:{}", r.first(), r.last());
            let records = (r.r2 - r.r1).to_string();
            let set = [("recordCount", records.as_str())];
            let new = crate::edit::patch::set_attributes(&xml, 0, "pivotCacheDefinition", &set);
            let new = new.ok().flatten();
            let set = [("ref", cells.as_str())];
            let new = new.and_then(|x| {
                crate::edit::patch::set_attributes(&x, 2, "worksheetSource", &set)
                    .ok()
                    .flatten()
            });
            xml = new.ok_or("the source of a pivot table was written in an unknown form")?;
        }
        pkg.write(&part, xml.into_bytes());
    }
    if charts {
        let mut cells = Planned { plan };
        let mut caches = Caches::new(&mut cells, &plan.fmt.locale, true);
        let mut n = 0;
        for s in &plan.sheets {
            // The writer numbers the charts of a sheet by their place.
            let mut placed: Vec<&PlanChart> = s.charts.iter().collect();
            placed.sort_by_key(|c| (c.at.row, c.at.col));
            for c in placed {
                n += 1;
                let part = format!("xl/charts/chart{n}.xml");
                let mut xml = chart(plan, c, &pkg.read_text(&part)?)?;
                // The writer copies cells in its own way.
                if let Some(new) = caches.chart(&xml, &part)? {
                    xml = new;
                }
                pkg.write(&part, xml.into_bytes());
            }
        }
    }
    if super::slicers::any(plan) {
        super::slicers::put(plan, &mut pkg)?;
    }
    if comments {
        super::comments::put(plan, &mut pkg)?;
    }
    pkg.finish()
}
