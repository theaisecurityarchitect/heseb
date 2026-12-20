//! Slicers of tables and of pivot tables. The writer does not know them: it puts a box in their
//! place, which stays in the file for programs that do not know them either.

use std::collections::{BTreeSet, HashSet};

use crate::build::{PivotLabel, Plan, PlanSlicer, SlicerOf};
use crate::edit::patch::{coded, set_attributes};
use crate::package::Package;
use crate::xml::escape_attr;

use super::comments::{before_end, relate};
use crate::book::relationships;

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
    let needs = if of_pivots(s) {
        "a14=\"http://schemas.microsoft.com/office/drawing/2010/main\""
    } else {
        "sle15=\"http://schemas.microsoft.com/office/drawing/2012/slicer\""
    };
    Some(format!(
        "{before}<mc:AlternateContent xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\" xmlns:{needs}><mc:Choice Requires=\"{}\"><xdr:graphicFrame macro=\"\"><xdr:nvGraphicFramePr><xdr:cNvPr id=\"{id}\" name=\"{name}\"{alt}/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr><xdr:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/></xdr:xfrm><a:graphic><a:graphicData uri=\"http://schemas.microsoft.com/office/drawing/2010/slicer\"><sle:slicer xmlns:sle=\"http://schemas.microsoft.com/office/drawing/2010/slicer\" name=\"{name}\"/></a:graphicData></a:graphic></xdr:graphicFrame></mc:Choice><mc:Fallback>{shape}</mc:Fallback></mc:AlternateContent>{}",
        needs.split('=').next().unwrap_or_default(),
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

/// Whether a slicer filters pivot tables. These came to Excel earlier than
/// those of tables, and stand in other places of the file.
fn of_pivots(s: &PlanSlicer) -> bool {
    matches!(s.of, SlicerOf::Pivots { .. } | SlicerOf::Old { .. })
}

/// The labels of a field of pivot tables, in the order shown, and which of
/// them are chosen.
fn labels(id: u32, labels: &[PivotLabel]) -> String {
    let mut out = format!(
        "<data><tabular pivotCacheId=\"{id}\"><items count=\"{}\">",
        labels.len()
    );
    for l in labels {
        let chosen = if l.hidden { "" } else { " s=\"1\"" };
        out.push_str(&format!("<i x=\"{}\"{chosen}/>", l.found));
    }
    out.push_str("</items></tabular></data>");
    out
}

/// Says of a pivot table that it is of the first version of Excel with
/// slicers.
fn renew(pkg: &mut Package<'_>, pivot: usize) -> Result<(), String> {
    let part = format!("xl/pivotTables/pivotTable{pivot}.xml");
    let set = [("updatedVersion", "4"), ("createdVersion", "4")];
    let xml = set_attributes(&pkg.read_text(&part)?, 0, "pivotTableDefinition", &set);
    let xml = xml
        .ok()
        .flatten()
        .ok_or("a pivot table was written in an unknown form")?;
    pkg.write(&part, xml.into_bytes());
    Ok(())
}

/// Gives the source of a pivot table the number by which slicers know it,
/// which is the one the workbook has for it, and returns the number.
fn numbered(pkg: &mut Package<'_>, pivot: usize) -> Result<u32, String> {
    let lost = || "the source of a pivot table was not written".to_owned();
    let part = format!("xl/pivotTables/pivotTable{pivot}.xml");
    let xml = pkg.read_text(&part)?;
    let id = xml
        .split(" cacheId=\"")
        .nth(1)
        .and_then(|r| r.split('"').next());
    let id: u32 = id.and_then(|i| i.parse().ok()).ok_or_else(lost)?;
    let source = relationships(pkg, &part)?
        .into_iter()
        .find(|(_, kind, _)| kind.ends_with("/pivotCacheDefinition"))
        .map(|(_, _, target)| target)
        .ok_or_else(lost)?;
    let xml = pkg.read_text(&source)?;
    if !xml.contains("<x14:pivotCacheDefinition ") {
        let set = [("createdVersion", "4"), ("refreshedVersion", "4")];
        let xml = set_attributes(&xml, 0, "pivotCacheDefinition", &set);
        let xml = xml.ok().flatten().ok_or_else(lost)?;
        let ext = format!(
            "<ext uri=\"{{725AE2AE-9491-48be-B2B4-4EB974FC3084}}\" xmlns:x14=\"{X14}\"><x14:pivotCacheDefinition pivotCacheId=\"{id}\"/></ext>"
        );
        let xml = extend(&xml, &ext)?;
        pkg.write(&source, xml.into_bytes());
    }
    Ok(id)
}

fn list<'a>(slicers: impl Iterator<Item = &'a PlanSlicer>) -> String {
    let mut out = format!("{HEAD}<slicers xmlns=\"{X14}\">");
    for l in slicers {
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
    let mut lists = 0;
    let mut types = String::new();
    let mut part = |path: &str, kind: &str| {
        types.push_str(&format!(
            "<Override PartName=\"/{path}\" ContentType=\"application/vnd.ms-excel.{kind}+xml\"/>"
        ));
    };
    // The caches written, and the names of those of each kind.
    let mut written: HashSet<&str> = HashSet::new();
    let mut renewed = BTreeSet::new();
    let mut names = [String::new(), String::new()];
    // The numbers of the tables and pivot tables go on over the sheets.
    let mut tables = 0;
    let pivots_before =
        |sheet: usize| -> usize { plan.sheets[..sheet].iter().map(|s| s.pivots.len()).sum() };
    for (i, s) in plan.sheets.iter().enumerate() {
        let before = tables;
        tables += s.tables.len();
        let sheet = format!("xl/worksheets/sheet{}.xml", i + 1);
        for pivots in [true, false] {
            let here = || s.slicers.iter().filter(move |l| of_pivots(l) == pivots);
            if here().next().is_none() {
                continue;
            }
            lists += 1;
            let path = format!("xl/slicers/slicer{lists}.xml");
            pkg.write(&path, list(here()).into_bytes());
            part(&path, "slicer");
            let (id, open) = if pivots {
                (
                    "rIdPivotSlicers",
                    "<ext uri=\"{A8765BA9-456A-4dab-B4F3-ACF838C121DE}\"".to_owned(),
                )
            } else {
                (
                    "rIdSlicers",
                    format!(
                        "<ext uri=\"{{3A4CF648-6AED-40f4-86FF-DC5316D8AED3}}\" xmlns:x15=\"{X15}\""
                    ),
                )
            };
            relate(
                pkg,
                &sheet,
                id,
                &format!("{RELATION}/slicer"),
                &format!("../slicers/slicer{lists}.xml"),
            )?;
            let ext = format!(
                "{open}><x14:slicerList xmlns:x14=\"{X14}\"><x14:slicer xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" r:id=\"{id}\"/></x14:slicerList></ext>"
            );
            let xml = extend(&pkg.read_text(&sheet)?, &ext)?;
            pkg.write(&sheet, xml.into_bytes());
        }
        for l in &s.slicers {
            if !written.insert(&l.cache) {
                continue;
            }
            let caches = written.len();
            let path = format!("xl/slicerCaches/slicerCache{caches}.xml");
            let content = match &l.of {
                SlicerOf::Table { table, column } => format!(
                    "<extLst><x:ext xmlns:x=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" uri=\"{{2F2917AC-EB37-4324-AD4E-5DD8C200BD13}}\" xmlns:x15=\"{X15}\"><x15:tableSlicerCache tableId=\"{}\" column=\"{}\"/></x:ext></extLst>",
                    before + table + 1,
                    column + 1
                ),
                SlicerOf::Old {
                    pivots,
                    source,
                    items,
                    ..
                } => {
                    let mut content = String::from("<pivotTables>");
                    for (tab, name) in pivots {
                        content.push_str(&format!(
                            "<pivotTable tabId=\"{tab}\" name=\"{}\"/>",
                            attr_text(name)
                        ));
                    }
                    content.push_str(&format!(
                        "</pivotTables><data><tabular pivotCacheId=\"{source}\"><items count=\"{}\">",
                        items.len()
                    ));
                    for (x, chosen, there) in items {
                        let chosen = if *chosen { " s=\"1\"" } else { "" };
                        let there = if *there { "" } else { " nd=\"1\"" };
                        content.push_str(&format!("<i x=\"{x}\"{chosen}{there}/>"));
                    }
                    content.push_str("</items></tabular></data>");
                    content
                }
                SlicerOf::Pivots { pivots, field } => {
                    let mut content = String::from("<pivotTables>");
                    for (sheet, pivot) in pivots {
                        renewed.insert(pivots_before(*sheet) + pivot + 1);
                        content.push_str(&format!(
                            "<pivotTable tabId=\"{}\" name=\"{}\"/>",
                            sheet + 1,
                            attr_text(&plan.sheets[*sheet].pivots[*pivot].name)
                        ));
                    }
                    content.push_str("</pivotTables>");
                    let (sheet, pivot) = pivots[0];
                    let id = numbered(pkg, pivots_before(sheet) + pivot + 1)?;
                    let shape = &plan.sheets[sheet].pivots[pivot].shape;
                    let shape = shape.as_ref().ok_or("a pivot table has no labels")?;
                    let found = shape.labels.iter().find(|(f, _)| f == field);
                    let (_, all) = found.ok_or("the field of a slicer has no labels")?;
                    content.push_str(&labels(id, all));
                    content
                }
            };
            let xml = format!(
                "{HEAD}<slicerCacheDefinition xmlns=\"{X14}\" name=\"{}\" sourceName=\"{}\">{content}</slicerCacheDefinition>",
                attr_text(&l.cache),
                attr_text(&l.column),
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
            names[usize::from(!of_pivots(l))]
                .push_str(&format!("<x14:slicerCache r:id=\"{id}\"/>"));
        }
    }
    for pivot in renewed {
        renew(pkg, pivot)?;
    }
    let book = "xl/workbook.xml";
    let [pivots, tables] = names;
    if !pivots.is_empty() {
        let ext = format!(
            "<ext uri=\"{{BBE1A952-AA13-448e-AADC-164F8A28A991}}\" xmlns:x14=\"{X14}\"><x14:slicerCaches>{pivots}</x14:slicerCaches></ext>"
        );
        let xml = extend(&pkg.read_text(book)?, &ext)?;
        pkg.write(book, xml.into_bytes());
    }
    if !tables.is_empty() {
        let ext = format!(
            "<ext uri=\"{{46BE6895-7355-4a93-B00E-2C351335B9C9}}\" xmlns:x15=\"{X15}\"><x15:slicerCaches xmlns:x14=\"{X14}\">{tables}</x15:slicerCaches></ext>"
        );
        let xml = extend(&pkg.read_text(book)?, &ext)?;
        pkg.write(book, xml.into_bytes());
    }
    let types_part = "[Content_Types].xml";
    let xml = before_end(&pkg.read_text(types_part)?, &types)?;
    pkg.write(types_part, xml.into_bytes());
    Ok(())
}
