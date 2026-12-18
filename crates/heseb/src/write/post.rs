//! What the writer does not know, added to the file it wrote.

use crate::build::{Plan, PlanSheet, PlanTheme};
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
    let first = crate::addr::CellRef::new(s.split.rows, s.split.columns);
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

/// Adds to the written file what the writer left out.
pub(super) fn finish(plan: &Plan, bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    let splits = plan.sheets.iter().any(|s| s.split != Default::default());
    if !plan.theme.is_set() && !splits {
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
    pkg.finish()
}
