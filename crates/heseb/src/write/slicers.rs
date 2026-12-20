//! Slicers of tables and of pivot tables. The writer does not know them: it puts a box in their
//! place, which stays in the file for programs that do not know them either.

use std::collections::{BTreeMap, BTreeSet, HashSet};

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

/// Whether it is a timeline.
fn is_timeline(s: &PlanSlicer) -> bool {
    matches!(s.of, SlicerOf::Timeline { .. })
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
    if is_timeline(s) {
        return Some(format!(
            "{before}<mc:AlternateContent xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\"><mc:Choice xmlns:tsle=\"http://schemas.microsoft.com/office/drawing/2012/timeslicer\" Requires=\"tsle\"><xdr:graphicFrame macro=\"\"><xdr:nvGraphicFramePr><xdr:cNvPr id=\"{id}\" name=\"{name}\"{alt}/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr><xdr:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/></xdr:xfrm><a:graphic><a:graphicData uri=\"http://schemas.microsoft.com/office/drawing/2012/timeslicer\"><tsle:timeslicer name=\"{name}\"/></a:graphicData></a:graphic></xdr:graphicFrame></mc:Choice><mc:Fallback>{shape}</mc:Fallback></mc:AlternateContent>{}",
            &xml[end..]
        ));
    }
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
/// slicers, or with timelines.
fn renew(pkg: &mut Package<'_>, pivot: usize, version: &str) -> Result<(), String> {
    let part = format!("xl/pivotTables/pivotTable{pivot}.xml");
    let set = [("updatedVersion", version), ("createdVersion", version)];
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
            let here =
                || (s.slicers.iter()).filter(move |l| !is_timeline(l) && of_pivots(l) == pivots);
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
            if is_timeline(l) || !written.insert(&l.cache) {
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
                SlicerOf::Timeline { .. } => continue,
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
        renew(pkg, pivot, "4")?;
    }
    timelines(plan, pkg, &mut types)?;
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

/// Puts the timelines of a plan into the file: one list for each sheet that
/// has some, what each remembers, and the days it chooses as a filter of
/// its pivot tables.
fn timelines(plan: &Plan, pkg: &mut Package<'_>, types: &mut String) -> Result<(), String> {
    let lost = || "a pivot table was written in an unknown form".to_owned();
    let pivots_before =
        |sheet: usize| -> usize { plan.sheets[..sheet].iter().map(|s| s.pivots.len()).sum() };
    let mut lists = 0;
    let mut caches = String::new();
    let mut written: HashSet<&str> = HashSet::new();
    let mut renewed: BTreeSet<usize> = BTreeSet::new();
    // The days each pivot table counts, by the number of its part.
    let mut filters: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for (i, s) in plan.sheets.iter().enumerate() {
        let here: Vec<&PlanSlicer> = s.slicers.iter().filter(|l| is_timeline(l)).collect();
        if here.is_empty() {
            continue;
        }
        lists += 1;
        let path = format!("xl/timelines/timeline{lists}.xml");
        let mut list = format!(
            "{HEAD}<timelines xmlns=\"{X15}\" xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\" mc:Ignorable=\"x\" xmlns:x=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">"
        );
        for l in &here {
            let SlicerOf::Timeline { timed, level, .. } = &l.of else {
                continue;
            };
            let level = match level {
                crate::model::TimelineLevel::Years => 0,
                crate::model::TimelineLevel::Quarters => 1,
                crate::model::TimelineLevel::Months => 2,
                crate::model::TimelineLevel::Days => 3,
            };
            let caption = match &l.title {
                Some(t) => format!(" caption=\"{}\"", attr_text(t)),
                None => format!(" caption=\"{}\" showHeader=\"0\"", attr_text(&l.column)),
            };
            let scroll = timed.moment(timed.days.map_or(timed.bounds.0, |d| d.0));
            list.push_str(&format!(
                "<timeline name=\"{}\" cache=\"{}\"{caption} level=\"{level}\" selectionLevel=\"{level}\" scrollPosition=\"{scroll}\" style=\"{}\"/>",
                attr_text(&l.name),
                attr_text(&l.cache),
                l.style
            ));
        }
        list.push_str("</timelines>");
        pkg.write(&path, list.into_bytes());
        types.push_str(&format!(
            "<Override PartName=\"/{path}\" ContentType=\"application/vnd.ms-excel.timeline+xml\"/>"
        ));
        let sheet = format!("xl/worksheets/sheet{}.xml", i + 1);
        relate(
            pkg,
            &sheet,
            "rIdTimelines",
            "http://schemas.microsoft.com/office/2011/relationships/timeline",
            &format!("../timelines/timeline{lists}.xml"),
        )?;
        let ext = format!(
            "<ext uri=\"{{7E03D99C-DC04-49d9-9315-930204A7B6E9}}\" xmlns:x15=\"{X15}\"><x15:timelineRefs><x15:timelineRef xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" r:id=\"rIdTimelines\"/></x15:timelineRefs></ext>"
        );
        let xml = extend(&pkg.read_text(&sheet)?, &ext)?;
        pkg.write(&sheet, xml.into_bytes());
        for l in here {
            let SlicerOf::Timeline {
                pivots, timed, old, ..
            } = &l.of
            else {
                continue;
            };
            if !written.insert(&l.cache) {
                continue;
            }
            let n = written.len();
            let mut content = String::from("<pivotTables>");
            // Those of the workbook show what they filter already.
            for (tab, name) in old.iter().flat_map(|o| &o.0) {
                content.push_str(&format!(
                    "<pivotTable tabId=\"{tab}\" name=\"{}\"/>",
                    attr_text(name)
                ));
            }
            for (sheet, pivot) in pivots {
                let number = pivots_before(*sheet) + pivot + 1;
                renewed.insert(number);
                content.push_str(&format!(
                    "<pivotTable tabId=\"{}\" name=\"{}\"/>",
                    sheet + 1,
                    attr_text(&plan.sheets[*sheet].pivots[*pivot].name)
                ));
                if let Some((from, to)) = timed.days {
                    let mine = filters.entry(number).or_default();
                    mine.push(format!(
                        "<filter fld=\"{}\" type=\"dateBetween\" evalOrder=\"-1\" id=\"{}\" name=\"{}\"><autoFilter ref=\"A1\"><filterColumn colId=\"0\"><customFilters and=\"1\"><customFilter operator=\"greaterThanOrEqual\" val=\"{}\"/><customFilter operator=\"lessThanOrEqual\" val=\"{}\"/></customFilters></filterColumn></autoFilter><extLst><ext uri=\"{{0605FD5F-26C8-4aeb-8148-2DB25E43C511}}\" xmlns:x15=\"{X15}\"><x15:pivotFilter useWholeDay=\"1\"/></ext></extLst></filter>",
                        timed.field,
                        mine.len() + 1,
                        attr_text(&l.column),
                        timed.stored(from),
                        timed.stored(to)
                    ));
                }
            }
            content.push_str("</pivotTables>");
            let id = match (old, pivots.first()) {
                (Some(o), _) => o.1,
                (None, Some((sheet, pivot))) => numbered(pkg, pivots_before(*sheet) + pivot + 1)?,
                (None, None) => return Err(lost()),
            };
            let (kind, chosen) = match timed.days {
                Some((from, to)) => (
                    "dateBetween",
                    format!(
                        "<selection startDate=\"{}\" endDate=\"{}\"/>",
                        timed.moment(from),
                        timed.moment(to)
                    ),
                ),
                None => ("unknown", String::new()),
            };
            content.push_str(&format!(
                "<state minimalRefreshVersion=\"6\" lastRefreshVersion=\"6\" pivotCacheId=\"{id}\" filterType=\"{kind}\">{chosen}<bounds startDate=\"{}\" endDate=\"{}\"/></state>",
                timed.moment(timed.bounds.0),
                timed.moment(timed.bounds.1)
            ));
            let path = format!("xl/timelineCaches/timelineCache{n}.xml");
            let xml = format!(
                "{HEAD}<timelineCacheDefinition xmlns=\"{X15}\" xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\" mc:Ignorable=\"x\" xmlns:x=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" name=\"{}\" sourceName=\"{}\">{content}</timelineCacheDefinition>",
                attr_text(&l.cache),
                attr_text(&l.column),
            );
            pkg.write(&path, xml.into_bytes());
            types.push_str(&format!(
                "<Override PartName=\"/{path}\" ContentType=\"application/vnd.ms-excel.timelineCache+xml\"/>"
            ));
            let id = format!("rIdTimelineCache{n}");
            relate(
                pkg,
                "xl/workbook.xml",
                &id,
                "http://schemas.microsoft.com/office/2011/relationships/timelineCache",
                &format!("timelineCaches/timelineCache{n}.xml"),
            )?;
            caches.push_str(&format!("<x15:timelineCacheRef r:id=\"{id}\"/>"));
        }
    }
    for (number, all) in filters {
        let part = format!("xl/pivotTables/pivotTable{number}.xml");
        let xml = pkg.read_text(&part)?;
        // The filters stand right after the look.
        let at = xml.find("<pivotTableStyleInfo").ok_or_else(lost)?;
        let at = at + xml[at..].find("/>").ok_or_else(lost)? + 2;
        let xml = format!(
            "{}<filters count=\"{}\">{}</filters>{}",
            &xml[..at],
            all.len(),
            all.concat(),
            &xml[at..]
        );
        pkg.write(&part, xml.into_bytes());
    }
    for pivot in renewed {
        renew(pkg, pivot, "6")?;
        // And its source.
        let part = format!("xl/pivotTables/pivotTable{pivot}.xml");
        let source = relationships(pkg, &part)?
            .into_iter()
            .find(|(_, kind, _)| kind.ends_with("/pivotCacheDefinition"))
            .map(|(_, _, target)| target)
            .ok_or_else(lost)?;
        let set = [("createdVersion", "6"), ("refreshedVersion", "6")];
        let xml = set_attributes(&pkg.read_text(&source)?, 0, "pivotCacheDefinition", &set);
        let xml = xml.ok().flatten().ok_or_else(lost)?;
        pkg.write(&source, xml.into_bytes());
    }
    if !caches.is_empty() {
        let book = "xl/workbook.xml";
        let ext = format!(
            "<ext uri=\"{{D0CA8CA8-9F24-4464-BF8E-62219DCF47F9}}\" xmlns:x15=\"{X15}\"><x15:timelineCacheRefs>{caches}</x15:timelineCacheRefs></ext>"
        );
        let xml = extend(&pkg.read_text(book)?, &ext)?;
        pkg.write(book, xml.into_bytes());
    }
    Ok(())
}
