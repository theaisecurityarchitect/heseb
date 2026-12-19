//! Slicers of tables. The writer does not know them: it puts a box in their
//! place, which stays in the file for programs that do not know them either.

use crate::build::{Plan, PlanSheet, PlanSlicer};
use crate::edit::patch::coded;
use crate::package::Package;
use crate::xml::escape_attr;

use super::comments::{before_end, relate};

const X14: &str = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main";
const X15: &str = "http://schemas.microsoft.com/office/spreadsheetml/2010/11/main";
const RELATION: &str = "http://schemas.microsoft.com/office/2007/relationships";
const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";

/// A text in an attribute in which `_x000a_` would stand for a line break.
fn attr_text(text: &str) -> String {
    escape_attr(&coded(text)).into_owned()
}

pub(super) fn any(plan: &Plan) -> bool {
    plan.sheets.iter().any(|s| !s.slicers.is_empty())
}

/// The place of a slicer, with the box the writer put there as what other
/// programs show.
pub(super) fn anchor(s: &PlanSlicer, xml: &str) -> Option<String> {
    let start = xml.find("<xdr:sp ")?;
    let end = xml.find("</xdr:sp>")? + "</xdr:sp>".len();
    let shape = &xml[start..end];
    let id = shape.split(" id=\"").nth(1)?.split('"').next()?;
    let name = attr_text(&s.name);
    let alt = match &s.body.alt {
        Some(a) if !a.is_empty() => format!(" descr=\"{}\"", attr_text(a)),
        _ => String::new(),
    };
    // Rows the slicer hides must not press it together.
    let before = xml[..start].replacen(
        "<xdr:twoCellAnchor>",
        "<xdr:twoCellAnchor editAs=\"oneCell\">",
        1,
    );
    Some(format!(
        "{before}<mc:AlternateContent xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\" xmlns:sle15=\"http://schemas.microsoft.com/office/drawing/2012/slicer\"><mc:Choice Requires=\"sle15\"><xdr:graphicFrame macro=\"\"><xdr:nvGraphicFramePr><xdr:cNvPr id=\"{id}\" name=\"{name}\"{alt}/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr><xdr:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/></xdr:xfrm><a:graphic><a:graphicData uri=\"http://schemas.microsoft.com/office/drawing/2010/slicer\"><sle:slicer xmlns:sle=\"http://schemas.microsoft.com/office/drawing/2010/slicer\" name=\"{name}\"/></a:graphicData></a:graphic></xdr:graphicFrame></mc:Choice><mc:Fallback>{shape}</mc:Fallback></mc:AlternateContent>{}",
        &xml[end..]
    ))
}

/// Puts an extension at the end of the list a part ends with.
fn extend(xml: &str, ext: &str) -> Result<String, String> {
    const END: &str = "</extLst>";
    let root = xml.rfind("</").ok_or("a part of the file has no end")?;
    if xml[..root].trim_end().ends_with(END) {
        let at = xml[..root].rfind(END).unwrap_or(root);
        return Ok(format!("{}{ext}{}", &xml[..at], &xml[at..]));
    }
    before_end(xml, &format!("<extLst>{ext}</extLst>"))
}

fn list(s: &PlanSheet) -> String {
    let mut out = format!("{HEAD}<slicers xmlns=\"{X14}\">");
    for l in &s.slicers {
        let caption = match &l.title {
            Some(t) => format!(" caption=\"{}\"", attr_text(t)),
            None => " showCaption=\"0\"".to_owned(),
        };
        let columns = if l.buttons > 1 {
            format!(" columnCount=\"{}\"", l.buttons)
        } else {
            String::new()
        };
        out.push_str(&format!(
            "<slicer name=\"{}\" cache=\"{}\"{caption}{columns} style=\"{}\" rowHeight=\"{}\"/>",
            attr_text(&l.name),
            attr_text(&l.cache),
            l.style,
            l.button_height * 9525
        ));
    }
    out.push_str("</slicers>");
    out
}

/// Puts the slicers of a plan into the file.
pub(super) fn put(plan: &Plan, pkg: &mut Package<'_>) -> Result<(), String> {
    let (mut lists, mut caches, mut tables) = (0, 0, 0);
    let mut types = String::new();
    let mut names = String::new();
    let mut part = |path: &str, kind: &str| {
        types.push_str(&format!(
            "<Override PartName=\"/{path}\" ContentType=\"application/vnd.ms-excel.{kind}+xml\"/>"
        ));
    };
    for (i, s) in plan.sheets.iter().enumerate() {
        // The numbers of the tables go on over the sheets.
        let before = tables;
        tables += s.tables.len();
        if s.slicers.is_empty() {
            continue;
        }
        lists += 1;
        let path = format!("xl/slicers/slicer{lists}.xml");
        pkg.write(&path, list(s).into_bytes());
        part(&path, "slicer");
        let sheet = format!("xl/worksheets/sheet{}.xml", i + 1);
        let id = "rIdSlicers";
        relate(
            pkg,
            &sheet,
            id,
            &format!("{RELATION}/slicer"),
            &format!("../slicers/slicer{lists}.xml"),
        )?;
        let ext = format!(
            "<ext uri=\"{{3A4CF648-6AED-40f4-86FF-DC5316D8AED3}}\" xmlns:x15=\"{X15}\"><x14:slicerList xmlns:x14=\"{X14}\"><x14:slicer xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" r:id=\"{id}\"/></x14:slicerList></ext>"
        );
        let xml = extend(&pkg.read_text(&sheet)?, &ext)?;
        pkg.write(&sheet, xml.into_bytes());
        for l in &s.slicers {
            caches += 1;
            let path = format!("xl/slicerCaches/slicerCache{caches}.xml");
            let column = &s.tables[l.table].columns[l.column].name;
            let xml = format!(
                "{HEAD}<slicerCacheDefinition xmlns=\"{X14}\" name=\"{}\" sourceName=\"{}\"><extLst><x:ext xmlns:x=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" uri=\"{{2F2917AC-EB37-4324-AD4E-5DD8C200BD13}}\" xmlns:x15=\"{X15}\"><x15:tableSlicerCache tableId=\"{}\" column=\"{}\"/></x:ext></extLst></slicerCacheDefinition>",
                attr_text(&l.cache),
                attr_text(column),
                before + l.table + 1,
                l.column + 1
            );
            pkg.write(&path, xml.into_bytes());
            part(&path, "slicerCache");
            let id = format!("rIdSlicerCache{caches}");
            relate(
                pkg,
                "xl/workbook.xml",
                &id,
                &format!("{RELATION}/slicerCache"),
                &format!("slicerCaches/slicerCache{caches}.xml"),
            )?;
            names.push_str(&format!("<x14:slicerCache r:id=\"{id}\"/>"));
        }
    }
    let book = "xl/workbook.xml";
    let ext = format!(
        "<ext uri=\"{{46BE6895-7355-4a93-B00E-2C351335B9C9}}\" xmlns:x15=\"{X15}\"><x15:slicerCaches xmlns:x14=\"{X14}\">{names}</x15:slicerCaches></ext>"
    );
    let xml = extend(&pkg.read_text(book)?, &ext)?;
    pkg.write(book, xml.into_bytes());
    let types_part = "[Content_Types].xml";
    let xml = before_end(&pkg.read_text(types_part)?, &types)?;
    pkg.write(types_part, xml.into_bytes());
    Ok(())
}
