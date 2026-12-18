//! What the writer does not know, added to the file it wrote.

use crate::addr::{CellRef, quote_sheet};
use crate::book::relationships;
use crate::build::{
    ChartRange, Content, Dash, FilterOp, FilterRule, FilterValue, Plan, PlanChart, PlanSeries,
    PlanShape, PlanSheet, PlanTable, PlanTheme,
};
use crate::formula::Value;
use crate::model::{ChartKind, Labels, LineEnd};
use crate::package::{Package, PackageLimits};
use crate::xml::{escape_attr, escape_text};

/// The width of a column in pixels, from its width in characters.
fn column_pixels(width: f64) -> f64 {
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
        FilterValue::Number(n) => format!("{n}"),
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

fn chart_needs_more(c: &PlanChart) -> bool {
    c.kind == ChartKind::Bubble
        || c.series
            .iter()
            .any(|s| labels_of(c, s).is_some_and(value_unasked))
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
                out.push_str(&format!("<c:pt idx=\"{i}\"><c:v>{v}</c:v></c:pt>"));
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
        if l.size {
            labels.push_str("<c:showBubbleSize val=\"1\"/>");
        }
        xml.replace_range(a..b, &labels);
    }
    if c.kind == ChartKind::Bubble {
        let shape = xml.find("</c:spPr>")? + "</c:spPr>".len();
        xml.insert_str(shape, "<c:invertIfNegative val=\"0\"/>");
        let y = xml.rfind("</c:yVal>")? + "</c:yVal>".len();
        xml.insert_str(y, &sizes(plan, s.sizes?));
    }
    Some(xml)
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
                "</c:ser><c:bubbleScale val=\"100\"/><c:showNegBubbles val=\"0\"/><c:axId ",
            );
    }
    Ok(out)
}

/// The pixels from one column to another, and from one row to another.
fn between_cells(s: &PlanSheet, a: CellRef, b: CellRef) -> (f64, f64) {
    let mut width = f64::from(b.col - a.col) * 64.0;
    for col in s.columns.range(a.col..b.col).map(|c| c.1) {
        let own = match col.width {
            _ if col.hidden => 0.0,
            Some(w) => column_pixels(w),
            None => 64.0,
        };
        width += own - 64.0;
    }
    let mut height = f64::from(b.row - a.row) * 20.0;
    for row in s.rows.range(a.row..b.row).map(|r| r.1) {
        let own = match row.height {
            _ if row.hidden => 0.0,
            Some(h) => h / 0.75,
            None => 20.0,
        };
        height += own - 20.0;
    }
    (width, height)
}

/// A text box as the writer wrote it, made the shape it stands for.
fn shape(s: &PlanSheet, p: &PlanShape, anchor: &str) -> Option<String> {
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
    if let Some(to) = p.to {
        let (w, h) = between_cells(s, p.body.at, to);
        let a = xml.find("<xdr:to>")?;
        let b = a + xml[a..].find("</xdr:to>")?;
        xml.replace_range(
            a..b,
            &format!(
                "<xdr:to><xdr:col>{}</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{}</xdr:row><xdr:rowOff>0</xdr:rowOff>",
                to.col, to.row
            ),
        );
        let a = xml.find("<a:ext ")?;
        let b = a + xml[a..].find("/>")? + 2;
        xml.replace_range(
            a..b,
            &format!(
                "<a:ext cx=\"{}\" cy=\"{}\"/>",
                (w * 9525.0).round() as u64,
                (h * 9525.0).round() as u64
            ),
        );
        // It starts in the corner of its cell, not beside another shape.
        for off in ["<xdr:colOff>", "<xdr:rowOff>"] {
            let a = xml.find(off)? + off.len();
            let b = a + xml[a..].find('<')?;
            xml.replace_range(a..b, "0");
        }
        let a = xml.find("<a:off ")?;
        let b = a + xml[a..].find("/>")? + 2;
        let (x, y) = between_cells(s, CellRef::new(0, 0), p.body.at);
        xml.replace_range(
            a..b,
            &format!(
                "<a:off x=\"{}\" y=\"{}\"/>",
                (x * 9525.0).round() as u64,
                (y * 9525.0).round() as u64
            ),
        );
    } else if is_line {
        // Level or upright: it ends in the row or column it starts in.
        for (none, names, size) in [
            (p.body.width == 0, ["col", "colOff"], " cx=\""),
            (p.body.height == 0, ["row", "rowOff"], " cy=\""),
        ] {
            if !none {
                continue;
            }
            for name in names {
                let (open, close) = (format!("<xdr:{name}>"), format!("</xdr:{name}>"));
                let a = xml.find(&open)? + open.len();
                let b = a + xml[a..].find(&close)?;
                let from = xml[a..b].to_owned();
                let a = xml.rfind(&open)? + open.len();
                let b = a + xml[a..].find(&close)?;
                xml.replace_range(a..b, &from);
            }
            let a = xml.find(size)? + size.len();
            let b = a + xml[a..].find('"')?;
            xml.replace_range(a..b, "0");
        }
    }
    if is_line {
        let a = xml.find("<xdr:txBody>")?;
        let b = xml.find("</xdr:txBody>")? + "</xdr:txBody>".len();
        xml.replace_range(a..b, "");
    }
    Some(xml)
}

/// The drawing of a sheet, with its shapes.
fn drawing(s: &PlanSheet, xml: &str) -> Result<String, String> {
    const OPEN: &str = "<xdr:twoCellAnchor";
    const CLOSE: &str = "</xdr:twoCellAnchor>";
    let lost = || "a shape was written in an unknown form".to_owned();
    let mut waiting = super::boxes(s).into_iter();
    let mut out = String::with_capacity(xml.len() + 1024);
    let mut rest = xml;
    while let Some(a) = rest.find(OPEN) {
        let b = a + rest[a..].find(CLOSE).ok_or_else(lost)? + CLOSE.len();
        out.push_str(&rest[..a]);
        let anchor = &rest[a..b];
        // Charts and pictures stand in the same list.
        let shaped = if anchor.contains("<xdr:sp ") {
            waiting.next().ok_or_else(lost)?.2
        } else {
            None
        };
        match shaped {
            Some(p) => out.push_str(&shape(s, p, anchor).ok_or_else(lost)?),
            None => out.push_str(anchor),
        }
        rest = &rest[b..];
    }
    if waiting.next().is_some() {
        return Err(lost());
    }
    out.push_str(rest);
    Ok(out)
}

/// Adds to the written file what the writer left out.
pub(super) fn finish(plan: &Plan, bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    let splits = plan.sheets.iter().any(|s| s.split != Default::default());
    let tables = plan
        .sheets
        .iter()
        .flat_map(|s| &s.tables)
        .any(|t| !t.rules.is_empty() || !t.sort.is_empty());
    let charts = plan
        .sheets
        .iter()
        .flat_map(|s| &s.charts)
        .any(chart_needs_more);
    let shapes = plan.sheets.iter().any(|s| !s.shapes.is_empty());
    if !plan.theme.is_set() && !splits && !tables && !charts && !shapes {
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
    if plan.theme.is_set() {
        let part = "xl/theme/theme1.xml";
        let xml = theme(&plan.theme, pkg.read_text(part)?)?;
        pkg.write(part, xml.into_bytes());
    }
    for (i, s) in plan.sheets.iter().enumerate() {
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
    for (i, s) in plan.sheets.iter().enumerate() {
        if s.shapes.is_empty() {
            continue;
        }
        let sheet = format!("xl/worksheets/sheet{}.xml", i + 1);
        let part = relationships(&mut pkg, &sheet)?
            .into_iter()
            .find(|(_, kind, _)| kind.ends_with("/drawing"))
            .map(|(_, _, target)| target)
            .ok_or("the shapes of a sheet were not written")?;
        let xml = drawing(s, &pkg.read_text(&part)?)?;
        pkg.write(&part, xml.into_bytes());
    }
    if charts {
        let mut n = 0;
        for s in &plan.sheets {
            // The writer numbers the charts of a sheet by their place.
            let mut placed: Vec<&PlanChart> = s.charts.iter().collect();
            placed.sort_by_key(|c| (c.at.row, c.at.col));
            for c in placed {
                n += 1;
                if chart_needs_more(c) {
                    let part = format!("xl/charts/chart{n}.xml");
                    let xml = chart(plan, c, &pkg.read_text(&part)?)?;
                    pkg.write(&part, xml.into_bytes());
                }
            }
        }
    }
    pkg.finish()
}
