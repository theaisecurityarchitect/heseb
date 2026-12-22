//! Parts of one workbook put into another, and taken out of it.
//!
//! The workbook they come from is one Heseb has just written, so its form is
//! known. The one they go into may come from anywhere: its elements may carry
//! other prefixes, and whatever is not understood there stays as it is.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range as Span;

use super::Work;
use super::add::Which;
use super::fill::replace;
use super::grow::{printed, range_text};
use super::insert::recounted;
use super::patch::{self, Change};
use super::shape::{Free, hash, new_marks, without_hollow};
use serde_json::Value as Json;

use crate::addr::{CellRef, Range};
use crate::decode::suggest;
use crate::formula::parse::parse_stored;
use crate::package::{Package, is_external, rels_of, resolve};
use crate::xml::{Reader, Token, XmlError, attr, attr_local, escape_attr, local, unescape};

pub(super) const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
pub(super) const RELATION: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const RELATIONS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
pub(super) const TYPES: &str = "[Content_Types].xml";

/// The most pieces the cells of one rule are cut into.
const MAX_PIECES: usize = 5000;
/// The most steps to find and cut the cells of rules.
const MAX_STEPS: usize = 50_000_000;
/// The most bytes that are brought over.
const MAX_BROUGHT: usize = 256 << 20;

/// The elements of a sheet in the order they have to have.
const ORDER: [&str; 39] = [
    "sheetPr",
    "dimension",
    "sheetViews",
    "sheetFormatPr",
    "cols",
    "sheetData",
    "sheetCalcPr",
    "sheetProtection",
    "protectedRanges",
    "scenarios",
    "autoFilter",
    "sortState",
    "dataConsolidate",
    "customSheetViews",
    "mergeCells",
    "phoneticPr",
    "conditionalFormatting",
    "dataValidations",
    "hyperlinks",
    "printOptions",
    "pageMargins",
    "pageSetup",
    "headerFooter",
    "rowBreaks",
    "colBreaks",
    "customProperties",
    "cellWatches",
    "ignoredErrors",
    "smartTags",
    "drawing",
    "legacyDrawing",
    "legacyDrawingHF",
    "drawingHF",
    "picture",
    "oleObjects",
    "controls",
    "webPublishItems",
    "tableParts",
    "extLst",
];

/// Lists of a sheet that may not be there without an entry.
const HOLLOW: [&str; 9] = [
    "dataValidations",
    "hyperlinks",
    "conditionalFormattings",
    "sparklines",
    "sparklineGroup",
    "sparklineGroups",
    "ext",
    "extLst",
    "controls",
];

/// What is taken out of a sheet.
#[derive(Debug, Default)]
pub(super) struct Cut {
    pub(super) notes: Vec<Range>,
    pub(super) links: Vec<Range>,
    pub(super) validations: Vec<Range>,
    pub(super) conditional: Vec<Range>,
    pub(super) sparklines: Vec<Range>,
    pub(super) drawn: Vec<(&'static str, Which)>,
    pub(super) path: String,
}

/// An element right under the outermost one.
pub(super) struct Top<'x> {
    pub(super) name: &'x str,
    pub(super) attrs: &'x str,
    pub(super) all: Span<usize>,
    /// What stands in it; `None` for an empty tag.
    pub(super) inner: Option<Span<usize>>,
}

/// The outermost element and what stands right under it.
pub(super) struct Tops<'x> {
    /// The prefix of the outermost element, with its colon.
    pub(super) prefix: &'x str,
    pub(super) attrs: &'x str,
    /// Where its end tag begins.
    pub(super) end: usize,
    pub(super) all: Vec<Top<'x>>,
}

impl Tops<'_> {
    pub(super) fn find(&self, name: &str) -> Option<&Top<'_>> {
        self.all.iter().find(|t| t.name == name)
    }

    /// Where a new element goes.
    pub(super) fn place(&self, name: &str) -> usize {
        let rank = |n: &str| {
            let n = if n == "AlternateContent" {
                "controls"
            } else {
                n
            };
            ORDER.iter().position(|o| *o == n).unwrap_or(ORDER.len())
        };
        let own = rank(name);
        let next = self.all.iter().find(|t| rank(t.name) > own);
        next.map_or(self.end, |t| t.all.start)
    }
}

/// The text of a part whose outermost element is not an empty tag.
pub(super) fn opened(xml: String) -> Result<String, XmlError> {
    let mut r = Reader::new(&xml);
    while let Some((t, span)) = r.next_token()? {
        if let Token::Start { name, empty, .. } = t {
            if !empty {
                return Ok(xml);
            }
            let head = xml[..span.end].trim_end_matches('>').trim_end_matches('/');
            return Ok(format!("{head}></{name}>{}", &xml[span.end..]));
        }
    }
    Ok(xml)
}

pub(super) fn tops(xml: &str) -> Result<Tops<'_>, XmlError> {
    let mut out = Tops {
        prefix: "",
        attrs: "",
        end: xml.len(),
        all: Vec::new(),
    };
    let mut r = Reader::new(xml);
    let mut root = false;
    while let Some((t, span)) = r.next_token()? {
        match t {
            Token::Start { name, attrs, .. } if !root => {
                root = true;
                out.prefix = &name[..name.len() - local(name).len()];
                out.attrs = attrs;
            }
            Token::Start { name, attrs, empty } => {
                let (inner, end) = if empty {
                    (None, span.end)
                } else {
                    let (inner, end) = r.skip_element()?;
                    (Some(inner), end)
                };
                out.all.push(Top {
                    name: local(name),
                    attrs,
                    all: span.start..end,
                    inner,
                });
            }
            Token::End { .. } => out.end = span.start,
            _ => {}
        }
    }
    Ok(out)
}

/// An element with more attributes in front of its own.
pub(super) fn with(element: &str, more: &str) -> String {
    let at = element
        .find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')
        .unwrap_or(element.len());
    format!("{}{more}{}", &element[..at], &element[at..])
}

/// The declarations of prefixes in the attributes of an element that those of
/// another one lack.
fn declared(here: &str, there: &str) -> String {
    let mut out = String::new();
    for a in crate::xml::Attrs::new(here).flatten() {
        let same = || attr(there, a.name).is_some_and(|v| v == unescape(a.raw));
        if a.name.starts_with("xmlns") && !same() {
            out.push_str(&format!(
                " {}=\"{}\"",
                a.name,
                escape_attr(&unescape(a.raw))
            ));
        }
    }
    out
}

/// Puts entries into a list of a sheet, at its end, or makes the list.
pub(super) fn join_list(xml: &str, name: &str, entries: &str) -> Result<String, XmlError> {
    let t = tops(xml)?;
    let (at, new) = match t.find(name) {
        Some(Top {
            inner: Some(inner), ..
        }) => (inner.end..inner.end, entries.to_owned()),
        Some(top) => {
            let head = xml[top.all.clone()].trim_end_matches("/>");
            (
                top.all.clone(),
                format!("{head}>{entries}</{}{name}>", t.prefix),
            )
        }
        None => {
            let at = t.place(name);
            (
                at..at,
                format!("<{name} xmlns=\"{MAIN}\">{entries}</{name}>"),
            )
        }
    };
    Ok(replace(xml, 0..xml.len(), &[(at, new)]))
}

/// Cells to take away, so that those near others are found quickly.
pub(super) struct Cells {
    /// By their first rows.
    all: Vec<Range>,
    /// The last row of each and of all before it.
    reach: Vec<u32>,
    steps: std::cell::Cell<usize>,
}

impl Cells {
    pub(super) fn new(cells: &[Range]) -> Self {
        let mut all = cells.to_vec();
        all.sort_unstable_by_key(|r| (r.r1, r.c1, r.r2, r.c2));
        all.dedup();
        let mut last = 0;
        let reach = (all.iter())
            .map(|r| {
                last = r.r2.max(last);
                last
            })
            .collect();
        Self {
            all,
            reach,
            steps: std::cell::Cell::new(0),
        }
    }

    fn work(&self, n: usize) -> Result<(), String> {
        let done = self.steps.get().saturating_add(n);
        self.steps.set(done);
        if done > MAX_STEPS {
            return Err("too many rules and cells to take apart at a time".into());
        }
        Ok(())
    }

    /// Those that share cells with a range.
    pub(super) fn near(&self, r: &Range) -> Result<Vec<Range>, String> {
        let mut out = Vec::new();
        let mut i = self.all.partition_point(|c| c.r1 <= r.r2);
        let end = i;
        while i > 0 && self.reach[i - 1] >= r.r1 {
            i -= 1;
            if self.all[i].overlaps(r) {
                out.push(self.all[i]);
            }
        }
        self.work(end - i + 1)?;
        Ok(out)
    }

    pub(super) fn holds(&self, at: &Range) -> Result<bool, String> {
        Ok(!self.near(at)?.is_empty())
    }

    /// What is left of a range.
    fn without(&self, from: Range) -> Result<Vec<Range>, String> {
        let mut left = vec![from];
        for c in self.near(&from)? {
            self.work(left.len())?;
            let mut next = Vec::with_capacity(left.len() + 3);
            for r in left {
                if !r.overlaps(&c) {
                    next.push(r);
                    continue;
                }
                let (top, bottom) = (r.r1.max(c.r1), r.r2.min(c.r2));
                if r.r1 < c.r1 {
                    next.push(Range { r2: c.r1 - 1, ..r });
                }
                if r.c1 < c.c1 {
                    next.push(Range {
                        r1: top,
                        r2: bottom,
                        c1: r.c1,
                        c2: c.c1 - 1,
                    });
                }
                if r.c2 > c.c2 {
                    next.push(Range {
                        r1: top,
                        r2: bottom,
                        c1: c.c2 + 1,
                        c2: r.c2,
                    });
                }
                if r.r2 > c.r2 {
                    next.push(Range { r1: c.r2 + 1, ..r });
                }
            }
            left = next;
        }
        Ok(left)
    }
}

/// What is left of the cells of a rule.
enum Left {
    All,
    None,
    /// The cells, and how far the first of them has moved.
    Some(String, (i64, i64)),
}

fn left_of(list: &str, cut: &Cells) -> Result<Left, String> {
    let words = list.split_ascii_whitespace().map(Range::parse);
    let Some(all) = words.collect::<Option<Vec<Range>>>() else {
        return Ok(Left::All);
    };
    let mut left = Vec::new();
    for r in &all {
        left.extend(cut.without(*r)?);
        if left.len() > MAX_PIECES.max(all.len()) {
            return Err("the cells of a rule fall into too many pieces".into());
        }
    }
    if left == all {
        return Ok(Left::All);
    }
    let first = |l: &[Range]| {
        let r = l.iter().map(|r| r.r1).min()?;
        Some((i64::from(r), i64::from(l.iter().map(|r| r.c1).min()?)))
    };
    let (Some(a), Some(b)) = (first(&all), first(&left)) else {
        return Ok(Left::None);
    };
    let text: Vec<String> = left.into_iter().map(range_text).collect();
    Ok(Left::Some(text.join(" "), (b.0 - a.0, b.1 - a.1)))
}

/// A sheet without some of its rules, links and small charts.
fn without_rules(xml: String, cut: &Cut) -> Result<String, String> {
    let bad = |e: XmlError| format!("a sheet cannot be read: {e}");
    let none = [
        &cut.validations,
        &cut.conditional,
        &cut.sparklines,
        &cut.links,
    ];
    if none.iter().all(|l| l.is_empty()) {
        return Ok(xml);
    }
    let xml = without_links(xml, &Cells::new(&cut.links))?;
    let conditional = Cells::new(&cut.conditional);
    let validations = Cells::new(&cut.validations);
    let sparklines = Cells::new(&cut.sparklines);
    // Rules of the newer kind say their cells at their end.
    let mut later: Vec<String> = Vec::new();
    let newer = |at: &patch::Element<'_>| {
        matches!(
            at.name,
            "conditionalFormatting" | "dataValidation" | "sparkline"
        ) && attr(at.attrs, "sqref").is_none()
    };
    patch::map_elements(&xml, &mut |at| {
        if at.name == "sheetData" {
            return Change::skip();
        }
        if newer(at) {
            later.push(String::new());
        } else if at.name == "sqref" {
            if let (Some(l), Some(t)) = (later.last_mut(), at.text) {
                *l = unescape(t).into_owned();
            }
        }
        Change::default()
    })
    .map_err(bad)?;
    let mut later = later.into_iter();
    // The cells a rule keeps, how far its first one moved, and how deep it
    // stands: what follows it on its level or above is not its own.
    let mut now: Option<(String, (i64, i64), usize)> = None;
    let mut problem: Option<String> = None;
    let out = patch::map_elements(&xml, &mut |at| {
        if now.as_ref().is_some_and(|n| at.depth <= n.2) {
            now = None;
        }
        let cells = match at.name {
            "sheetData" => return Change::skip(),
            "conditionalFormatting" => &conditional,
            "dataValidation" => &validations,
            "sparkline" => &sparklines,
            "sqref" => return Change::text(now.as_ref().map(|n| n.0.clone())),
            "formula" | "formula1" | "formula2" | "f" if at.parent != "sparkline" => {
                let Some((_, by, _)) = now.as_ref().filter(|n| n.1 != (0, 0)) else {
                    return Change::default();
                };
                let Some(text) = at.text.map(unescape).filter(|t| !t.trim().is_empty()) else {
                    return Change::default();
                };
                let e = parse_stored(text.trim()).ok();
                let new = e.and_then(|e| crate::build::shift(&e, by.0, by.1));
                if new.is_none() {
                    problem.get_or_insert(format!(
                        "a rule loses its first cell, and its formula {text} cannot be written for another one"
                    ));
                }
                return Change::text(new.map(|e| printed(&e)));
            }
            _ => return Change::default(),
        };
        now = None;
        let own = attr(at.attrs, "sqref").map(std::borrow::Cow::into_owned);
        let in_attribute = own.is_some();
        let list = own.or_else(|| later.next()).unwrap_or_default();
        match left_of(&list, cells) {
            Ok(Left::All) => Change::default(),
            Ok(Left::None) => Change::gone(),
            Ok(Left::Some(text, by)) => {
                now = Some((text.clone(), by, at.depth));
                if in_attribute {
                    Change::attr("sqref", text)
                } else {
                    Change::default()
                }
            }
            Err(e) => {
                problem.get_or_insert(e);
                Change::default()
            }
        }
    })
    .map_err(bad)?;
    if let Some(p) = problem {
        return Err(p);
    }
    let Some(out) = out else {
        return Ok(xml);
    };
    tidy(out).map_err(bad)
}

/// A sheet without empty lists, and with the numbers of their entries right.
fn tidy(xml: String) -> Result<String, XmlError> {
    let xml = without_hollow(xml, &HOLLOW)?;
    Ok(recounted(&xml)?.unwrap_or(xml))
}

fn without_links(xml: String, cut: &Cells) -> Result<String, String> {
    let bad = |e: XmlError| format!("a sheet cannot be read: {e}");
    if cut.all.is_empty() {
        return Ok(xml);
    }
    let mut new: Vec<(Span<usize>, String)> = Vec::new();
    {
        let t = tops(&xml).map_err(bad)?;
        let Some(list) = t.find("hyperlinks") else {
            return Ok(xml);
        };
        let inner = &xml[list.all.clone()];
        for h in tops(inner).map_err(bad)?.all {
            let cells = attr(h.attrs, "ref").unwrap_or_default();
            let left = match left_of(&cells, cut)? {
                Left::All => continue,
                Left::None => String::new(),
                Left::Some(list, _) => {
                    let mut out = String::new();
                    for one in list.split(' ') {
                        let set = [("ref", one)];
                        let all = &inner[h.all.clone()];
                        let one = patch::set_attributes(all, 0, "hyperlink", &set);
                        out.push_str(&one.map_err(bad)?.unwrap_or_default());
                    }
                    out
                }
            };
            let from = list.all.start;
            new.push((from + h.all.start..from + h.all.end, left));
        }
    }
    if new.is_empty() {
        return Ok(xml);
    }
    tidy(replace(&xml, 0..xml.len(), &new)).map_err(bad)
}

/// The shapes of an old drawing, by their tags alone: it need not be good XML.
fn old_shapes(vml: &str) -> Vec<Span<usize>> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(i) = vml[at..].find("<v:shape").map(|i| at + i) {
        let after = vml[i + 8..].chars().next();
        if !after.is_some_and(|c| c.is_ascii_whitespace() || c == '>') {
            at = i + 8;
            continue;
        }
        let Some(end) = vml[i..].find("</v:shape>") else {
            break;
        };
        at = i + end + "</v:shape>".len();
        out.push(i..at);
    }
    out
}

/// The cell an old shape is the note of.
fn note_of(shape: &str) -> Option<(u32, u32)> {
    if !shape.contains("ObjectType=\"Note\"") {
        return None;
    }
    let num = |name: &str| {
        let open = format!("<x:{name}>");
        let from = shape.find(&open)? + open.len();
        let to = from + shape[from..].find('<')?;
        shape[from..to].trim().parse::<u32>().ok()
    };
    Some((num("Row")?, num("Column")?))
}

/// The blocks of numbers the shapes of an old drawing have.
fn blocks(vml: &str) -> Vec<u32> {
    let mut out = Vec::new();
    let mut rest = vml;
    while let Some(i) = rest.find("<o:idmap") {
        rest = &rest[i + 8..];
        let tag = rest.split('>').next().unwrap_or_default();
        let data = tag.split("data=").nth(1).unwrap_or_default();
        let data = data.trim_start_matches(['"', '\'']);
        let end = data.find(['"', '\'']).unwrap_or(0);
        out.extend(
            data[..end]
                .split(',')
                .filter_map(|n| n.trim().parse::<u32>().ok()),
        );
    }
    out
}

/// One relationship of a part.
#[derive(Debug, Clone)]
pub(super) struct Rel {
    pub(super) id: String,
    pub(super) kind: String,
    pub(super) target: String,
    pub(super) external: bool,
}

pub(super) fn rels(pkg: &mut Package<'_>, part: &str) -> Result<Vec<Rel>, String> {
    let name = rels_of(part);
    if !pkg.has(&name) {
        return Ok(Vec::new());
    }
    let text = pkg.read_text(&name)?;
    let mut out = Vec::new();
    patch::map_elements(&text, &mut |at| {
        if at.name == "Relationship" {
            let get = |k: &str| attr(at.attrs, k).unwrap_or_default().into_owned();
            let external = is_external(at.attrs);
            let target = get("Target");
            let target = if external {
                Some(target)
            } else {
                resolve(part, &target)
            };
            out.extend(target.map(|target| Rel {
                id: get("Id"),
                kind: get("Type"),
                target,
                external,
            }));
        }
        Change::default()
    })
    .map_err(|e| format!("the part {name} cannot be read: {e}"))?;
    Ok(out)
}

/// Adds relationships to a part, and gives their names.
pub(super) fn relate(
    pkg: &mut Package<'_>,
    part: &str,
    new: &[(String, String, bool)],
) -> Result<Vec<String>, String> {
    if new.is_empty() {
        return Ok(Vec::new());
    }
    let name = rels_of(part);
    let bad = |e: XmlError| format!("the part {name} cannot be read: {e}");
    let text = if pkg.has(&name) {
        opened(pkg.read_text(&name)?).map_err(bad)?
    } else {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"{RELATIONS}\"></Relationships>"
        )
    };
    let taken: HashSet<String> = rels(pkg, part)?.into_iter().map(|r| r.id).collect();
    let t = tops(&text).map_err(bad)?;
    let mut next = t.all.len() + 1;
    let mut ids = Vec::new();
    let mut more = String::new();
    for (kind, target, external) in new {
        let mut id = format!("rId{next}");
        while taken.contains(&id) {
            next += 1;
            id = format!("rId{next}");
        }
        next += 1;
        let (target, mode) = if *external {
            (escape_attr(target).into_owned(), " TargetMode=\"External\"")
        } else {
            (format!("/{}", escape_attr(target)), "")
        };
        more.push_str(&format!(
            "<{}Relationship Id=\"{id}\" Type=\"{}\" Target=\"{target}\"{mode}/>",
            t.prefix,
            escape_attr(kind),
        ));
        ids.push(id);
    }
    let out = replace(&text, 0..text.len(), &[(t.end..t.end, more)]);
    pkg.write(&name, out.into_bytes());
    Ok(ids)
}

/// The parts something leads to.
pub(super) fn live(pkg: &mut Package<'_>) -> Result<HashSet<String>, String> {
    let mut out: HashSet<String> = HashSet::new();
    let mut todo: Vec<String> = vec![String::new()];
    while let Some(p) = todo.pop() {
        for r in rels(pkg, &p)? {
            if !r.external && out.insert(r.target.to_lowercase()) {
                todo.push(r.target);
            }
        }
    }
    Ok(out)
}

/// Something that floats above the cells.
#[derive(Debug, Default)]
pub(super) struct Drawn {
    /// The word for its kind; `None` for what has none.
    pub(super) kind: Option<&'static str>,
    pub(super) name: String,
    /// Its title, if it is a chart, or else what stands for it.
    pub(super) title: String,
    pub(super) at: Option<CellRef>,
    all: Span<usize>,
}

/// The text of the title of a chart.
fn title(xml: &str) -> String {
    let mut r = Reader::new(xml);
    // Charts of the newer kinds say it twice, first as a whole.
    let (mut out, mut whole) = (String::new(), String::new());
    while let Ok(Some((t, _))) = r.next_token() {
        match t {
            Token::Start { name, empty, .. } => match local(name) {
                "v" if !empty => whole.push_str(&r.text().unwrap_or_default()),
                "t" if !empty => out.push_str(&r.text().unwrap_or_default()),
                "plotArea" => break,
                _ => {}
            },
            Token::End { name } if local(name) == "title" => break,
            _ => {}
        }
    }
    if whole.is_empty() { out } else { whole }
}

/// What floats above the cells in a drawing.
pub(super) fn drawn(pkg: &mut Package<'_>, part: &str) -> Result<Vec<Drawn>, String> {
    let bad = |e: XmlError| format!("the part {part} cannot be read: {e}");
    let text = pkg.read_text(part)?;
    let links = rels(pkg, part)?;
    let mut out = Vec::new();
    for t in tops(&text).map_err(bad)?.all {
        let mut one = Drawn {
            all: t.all.clone(),
            ..Drawn::default()
        };
        let (mut col, mut row) = (None, None);
        let mut chart: Option<String> = None;
        patch::map_elements(&text[t.all.clone()], &mut |at| {
            let num = || at.text.and_then(|t| t.trim().parse::<u32>().ok());
            match at.name {
                "Fallback" => return Change::skip(),
                "col" if at.parent == "from" => col = num(),
                "row" if at.parent == "from" => row = num(),
                "graphicFrame" | "pic" | "grpSp" | "sp" | "cxnSp" if one.kind.is_none() => {
                    one.kind = match at.name {
                        "graphicFrame" => Some(""),
                        "pic" => Some("images"),
                        _ => Some("shapes"),
                    };
                }
                "cNvPr" if one.name.is_empty() => {
                    one.name = attr(at.attrs, "name").unwrap_or_default().into_owned();
                    one.title = attr(at.attrs, "descr").unwrap_or_default().into_owned();
                }
                "cNvSpPr" if attr(at.attrs, "txBox").is_some_and(|v| v == "1" || v == "true") => {
                    if one.kind == Some("shapes") && at.path.iter().all(|n| *n != "grpSp") {
                        one.kind = Some("text_boxes");
                    }
                }
                "chart" if one.kind == Some("") => {
                    chart = attr_local(at.attrs, "id").map(std::borrow::Cow::into_owned);
                    one.kind = Some("charts");
                }
                _ => {}
            }
            Change::default()
        })
        .map_err(bad)?;
        one.kind = one.kind.filter(|k| !k.is_empty());
        one.at = row.zip(col).map(|(r, c)| CellRef::new(r, c));
        let target = chart.and_then(|id| links.iter().find(|r| r.id == id));
        if let Some(r) = target.filter(|r| !r.external && pkg.has(&r.target)) {
            let said = title(&pkg.read_text(&r.target)?);
            if !said.is_empty() {
                one.title = said;
            }
        }
        if one.kind.is_some() || !one.name.is_empty() {
            out.push(one);
        }
    }
    Ok(out)
}

/// The drawing of a sheet.
pub(super) fn drawing_of(pkg: &mut Package<'_>, sheet: &str) -> Result<Option<String>, String> {
    let all = rels(pkg, sheet)?;
    let mut all = all.into_iter().filter(|r| r.kind.ends_with("/drawing"));
    Ok(all.next().map(|r| r.target).filter(|t| pkg.has(t)))
}

/// How many things of one kind a listing of a sheet names.
const MAX_LISTED: usize = 200;

/// What a sheet has beside its cells, for somebody who wants to change it.
pub(super) fn listed(
    pkg: &mut Package<'_>,
    part: &str,
    sheet: &str,
) -> Result<serde_json::Map<String, Json>, String> {
    let bad = |e: XmlError| format!("the part {part} cannot be read: {e}");
    let mut lists: BTreeMap<&str, Vec<Json>> = BTreeMap::new();
    let mut more: BTreeMap<&str, usize> = BTreeMap::new();
    let mut put = |kind: &'static str, v: Json| {
        let list = lists.entry(kind).or_default();
        if list.len() < MAX_LISTED {
            list.push(v);
        } else {
            *more.entry(kind).or_default() += 1;
        }
    };
    if let Some(p) = drawing_of(pkg, part)? {
        for d in drawn(pkg, &p)? {
            let Some(kind) = d.kind else {
                continue;
            };
            let mut one = serde_json::Map::new();
            one.insert("name".into(), d.name.into());
            if !d.title.is_empty() {
                one.insert("title".into(), d.title.into());
            }
            if let Some(at) = d.at {
                one.insert("at".into(), at.to_string().into());
            }
            put(kind, Json::Object(one));
        }
    }
    for r in rels(pkg, part)? {
        if r.external || !r.kind.ends_with("/comments") || !pkg.has(&r.target) {
            continue;
        }
        let text = pkg.read_text(&r.target)?;
        patch::map_elements(&text, &mut |at| {
            if let Some(v) = attr(at.attrs, "ref").filter(|_| at.name == "comment") {
                put("notes", v.into_owned().into());
            }
            Change::default()
        })
        .map_err(|e| format!("the part {} cannot be read: {e}", r.target))?;
    }
    for (kind, word) in [
        ("/pivotTable", "pivots"),
        ("/slicer", "slicers"),
        ("/timeline", "timelines"),
    ] {
        for (_, name, at) in super::pivots::listed(pkg, part, kind)? {
            let mut one = serde_json::Map::new();
            one.insert("name".into(), name.into());
            if let Some(at) = at {
                one.insert("at".into(), at.into());
            }
            put(word, Json::Object(one));
        }
    }
    let mut says = serde_json::Map::new();
    patch::map_elements(sheet, &mut |at| {
        let kind = match at.name {
            "sheetData" => return Change::skip(),
            "hyperlink" => "links",
            "dataValidation" => "validations",
            "conditionalFormatting" => "conditional",
            "mergeCell" => "merged",
            "sheetProtection" => {
                let on = attr(at.attrs, "sheet").is_some_and(|v| v == "1" || v == "true");
                if on {
                    says.insert("protected".into(), true.into());
                }
                return Change::default();
            }
            "pane" if attr(at.attrs, "state").is_some_and(|s| s.starts_with("frozen")) => {
                let count = |k: &str| {
                    let n = attr(at.attrs, k).and_then(|v| v.trim().parse::<f64>().ok());
                    n.map_or(0, |n| n as u32)
                };
                let at = CellRef::new(count("ySplit"), count("xSplit"));
                says.insert("freeze".into(), at.to_string().into());
                return Change::default();
            }
            "sqref" => match at.parent {
                "sparkline" => "sparklines",
                "dataValidation" => "validations",
                // Bars are there once more for newer Excels.
                _ => return Change::default(),
            },
            _ => return Change::default(),
        };
        let cells = attr(at.attrs, "ref").or_else(|| attr(at.attrs, "sqref"));
        if let Some(v) = cells.or_else(|| at.text.filter(|_| at.name == "sqref").map(unescape)) {
            put(kind, v.into_owned().into());
        }
        Change::default()
    })
    .map_err(bad)?;
    let mut out: serde_json::Map<String, Json> = (lists.into_iter())
        .map(|(k, v)| (k.to_owned(), Json::Array(v)))
        .chain(says)
        .collect();
    if !more.is_empty() {
        let more = more.into_iter().map(|(k, n)| (k.to_owned(), n.into()));
        out.insert("not_listed".into(), Json::Object(more.collect()));
    }
    Ok(out)
}

/// One workbook put into another.
pub(super) struct Graft<'w, 'a, 'l, 'm> {
    pub(super) w: &'w mut Work<'a, 'l>,
    from: Option<Package<'m>>,
    free: Free,
    /// The kinds of the parts of the workbook that is put in, and of the
    /// endings of their names.
    kinds: HashMap<String, String>,
    /// The kinds of the parts that were added.
    types: BTreeMap<String, String>,
    endings: BTreeMap<String, String>,
    /// The parts brought over, by their old names.
    pub(super) made: HashMap<String, String>,
    brought: usize,
    /// The looks of rules, and how many the workbook has.
    looks: Vec<String>,
    base: usize,
    used: bool,
    /// The charts that were added.
    pub(super) charts: Vec<String>,
    /// The parts there were, if something may be left without use.
    pub(super) before: Option<HashSet<String>>,
    /// The marks of people the workbook knows by the same name.
    people: Option<HashMap<String, String>>,
    block: u32,
}

impl<'w, 'a, 'l, 'm> Graft<'w, 'a, 'l, 'm> {
    pub(super) fn new(
        w: &'w mut Work<'a, 'l>,
        mut from: Option<Package<'m>>,
    ) -> Result<Self, String> {
        let mut kinds = HashMap::new();
        let mut looks = Vec::new();
        let mut base = 0;
        if let Some(pkg) = &mut from {
            let text = pkg.read_text(TYPES)?;
            patch::map_elements(&text, &mut |at| {
                let get = |k: &str| attr(at.attrs, k).unwrap_or_default().into_owned();
                match at.name {
                    "Override" => {
                        let part = get("PartName").trim_start_matches('/').to_lowercase();
                        kinds.insert(part, get("ContentType"));
                    }
                    "Default" => {
                        let ending = get("Extension").to_lowercase();
                        kinds.insert(format!("*.{ending}"), get("ContentType"));
                    }
                    _ => {}
                }
                Change::default()
            })
            .map_err(|e| e.to_string())?;
            let text = pkg.read_text("xl/styles.xml")?;
            let t = tops(&text).map_err(|e| e.to_string())?;
            if let Some(list) = t.find("dxfs") {
                let inner = &text[list.all.clone()];
                let t = tops(inner).map_err(|e| e.to_string())?;
                looks.extend(t.all.into_iter().map(|d| inner[d.all].to_owned()));
            }
            if let Some(part) = w.book.styles_part.clone() {
                let text = w.book.pkg.read_text(&part)?;
                let t = tops(&text).map_err(|e| format!("the part {part} cannot be read: {e}"))?;
                if let Some(list) = t.find("dxfs") {
                    let t = tops(&text[list.all.clone()]);
                    base = t.map_err(|e| e.to_string())?.all.len();
                }
            }
        }
        Ok(Self {
            w,
            from,
            free: Free::default(),
            kinds,
            types: BTreeMap::new(),
            endings: BTreeMap::new(),
            made: HashMap::new(),
            brought: 0,
            looks,
            base,
            used: false,
            charts: Vec::new(),
            before: None,
            people: None,
            block: 0,
        })
    }

    pub(super) fn from(&mut self) -> Result<&mut Package<'m>, String> {
        self.from
            .as_mut()
            .ok_or_else(|| "there is nothing to add".to_owned())
    }

    /// Adds a new part like one of the workbook that is put in.
    fn new_part(&mut self, old: &str, data: Vec<u8>) -> Result<String, String> {
        self.brought = self.brought.saturating_add(data.len());
        if self.brought > MAX_BROUGHT {
            return Err("what is added to the workbook is too large".into());
        }
        let new = self.free.like(&self.w.book.pkg, old);
        self.w.book.pkg.write(&new, data);
        let ending = new.rsplit('.').next().unwrap_or_default().to_lowercase();
        if let Some(kind) = self.kinds.get(&old.to_lowercase()) {
            self.types.insert(new.clone(), kind.clone());
        } else if let Some(kind) = self.kinds.get(&format!("*.{ending}")) {
            self.endings.insert(ending, kind.clone());
        }
        Ok(new)
    }

    /// Brings a part over with the parts it leads to.
    pub(super) fn bring(&mut self, old: &str) -> Result<String, String> {
        if let Some(new) = self.made.get(old) {
            return Ok(new.clone());
        }
        let data = self.from()?.read(old)?;
        let links = rels(self.from()?, old)?;
        let new = self.new_part(old, data)?;
        self.made.insert(old.to_owned(), new.clone());
        if !links.is_empty() {
            let mut body = String::new();
            for l in links {
                let (target, mode) = if l.external {
                    (l.target, " TargetMode=\"External\"")
                } else {
                    (format!("/{}", self.bring(&l.target)?), "")
                };
                body.push_str(&format!(
                    "<Relationship Id=\"{}\" Type=\"{}\" Target=\"{}\"{mode}/>",
                    escape_attr(&l.id),
                    escape_attr(&l.kind),
                    escape_attr(&target)
                ));
            }
            let text = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"{RELATIONS}\">{body}</Relationships>"
            );
            self.w.book.pkg.write(&rels_of(&new), text.into_bytes());
        }
        if new.to_lowercase().contains("/charts/chart") {
            self.charts.push(new.clone());
        }
        Ok(new)
    }

    /// Takes out of a sheet what is asked.
    pub(super) fn sheet(&mut self, si: usize, cut: &Cut) -> Result<(), String> {
        let part = self.w.book.sheets[si].part.clone();
        let removes = !cut.drawn.is_empty() || !cut.links.is_empty() || !cut.notes.is_empty();
        if removes && self.before.is_none() {
            self.before = Some(live(&mut self.w.book.pkg)?);
        }
        let old = self.w.book.pkg.read_text(&part)?;
        let name = self.w.book.sheets[si].name.clone();
        let new = without_rules(old.clone(), cut)
            .map_err(|e| format!("the sheet \"{name}\" cannot be changed: {e}"))?;
        if new != old {
            self.w.book.pkg.write(&part, new.clone().into_bytes());
            if !cut.links.is_empty() {
                // Addresses that nothing leads to any more go as well.
                let used = ids_in(&new);
                self.unrelate(&part, &|r| {
                    r.kind.ends_with("/hyperlink") && !used.contains(&r.id)
                })?;
            }
        }
        if !cut.notes.is_empty() {
            self.without_notes(&part, &cut.notes)?;
        }
        if !cut.drawn.is_empty() {
            self.without_drawn(&part, cut)?;
        }
        Ok(())
    }

    /// Takes relationships of a part away.
    pub(super) fn unrelate(
        &mut self,
        part: &str,
        gone: &dyn Fn(&Rel) -> bool,
    ) -> Result<(), String> {
        let pkg = &mut self.w.book.pkg;
        let cut: HashSet<String> = (rels(pkg, part)?.into_iter())
            .filter(|r| gone(r))
            .map(|r| r.id)
            .collect();
        if cut.is_empty() {
            return Ok(());
        }
        let name = rels_of(part);
        let text = pkg.read_text(&name)?;
        let out = patch::map_elements(&text, &mut |at| {
            let id = attr(at.attrs, "Id").unwrap_or_default();
            if at.name == "Relationship" && cut.contains(&*id) {
                Change::gone()
            } else {
                Change::default()
            }
        })
        .map_err(|e| format!("the part {name} cannot be read: {e}"))?;
        if let Some(out) = out {
            pkg.write(&name, out.into_bytes());
        }
        Ok(())
    }

    /// Parts of a sheet that hold nothing any more go as well.
    pub(super) fn without_empty(&mut self, si: usize, cut: &Cut) -> Result<(), String> {
        if cut.notes.is_empty() && cut.drawn.is_empty() {
            return Ok(());
        }
        let sheet = self.w.book.sheets[si].part.clone();
        let pkg = &mut self.w.book.pkg;
        let mut gone: HashSet<String> = HashSet::new();
        for r in rels(pkg, &sheet)? {
            let kind = r.kind.rsplit('/').next().unwrap_or_default();
            if r.external || !pkg.has(&r.target) {
                continue;
            }
            let bad = |e: XmlError| format!("the part {} cannot be read: {e}", r.target);
            let empty = match kind {
                "comments" | "threadedComment" if !cut.notes.is_empty() => {
                    let mut some = false;
                    patch::map_elements(&pkg.read_text(&r.target)?, &mut |at| {
                        some |= matches!(at.name, "comment" | "threadedComment");
                        Change::default()
                    })
                    .map_err(bad)?;
                    !some
                }
                "vmlDrawing" if !cut.notes.is_empty() => {
                    let text = pkg.read_text(&r.target)?;
                    old_shapes(&text).is_empty() && !text.contains("ClientData")
                }
                "drawing" if !cut.drawn.is_empty() => {
                    let text = pkg.read_text(&r.target)?;
                    tops(&text).map_err(bad)?.all.is_empty()
                }
                _ => false,
            };
            if empty {
                gone.insert(r.id);
            }
        }
        if gone.is_empty() {
            return Ok(());
        }
        let text = pkg.read_text(&sheet)?;
        let out = patch::map_elements(&text, &mut |at| {
            let mut ids = crate::xml::Attrs::new(at.attrs).flatten();
            if matches!(at.name, "drawing" | "legacyDrawing")
                && ids.any(|a| a.name.ends_with(":id") && gone.contains(&*unescape(a.raw)))
            {
                Change::gone()
            } else {
                Change::default()
            }
        })
        .map_err(|e| format!("the part {sheet} cannot be read: {e}"))?;
        if let Some(out) = out {
            pkg.write(&sheet, out.into_bytes());
        }
        self.unrelate(&sheet, &|r| gone.contains(&r.id))
    }

    fn without_notes(&mut self, part: &str, cells: &[Range]) -> Result<(), String> {
        let cells = Cells::new(cells);
        let hit = |r: &Range| cells.holds(r);
        let pkg = &mut self.w.book.pkg;
        for r in rels(pkg, part)? {
            let kind = r.kind.rsplit('/').next().unwrap_or_default();
            if r.external || !pkg.has(&r.target) {
                continue;
            }
            match kind {
                "comments" | "threadedComment" => {
                    let text = pkg.read_text(&r.target)?;
                    let mut problem = None;
                    let out = patch::map_elements(&text, &mut |at| {
                        if !matches!(at.name, "comment" | "threadedComment") {
                            return Change::default();
                        }
                        let at = attr(at.attrs, "ref").and_then(|v| Range::parse(v.trim()));
                        match at.map(|r| hit(&r)) {
                            Some(Ok(true)) => Change::gone(),
                            Some(Err(e)) => {
                                problem = Some(e);
                                Change::default()
                            }
                            _ => Change::default(),
                        }
                    })
                    .and_then(|out| match out {
                        Some(out) if kind == "comments" => Ok(Some(without_talk(out)?)),
                        out => Ok(out),
                    })
                    .map_err(|e| format!("the part {} cannot be read: {e}", r.target))?;
                    if let Some(e) = problem {
                        return Err(e);
                    }
                    if let Some(out) = out {
                        pkg.write(&r.target, out.into_bytes());
                    }
                }
                "vmlDrawing" => {
                    let text = pkg.read_text(&r.target)?;
                    let mut gone = Vec::new();
                    for s in old_shapes(&text) {
                        let at = note_of(&text[s.clone()]);
                        if let Some((r, c)) = at {
                            if hit(&Range::cell(CellRef::new(r, c)))? {
                                gone.push((s, String::new()));
                            }
                        }
                    }
                    if !gone.is_empty() {
                        let out = replace(&text, 0..text.len(), &gone);
                        pkg.write(&r.target, out.into_bytes());
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn without_drawn(&mut self, sheet: &str, cut: &Cut) -> Result<(), String> {
        let pkg = &mut self.w.book.pkg;
        let part = drawing_of(pkg, sheet)?;
        let all = match &part {
            Some(p) => drawn(pkg, p)?,
            None => Vec::new(),
        };
        let mut gone: BTreeSet<usize> = BTreeSet::new();
        for (kind, which) in &cut.drawn {
            let mine = all.iter().enumerate().filter(|(_, d)| d.kind == Some(kind));
            let mine: Vec<(usize, &Drawn)> = mine.collect();
            let Which::These(names) = which else {
                gone.extend(mine.iter().map(|m| m.0));
                continue;
            };
            let plain = |a: &str| a.trim().to_lowercase();
            let mut called: HashMap<String, Vec<usize>> = HashMap::new();
            for (i, d) in &mine {
                let (name, title) = (plain(&d.name), plain(&d.title));
                if title != name {
                    called.entry(title).or_default().push(*i);
                }
                called.entry(name).or_default().push(*i);
            }
            for (i, name) in names.iter().enumerate() {
                let hits = called.get(&plain(name)).cloned().unwrap_or_default();
                let path = format!("{}/{kind}/{i}", cut.path);
                if let [one] = hits[..] {
                    gone.insert(one);
                    continue;
                }
                let names: Vec<&str> = (mine.iter())
                    .flat_map(|m| [m.1.title.as_str(), m.1.name.as_str()])
                    .filter(|n| !n.is_empty())
                    .collect();
                match hits.len() {
                    0 => {
                        let hint = suggest(name, &names).or_else(|| {
                            let list = crate::build::ellipsis(&names.join(", "), 300);
                            (!names.is_empty()).then(|| format!("there are {list}"))
                        });
                        self.w.err(
                            &path,
                            format!("nothing of this kind is called \"{name}\" on the sheet"),
                            hint,
                        );
                    }
                    n => {
                        let own: Vec<&str> = hits.iter().map(|h| all[*h].name.as_str()).collect();
                        self.w.err(
                            &path,
                            format!("{n} of this kind are called \"{name}\""),
                            Some(format!("use the names {}", own.join(", "))),
                        );
                    }
                }
            }
        }
        let Some(part) = part.filter(|_| !gone.is_empty()) else {
            return Ok(());
        };
        let pkg = &mut self.w.book.pkg;
        let text = pkg.read_text(&part)?;
        let cuts: Vec<_> = (gone.iter())
            .map(|i| (all[*i].all.clone(), String::new()))
            .collect();
        let out = replace(&text, 0..text.len(), &cuts);
        let (had, has) = (ids_in(&text), ids_in(&out));
        pkg.write(&part, out.into_bytes());
        self.unrelate(&part, &|r| had.contains(&r.id) && !has.contains(&r.id))
    }

    /// Puts into a sheet what the other workbook has on the same one.
    pub(super) fn join(&mut self, si: usize) -> Result<(), String> {
        let part = self.w.book.sheets[si].part.clone();
        let name = self.w.book.sheets[si].name.clone();
        let bad = |e: XmlError| format!("the sheet \"{name}\" cannot be changed: {e}");
        let mini = format!("xl/worksheets/sheet{}.xml", si + 1);
        let new = self.from()?.read_text(&mini)?;
        let links = rels(self.from()?, &mini)?;
        let mut text = opened(self.w.book.pkg.read_text(&part)?).map_err(bad)?;
        let t = tops(&new).map_err(bad)?;
        let root = tops(&text).map_err(bad)?;
        if root.attrs.contains("purl.oclc.org/ooxml") {
            return Err(format!(
                "nothing can be added to the sheet \"{name}\": the workbook is kept in the strict form of the format; save it as an ordinary XLSX first"
            ));
        }
        // What new elements have to declare.
        let main = if root.prefix.is_empty() {
            String::new()
        } else {
            format!(" xmlns=\"{MAIN}\"")
        };
        let says_r = attr(root.attrs, "xmlns:r").is_some_and(|v| v == RELATION);
        let says_r = if says_r {
            String::new()
        } else {
            format!(" xmlns:r=\"{RELATION}\"")
        };
        drop(root);

        // ----- looks that depend on values -----
        let rules: Vec<&Top<'_>> = (t.all.iter())
            .filter(|t| t.name == "conditionalFormatting")
            .collect();
        // Bars name what newer Excels know of them.
        let mut mark = 0u64;
        let own_mark = loop {
            let m = format!("{{{:08X}-", hash(&[&mini, &mark.to_string()]) >> 32);
            if !text.contains(&m) {
                break m;
            }
            mark += 1;
        };
        let marked = |piece: &str| piece.replace("{DA7ABA51-", &own_mark);
        if !rules.is_empty() {
            let before = new.matches("<cfRule ").count();
            let moved = patch::map_elements(&text, &mut |at| {
                if at.name == "sheetData" {
                    return Change::skip();
                }
                let old = attr(at.attrs, "priority").filter(|_| at.name == "cfRule");
                match old.and_then(|v| v.trim().parse::<i64>().ok()) {
                    Some(n) => {
                        let n = n.saturating_add(before as i64).min(i64::from(i32::MAX));
                        Change::attr("priority", n.to_string())
                    }
                    None => Change::default(),
                }
            });
            text = moved.map_err(bad)?.unwrap_or(text);
            let mut all = String::new();
            for r in &rules {
                let piece = &new[r.all.clone()];
                let base = self.base;
                let mut used = false;
                let moved = patch::map_elements(piece, &mut |at| {
                    let id = attr(at.attrs, "dxfId").and_then(|v| v.parse::<usize>().ok());
                    match id {
                        Some(id) => {
                            used = true;
                            Change::attr("dxfId", (id + base).to_string())
                        }
                        None => Change::default(),
                    }
                });
                self.used |= used;
                let piece = moved.map_err(bad)?.unwrap_or_else(|| piece.to_owned());
                all.push_str(&with(&marked(&piece), &main));
            }
            let at = tops(&text).map_err(bad)?.place("conditionalFormatting");
            text.insert_str(at, &all);
        }

        // ----- rules for input -----
        if let Some(list) = t.find("dataValidations") {
            let inner = &new[list.all.clone()];
            let all = tops(inner).map_err(bad)?.all;
            let all: String = (all.into_iter())
                .map(|v| with(&inner[v.all], &main))
                .collect();
            text = join_list(&text, "dataValidations", &all).map_err(bad)?;
            let t = tops(&text).map_err(bad)?;
            let list = t.find("dataValidations").map(|l| l.all.clone());
            if let Some(list) = list {
                let n = tops(&text[list.clone()])
                    .map_err(bad)?
                    .all
                    .len()
                    .to_string();
                let set = [("count", n.as_str())];
                let new = patch::set_attributes(&text[list.clone()], 0, "dataValidations", &set);
                if let Some(new) = new.map_err(bad)? {
                    text = replace(&text, 0..text.len(), &[(list, new)]);
                }
            }
        }

        // ----- links -----
        if let Some(list) = t.find("hyperlinks") {
            let inner = &new[list.all.clone()];
            let all = tops(inner).map_err(bad)?.all;
            let mut add: Vec<(String, String, bool)> = Vec::new();
            let mut by: HashMap<&str, usize> = HashMap::new();
            for l in links.iter().filter(|l| l.external) {
                by.insert(&l.id, add.len());
                add.push((l.kind.clone(), l.target.clone(), true));
            }
            let ids = relate(&mut self.w.book.pkg, &part, &add)?;
            let mut out = String::new();
            for h in all {
                let id = attr(h.attrs, "r:id").and_then(|id| by.get(&*id).copied());
                let piece = &inner[h.all];
                let piece = match id {
                    Some(i) => {
                        let set = [("r:id", ids[i].as_str())];
                        let new = patch::set_attributes(piece, 0, "hyperlink", &set);
                        with(&new.map_err(bad)?.unwrap_or_default(), &says_r)
                    }
                    None => piece.to_owned(),
                };
                out.push_str(&with(&piece, &main));
            }
            text = join_list(&text, "hyperlinks", &out).map_err(bad)?;
        }

        // ----- what newer Excels know -----
        if let Some(list) = t.find("extLst") {
            let inner = &new[list.all.clone()];
            for e in tops(inner).map_err(bad)?.all {
                let mut piece = marked(&inner[e.all]);
                if piece.contains("slicerList") || piece.contains("timelineRefs") {
                    let mut ids: HashMap<String, String> = HashMap::new();
                    let floats = |k: &str| k.ends_with("/slicer") || k.ends_with("/timeline");
                    for l in links.iter().filter(|l| floats(&l.kind)) {
                        if !piece.contains(&format!("\"{}\"", l.id)) {
                            continue;
                        }
                        let to = self.bring(&l.target)?;
                        let new = [(l.kind.clone(), to, false)];
                        let new = relate(&mut self.w.book.pkg, &part, &new)?;
                        ids.extend(new.into_iter().map(|n| (l.id.clone(), n)));
                    }
                    let moved = patch::map_elements(&piece, &mut |at| {
                        let new = attr(at.attrs, "r:id").and_then(|v| ids.get(&*v));
                        new.map_or_else(Change::default, |v| Change::attr("r:id", v.clone()))
                    });
                    piece = moved.map_err(bad)?.unwrap_or(piece);
                }
                text = join_ext(&text, &piece).map_err(bad)?;
            }
        }

        // ----- what floats above the cells -----
        let target = |name: &str| {
            let id = attr(t.find(name)?.attrs, "r:id")?;
            links.iter().find(|l| l.id == *id).map(|l| l.target.clone())
        };
        if let Some(from) = target("drawing") {
            if let Some((kind, to)) = self.join_drawing(&part, &from)? {
                let ids = relate(&mut self.w.book.pkg, &part, &[(kind, to, false)])?;
                let at = tops(&text).map_err(bad)?.place("drawing");
                let piece = format!("<drawing{main}{says_r} r:id=\"{}\"/>", ids[0]);
                text.insert_str(at, &piece);
            }
        }
        if let Some(from) = target("legacyDrawing") {
            self.join_notes(&part, &links)?;
            let at = tops(&text).map_err(bad)?;
            let own = at.find("legacyDrawing");
            let own = own.and_then(|l| attr_local(l.attrs, "id"));
            let own = match own {
                Some(id) => {
                    let all = rels(&mut self.w.book.pkg, &part)?;
                    all.into_iter().find(|r| r.id == *id).map(|r| r.target)
                }
                None => None,
            };
            let place = at.place("legacyDrawing");
            if let Some(to) = self.join_old(own, &from)? {
                let kind = format!("{RELATION}/vmlDrawing");
                let ids = relate(&mut self.w.book.pkg, &part, &[(kind, to, false)])?;
                let piece = format!("<legacyDrawing{main}{says_r} r:id=\"{}\"/>", ids[0]);
                text.insert_str(place, &piece);
            }
        }
        self.w.book.pkg.write(&part, text.into_bytes());
        Ok(())
    }

    /// Puts what floats above the cells into the drawing of a sheet. Gives the
    /// drawing if it is new.
    fn join_drawing(
        &mut self,
        sheet: &str,
        from: &str,
    ) -> Result<Option<(String, String)>, String> {
        let new = self.from()?.read_text(from)?;
        let links = rels(self.from()?, from)?;
        let bad = |e: XmlError| format!("a drawing cannot be changed: {e}");
        let t = tops(&new).map_err(bad)?;
        let own = drawing_of(&mut self.w.book.pkg, sheet)?;
        let (part, text) = match &own {
            Some(p) => (
                p.clone(),
                opened(self.w.book.pkg.read_text(p)?).map_err(bad)?,
            ),
            None => {
                // One with nothing in it yet.
                let first = t.all.first().map_or(t.end, |f| f.all.start);
                let text = format!("{}{}", &new[..first], &new[t.end..]);
                let part = self.new_part(from, text.clone().into_bytes())?;
                (part, text)
            }
        };
        let mut add = Vec::new();
        for l in &links {
            let to = if l.external {
                l.target.clone()
            } else {
                self.bring(&l.target)?
            };
            add.push((l.kind.clone(), to, l.external));
        }
        let ids = relate(&mut self.w.book.pkg, &part, &add)?;
        let ids: HashMap<&str, &String> = links.iter().map(|l| l.id.as_str()).zip(&ids).collect();
        let mut given = patch::Ids::default();
        given.keep(1);
        patch::map_elements(&text, &mut |at| {
            let id = attr(at.attrs, "id").filter(|_| at.name == "cNvPr");
            if let Some(id) = id.and_then(|v| v.trim().parse::<u32>().ok()) {
                given.keep(id);
            }
            Change::default()
        })
        .map_err(bad)?;
        let root = tops(&text).map_err(bad)?;
        let says = declared(t.attrs, root.attrs);
        let mut all = String::new();
        for a in &t.all {
            let piece = &new[a.all.clone()];
            let slicer = piece.contains("drawing/2010/slicer");
            let moved = patch::map_elements(piece, &mut |at| {
                let mut c = Change::default();
                if at.name == "cNvPr" {
                    let id = given.next(i32::MAX as u32);
                    c.attrs.push(("id", id.to_string()));
                    let name = attr(at.attrs, "name").unwrap_or_default();
                    if slicer && at.parent == "nvGraphicFramePr" {
                        // It is called as the slicer, whose name is its own.
                        return c;
                    }
                    let stem = name.trim_end_matches(|c: char| c.is_ascii_digit());
                    c.attrs.push(("name", format!("{stem}{}", id - 1)));
                }
                for k in ["r:id", "r:embed", "r:link"] {
                    let new = attr(at.attrs, k).and_then(|v| ids.get(&*v).copied());
                    c.attrs.extend(new.map(|v| (k, v.clone())));
                }
                c
            });
            let piece = moved.map_err(bad)?.unwrap_or_else(|| piece.to_owned());
            all.push_str(&with(&piece, &says));
        }
        let text = replace(&text, 0..text.len(), &[(root.end..root.end, all)]);
        self.w.book.pkg.write(&part, text.into_bytes());
        let new = own.is_none().then(|| (format!("{RELATION}/drawing"), part));
        Ok(new)
    }

    /// Puts the texts of notes and comments beside those of a sheet.
    fn join_notes(&mut self, sheet: &str, links: &[Rel]) -> Result<(), String> {
        let bad = |e: XmlError| format!("the notes of a sheet cannot be changed: {e}");
        let part_of = |all: &[Rel], end: &str| {
            let hit = all.iter().find(|l| l.kind.ends_with(end) && !l.external);
            hit.map(|l| (l.kind.clone(), l.target.clone()))
        };
        let here = rels(&mut self.w.book.pkg, sheet)?;
        let Some((kind, from)) = part_of(links, "/comments") else {
            return Ok(());
        };
        let mut notes = self.from()?.read_text(&from)?;
        let talk = part_of(links, "/threadedComment");
        let mut said = match &talk {
            Some((_, p)) => self.from()?.read_text(p)?,
            None => String::new(),
        };
        let own_talk = part_of(&here, "/threadedComment").filter(|p| self.w.book.pkg.has(&p.1));
        let old_talk = match &own_talk {
            Some((_, p)) => opened(self.w.book.pkg.read_text(p)?).map_err(bad)?,
            None => String::new(),
        };
        let mut old_ids: HashSet<String> = HashSet::new();
        if own_talk.is_some() {
            patch::map_elements(&old_talk, &mut |at| {
                old_ids.extend(attr(at.attrs, "id").map(|i| i.to_lowercase()));
                Change::default()
            })
            .map_err(bad)?;
        }
        if talk.is_some() {
            // Their numbers are there once only.
            let mut n = 0u32;
            loop {
                let salt = format!("{sheet} {n}");
                let new = new_marks(&said, &salt);
                let mut ids = Vec::new();
                patch::map_elements(&new, &mut |at| {
                    ids.extend(attr(at.attrs, "id").map(std::borrow::Cow::into_owned));
                    Change::default()
                })
                .map_err(bad)?;
                if !ids.iter().any(|i| old_ids.contains(&i.to_lowercase())) {
                    said = new;
                    notes = new_marks(&notes, &salt);
                    break;
                }
                n += 1;
            }
        }
        if talk.is_some() {
            said = self.same_people(said)?;
        }
        let own = part_of(&here, "/comments").filter(|p| self.w.book.pkg.has(&p.1));
        match own {
            None => {
                let to = self.new_part(&from, notes.into_bytes())?;
                relate(&mut self.w.book.pkg, sheet, &[(kind, to, false)])?;
            }
            Some((_, to)) => {
                let text = opened(self.w.book.pkg.read_text(&to)?).map_err(bad)?;
                let t = tops(&notes).map_err(bad)?;
                let root = tops(&text).map_err(bad)?;
                let says = declared(t.attrs, root.attrs);
                let list = |t: &Tops<'_>, name: &str| t.find(name).map(|l| l.all.clone());
                let (Some(a), Some(c)) = (list(&t, "authors"), list(&t, "commentList")) else {
                    return Err("notes were written in an unknown form".into());
                };
                let (Some(oa), Some(oc)) = (list(&root, "authors"), list(&root, "commentList"))
                else {
                    return Err(format!("the part {to} holds no notes that can be added to"));
                };
                let (a, c) = (&notes[a], &notes[c]);
                let said_in = |t: &Top<'_>, xml: &str| {
                    let inner = t.inner.clone().map(|i| xml[i].to_owned());
                    unescape(&inner.unwrap_or_default()).into_owned()
                };
                // An author who is there already is the same one.
                let old = &text[oa.clone()];
                let mut known: Vec<String> = (tops(old).map_err(bad)?.all.iter())
                    .map(|x| said_in(x, old))
                    .collect();
                let mut authors = String::new();
                let mut own: Vec<usize> = Vec::new();
                for x in tops(a).map_err(bad)?.all {
                    let name = said_in(&x, a);
                    let at = known.iter().position(|k| *k == name);
                    own.push(at.unwrap_or(known.len()));
                    if at.is_none() {
                        known.push(name);
                        authors.push_str(&with(&a[x.all], &says));
                    }
                }
                let mut comments = String::new();
                for x in tops(c).map_err(bad)?.all {
                    let id = attr(x.attrs, "authorId").and_then(|v| v.parse::<usize>().ok());
                    let id = own.get(id.unwrap_or(0)).copied().unwrap_or(0).to_string();
                    let set = [("authorId", id.as_str())];
                    let piece = &c[x.all];
                    let piece = patch::set_attributes(piece, 0, "comment", &set);
                    comments.push_str(&with(&piece.map_err(bad)?.unwrap_or_default(), &says));
                }
                let into = |at: Span<usize>, more: &str| -> Result<String, XmlError> {
                    let list = opened(text[at].to_owned())?;
                    let end = tops(&list)?.end;
                    Ok(replace(
                        &list,
                        0..list.len(),
                        &[(end..end, more.to_owned())],
                    ))
                };
                let new = [
                    (oa.clone(), into(oa, &authors).map_err(bad)?),
                    (oc.clone(), into(oc, &comments).map_err(bad)?),
                ];
                let mut out = replace(&text, 0..text.len(), &new);
                if talk.is_some() {
                    out = ignoring(&out).map_err(bad)?;
                }
                self.w.book.pkg.write(&to, out.into_bytes());
            }
        }
        let Some((kind, from)) = talk else {
            return Ok(());
        };
        match own_talk {
            None => {
                let to = self.new_part(&from, said.into_bytes())?;
                relate(&mut self.w.book.pkg, sheet, &[(kind, to, false)])?;
            }
            Some((_, to)) => {
                let t = tops(&said).map_err(bad)?;
                let root = tops(&old_talk).map_err(bad)?;
                let says = declared(t.attrs, root.attrs);
                let more: String = (t.all.iter())
                    .map(|x| with(&said[x.all.clone()], &says))
                    .collect();
                let out = replace(&old_talk, 0..old_talk.len(), &[(root.end..root.end, more)]);
                self.w.book.pkg.write(&to, out.into_bytes());
            }
        }
        self.join_people()
    }

    /// Comments in which the people the workbook knows are those: whoever has
    /// the name of one of them, and of one only, is that one.
    fn same_people(&mut self, said: String) -> Result<String, String> {
        let bad = |e: XmlError| format!("the people of the workbook cannot be read: {e}");
        if self.people.is_none() {
            let mut names: HashMap<String, Option<String>> = HashMap::new();
            let mut same = HashMap::new();
            let home = self.w.book.workbook_part.clone();
            let own = rels(&mut self.w.book.pkg, &home)?.into_iter();
            let own = own.filter(|r| r.kind.ends_with("/person") && !r.external);
            let own = own.map(|r| r.target).find(|t| self.w.book.pkg.has(t));
            let there = rels(self.from()?, "xl/workbook.xml")?;
            let there = there.into_iter().find(|r| r.kind.ends_with("/person"));
            if let (Some(own), Some(there)) = (own, there) {
                let who = |attrs: &str| {
                    let name = attr(attrs, "displayName")?.trim().to_lowercase();
                    Some((name, attr(attrs, "id")?.into_owned()))
                };
                let text = self.w.book.pkg.read_text(&own)?;
                for p in tops(&text).map_err(bad)?.all {
                    if let Some((name, id)) = who(p.attrs) {
                        let one = names.entry(name).or_insert_with(|| Some(id.clone()));
                        if one.as_ref() != Some(&id) {
                            *one = None;
                        }
                    }
                }
                let text = self.from()?.read_text(&there.target)?;
                for p in tops(&text).map_err(bad)?.all {
                    let Some((name, id)) = who(p.attrs) else {
                        continue;
                    };
                    if let Some(Some(old)) = names.get(&name)
                        && *old != id
                    {
                        same.insert(id, old.clone());
                    }
                }
            }
            self.people = Some(same);
        }
        let same = self.people.as_ref().filter(|s| !s.is_empty());
        let Some(same) = same else {
            return Ok(said);
        };
        let new = patch::map_elements(&said, &mut |at| {
            let key = match at.name {
                "threadedComment" => "personId",
                "mention" => "mentionpersonId",
                _ => return Change::default(),
            };
            let old = attr(at.attrs, key).and_then(|id| same.get(id.as_ref()));
            old.map_or_else(Change::default, |id| Change::attr(key, id.clone()))
        });
        Ok(new.map_err(bad)?.unwrap_or(said))
    }

    /// The people who have said something.
    fn join_people(&mut self) -> Result<(), String> {
        let bad = |e: XmlError| format!("the people of the workbook cannot be read: {e}");
        let there = rels(self.from()?, "xl/workbook.xml")?;
        let Some(from) = there.into_iter().find(|r| r.kind.ends_with("/person")) else {
            return Ok(());
        };
        if self.made.contains_key(&from.target) {
            return Ok(());
        }
        let home = self.w.book.workbook_part.clone();
        let own = rels(&mut self.w.book.pkg, &home)?.into_iter();
        let own = own.filter(|r| r.kind.ends_with("/person") && !r.external);
        let own = own.map(|r| r.target).find(|t| self.w.book.pkg.has(t));
        let Some(to) = own else {
            let to = self.bring(&from.target)?;
            relate(&mut self.w.book.pkg, &home, &[(from.kind, to, false)])?;
            return Ok(());
        };
        self.made.insert(from.target.clone(), to.clone());
        let new = self.from()?.read_text(&from.target)?;
        let text = opened(self.w.book.pkg.read_text(&to)?).map_err(bad)?;
        let t = tops(&new).map_err(bad)?;
        let root = tops(&text).map_err(bad)?;
        let says = declared(t.attrs, root.attrs);
        let known: HashSet<String> = (root.all.iter())
            .filter_map(|p| Some(attr(p.attrs, "id")?.to_uppercase()))
            .collect();
        let same = self.people.as_ref();
        let fresh = t.all.iter().filter(|p| {
            !attr(p.attrs, "id").is_some_and(|id| {
                known.contains(&id.to_uppercase())
                    || same.is_some_and(|s| s.contains_key(id.as_ref()))
            })
        });
        let more: String = fresh.map(|p| with(&new[p.all.clone()], &says)).collect();
        let out = replace(&text, 0..text.len(), &[(root.end..root.end, more)]);
        self.w.book.pkg.write(&to, out.into_bytes());
        Ok(())
    }

    /// Puts the boxes of notes into the old drawing of a sheet. Gives the
    /// drawing if it is new.
    fn join_old(&mut self, own: Option<String>, from: &str) -> Result<Option<String>, String> {
        let new = self.from()?.read_text(from)?;
        if self.block == 0 {
            let all: Vec<String> = (self.w.book.pkg.names())
                .filter(|n| n.to_lowercase().ends_with(".vml"))
                .map(str::to_owned)
                .collect();
            for p in all {
                // One that is no text has no numbers either.
                if let Ok(text) = self.w.book.pkg.read_text(&p) {
                    let most = blocks(&text).into_iter().filter(|b| *b < 1 << 20).max();
                    self.block = self.block.max(most.unwrap_or(0));
                }
            }
        }
        let shapes = old_shapes(&new);
        let first = self.block + 1;
        let count = shapes.len() as u32 / 1000 + 1;
        self.block += count;
        let mine: Vec<String> = (first..first + count).map(|b| b.to_string()).collect();
        let mut all = String::new();
        let mut pieces = Vec::new();
        for (i, s) in shapes.iter().enumerate() {
            let id = first * 1024 + i as u32 / 1000 * 1024 + i as u32 % 1000 + 1;
            let set = format!("_x0000_s{id}");
            let set = [("id", set.as_str())];
            let piece = patch::set_attributes(&new[s.clone()], 0, "shape", &set);
            let piece = piece.map_err(|e| e.to_string())?.unwrap_or_default();
            all.push_str(&piece);
            pieces.push((s.clone(), piece));
        }
        let with_map = |text: &str, old: &[u32]| -> Option<String> {
            let at = text.find("<o:idmap")?;
            let tag = at + text[at..].find('>')? + 1;
            let mut list: Vec<String> = old.iter().map(ToString::to_string).collect();
            list.extend(mine.iter().cloned());
            let set = format!("<o:idmap v:ext=\"edit\" data=\"{}\"", list.join(","));
            let end = if text[at..tag].ends_with("/>") {
                "/>"
            } else {
                ">"
            };
            Some(format!("{}{set}{end}{}", &text[..at], &text[tag..]))
        };
        let Some(part) = own.filter(|p| self.w.book.pkg.has(p)) else {
            let text = replace(&new, 0..new.len(), &pieces);
            let text = with_map(&text, &[]).unwrap_or(text);
            return Ok(Some(self.new_part(from, text.into_bytes())?));
        };
        let text = self.w.book.pkg.read_text(&part)?;
        let mut text = with_map(&text, &blocks(&text)).unwrap_or(text);
        if !text.contains("_x0000_t202\"") && !text.contains("_x0000_t202'") {
            let from = new.find("<v:shapetype");
            let kind = from.and_then(|a| {
                let end = new[a..].find("</v:shapetype>")?;
                Some(&new[a..a + end + "</v:shapetype>".len()])
            });
            all.insert_str(0, kind.unwrap_or_default());
        }
        let end = text
            .rfind("</xml>")
            .ok_or_else(|| format!("the part {part} has no end that notes can be put before"))?;
        text.insert_str(end, &all);
        self.w.book.pkg.write(&part, text.into_bytes());
        Ok(None)
    }

    /// Writes what the file says of its parts. Gives the looks of rules that
    /// join those of the workbook.
    pub(super) fn finish(self) -> Result<String, String> {
        let pkg = &mut self.w.book.pkg;
        let mut dead = false;
        if let Some(before) = &self.before {
            let now = live(pkg)?;
            for p in before.iter().filter(|p| !now.contains(*p)) {
                pkg.remove(p);
                pkg.remove(&rels_of(p));
                dead = true;
            }
        }
        if dead || !self.types.is_empty() || !self.endings.is_empty() {
            let bad = |e: XmlError| format!("the part {TYPES} cannot be read: {e}");
            let text = opened(pkg.read_text(TYPES)?).map_err(bad)?;
            let mut endings = self.endings;
            let cut = patch::map_elements(&text, &mut |at| {
                if at.name == "Default" {
                    let ending = attr(at.attrs, "Extension").unwrap_or_default();
                    endings.remove(&ending.to_lowercase());
                }
                let part = attr(at.attrs, "PartName").filter(|_| at.name == "Override");
                let gone = part.is_some_and(|p| !pkg.has(p.trim_start_matches('/')));
                if dead && gone {
                    Change::gone()
                } else {
                    Change::default()
                }
            });
            let text = cut.map_err(bad)?.unwrap_or(text);
            let t = tops(&text).map_err(bad)?;
            let first = t.all.first().map_or(t.end, |f| f.all.start);
            let p = t.prefix;
            let defaults: String = (endings.iter())
                .map(|(e, k)| {
                    let (e, k) = (escape_attr(e), escape_attr(k));
                    format!("<{p}Default Extension=\"{e}\" ContentType=\"{k}\"/>")
                })
                .collect();
            let parts: String = (self.types.iter())
                .map(|(n, k)| {
                    let (n, k) = (escape_attr(n), escape_attr(k));
                    format!("<{p}Override PartName=\"/{n}\" ContentType=\"{k}\"/>")
                })
                .collect();
            let new = [(first..first, defaults), (t.end..t.end, parts)];
            let out = replace(&text, 0..text.len(), &new);
            pkg.write(TYPES, out.into_bytes());
        }
        if !self.used {
            return Ok(String::new());
        }
        Ok(self.looks.concat())
    }
}

/// Notes whose authors name no comment that is gone: Excel looks for it.
fn without_talk(xml: String) -> Result<String, XmlError> {
    let mut used: HashSet<usize> = HashSet::new();
    patch::map_elements(&xml, &mut |at| {
        let id = attr(at.attrs, "authorId").and_then(|v| v.trim().parse::<usize>().ok());
        used.extend(id.filter(|_| at.name == "comment"));
        Change::default()
    })?;
    let mut n = 0;
    let out = patch::map_elements(&xml, &mut |at| {
        if at.name != "author" {
            return Change::default();
        }
        n += 1;
        let dead = at.text.is_some_and(|t| t.starts_with("tc=")) && !used.contains(&(n - 1));
        Change::text(dead.then(String::new))
    })?;
    Ok(out.unwrap_or(xml))
}

/// The names of relationships a part uses.
fn ids_in(xml: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    let mut r = Reader::new(xml);
    while let Ok(Some((t, _))) = r.next_token() {
        if let Token::Start { attrs, .. } = t {
            if !attrs.contains("rId") && !attrs.contains(':') {
                continue;
            }
            for a in crate::xml::Attrs::new(attrs).flatten() {
                if a.name.contains(':') && !a.name.starts_with("xmlns") {
                    out.insert(unescape(a.raw).into_owned());
                }
            }
        }
    }
    out
}

/// Puts one of the lists only newer Excels know into a sheet.
pub(super) fn join_ext(xml: &str, ext: &str) -> Result<String, XmlError> {
    let own = tops(ext)?;
    let uri = attr(own.attrs, "uri").unwrap_or_default().to_lowercase();
    let t = tops(xml)?;
    let Some(list) = t.find("extLst") else {
        let new = format!("<extLst xmlns=\"{MAIN}\">{ext}</extLst>");
        return Ok(replace(xml, 0..xml.len(), &[(t.end..t.end, new)]));
    };
    let from = list.all.start;
    let inner = &xml[list.all.clone()];
    let lists = tops(inner)?;
    let same = lists.all.iter().find(|e| {
        attr(e.attrs, "uri").is_some_and(|u| u.to_lowercase() == uri) && e.inner.is_some()
    });
    let Some(same) = same else {
        // Rules come before small charts.
        let first = if uri.starts_with("{78c0d931") {
            lists.all.first().map_or(lists.end, |f| f.all.start)
        } else {
            lists.end
        };
        let ext = with(ext, &format!(" xmlns=\"{MAIN}\""));
        let at = from + first;
        return Ok(replace(xml, 0..xml.len(), &[(at..at, ext)]));
    };
    // <ext><x14:sparklineGroups><x14:sparklineGroup>…
    let (Some(new), there) = (own.all.first(), from + same.all.start) else {
        return Ok(xml.to_owned());
    };
    let list = &ext[new.all.clone()];
    let says = format!("{}{}", declared(own.attrs, ""), declared(new.attrs, ""));
    let entries: String = (tops(list)?.all.iter())
        .map(|e| with(&list[e.all.clone()], &says))
        .collect();
    let old = &inner[same.all.clone()];
    let Some(into) = tops(old)?.all.into_iter().find(|t| t.name == new.name) else {
        return Ok(xml.to_owned());
    };
    let Some(end) = into.inner.map(|i| there + i.end) else {
        return Ok(xml.to_owned());
    };
    Ok(replace(xml, 0..xml.len(), &[(end..end, entries)]))
}

/// Notes whose marks for comments older programs may pass over.
fn ignoring(xml: &str) -> Result<String, XmlError> {
    const COMPATIBLE: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
    const REVISION: &str = "http://schemas.microsoft.com/office/spreadsheetml/2014/revision";
    let t = tops(xml)?;
    let mut set: Vec<(&str, &str)> = Vec::new();
    let old = attr(t.attrs, "mc:Ignorable").unwrap_or_default();
    let list = if old.split_ascii_whitespace().any(|w| w == "xr") {
        old.into_owned()
    } else {
        format!("{old} xr").trim().to_owned()
    };
    set.push(("xmlns:mc", COMPATIBLE));
    set.push(("xmlns:xr", REVISION));
    set.push(("mc:Ignorable", &list));
    Ok(patch::set_attributes(xml, 0, "comments", &set)?.unwrap_or_else(|| xml.to_owned()))
}

/// Puts looks of rules into the list of a workbook.
pub(super) fn join_looks(styles: &str, looks: &str) -> Result<String, XmlError> {
    let t = tops(styles)?;
    let main = format!(" xmlns=\"{MAIN}\"");
    let says = if t.prefix.is_empty() { "" } else { &main };
    let wrapped = format!("<x>{looks}</x>");
    let new = tops(&wrapped)?.all;
    let all: String = (new.iter())
        .map(|d| with(&wrapped[d.all.clone()], says))
        .collect();
    let p = t.prefix;
    let (at, old) = match t.find("dxfs") {
        Some(l) => (l.all.clone(), styles[l.all.clone()].to_owned()),
        None => {
            let next = ["tableStyles", "colors", "extLst"];
            let next = t.all.iter().find(|x| next.contains(&x.name));
            let at = next.map_or(t.end, |n| n.all.start);
            (at..at, format!("<{p}dxfs count=\"0\"/>"))
        }
    };
    let old = opened(old)?;
    let inside = tops(&old)?;
    let n = (inside.all.len() + new.len()).to_string();
    let end = inside.end;
    let list = replace(&old, 0..old.len(), &[(end..end, all)]);
    let set = [("count", n.as_str())];
    let list = patch::set_attributes(&list, 0, "dxfs", &set)?.unwrap_or(list);
    Ok(replace(styles, 0..styles.len(), &[(at, list)]))
}
