//! What the writer does not know, added to the file it wrote.

use crate::addr::CellRef;
use crate::build::{FilterOp, FilterRule, FilterValue, Plan, PlanSheet, PlanTable, PlanTheme};
use crate::package::{Package, PackageLimits};
use crate::xml::escape_attr;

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

/// Adds to the written file what the writer left out.
pub(super) fn finish(plan: &Plan, bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    let splits = plan.sheets.iter().any(|s| s.split != Default::default());
    let tables = plan
        .sheets
        .iter()
        .flat_map(|s| &s.tables)
        .any(|t| !t.rules.is_empty() || !t.sort.is_empty());
    if !plan.theme.is_set() && !splits && !tables {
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
    pkg.finish()
}
