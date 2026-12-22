//! Slicers for pivot tables an existing workbook has already.
//!
//! A slicer shows a button for each label of a field. So the source of the
//! pivot table has to list the labels of that field, and the pivot table has
//! to say which of them it shows, also where the field stands nowhere in it.

use std::collections::{BTreeSet, HashMap};

use super::graft::{MAIN, opened, rels, tops};
use super::patch::{self, Change, set_attributes};
use super::pivots::number;
use super::styles::StyleBook;
use super::{Work, esc};
use crate::addr::{CellRef, Range};
use crate::build::{Content, PivotLabel, SlicerOf};
use crate::date::{FROM_1904, parse_iso};
use crate::decode::suggest;
use crate::formula::Value;
use crate::formula::ast::ErrKind;
use crate::formula::functions::pivot::Label;
use crate::model::{Slicer, SlicerTitle, Timeline, TimelineLevel, Workbook};
use crate::numfmt;
use crate::xml::{XmlError, attr};

/// A slicer or a timeline of a copied sheet, in the words of the
/// instructions.
pub(super) enum Said {
    Slicer(Slicer),
    Timeline(Timeline),
}

/// A pivot table of the workbook.
#[derive(Debug, Clone)]
pub(super) struct OldPivot {
    pub(super) sheet: usize,
    pub(super) part: String,
    pub(super) name: String,
    /// The part that holds what it sums up.
    pub(super) cache: String,
    /// The cells it sums up.
    pub(super) source: Option<(usize, Range)>,
}

/// The most labels of a field with a slicer.
const MAX_LABELS: usize = 100_000;
/// The most slicers that are copied with their sheets.
pub(super) const MAX_COPIED: usize = 1000;

/// A label, so that those Excel takes for one are the same.
fn key(content: &Content) -> Label {
    match content {
        Content::Number(n) => {
            // Excel writes days and times by the second.
            let n = (n * 86_400.0).round() / 86_400.0;
            Label::of(&Value::Num(n))
        }
        Content::Text(t) => Label::of(&Value::text(t)),
        Content::Bool(b) => Label::Bool(*b),
        Content::Error(e) => Label::Error(*e),
        _ => Label::Blank,
    }
}

/// The labels a source lists for a field.
fn read_labels(shared: &str) -> Result<Vec<PivotLabel>, XmlError> {
    let mut out: Vec<PivotLabel> = Vec::new();
    patch::map_elements(shared, &mut |at| {
        if at.depth != 1 {
            return Change::default();
        }
        let v = attr(at.attrs, "v").unwrap_or_default();
        let content = match at.name {
            "s" => Content::Text(crate::book::unescape_x(&v)),
            "n" => v.trim().parse().map_or(Content::Blank, Content::Number),
            "d" => parse_iso(&v).map_or(Content::Blank, Content::Number),
            "b" => Content::Bool(matches!(v.trim(), "1" | "true")),
            "e" => ErrKind::parse(v.trim()).map_or(Content::Blank, Content::Error),
            _ => Content::Blank,
        };
        out.push(PivotLabel {
            content,
            date: at.name == "d",
            found: out.len() as u32,
            hidden: false,
        });
        Change::default()
    })?;
    Ok(out)
}

/// What a pivot table does to a field of its source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Own {
    /// Nothing: its labels are those of the cells.
    No,
    /// Other fields put its labels into groups.
    Under,
    /// It holds steps of time or of numbers.
    Steps,
    /// It holds groups of labels somebody has chosen.
    Groups,
    /// It is calculated.
    Worked,
}

/// The labels of a list that the source had when it was read last.
fn still_used(list: &str) -> Result<BTreeSet<u32>, XmlError> {
    let (mut out, mut n) = (BTreeSet::new(), 0);
    patch::map_elements(list, &mut |at| {
        if at.depth == 1 {
            if !attr(at.attrs, "u").is_some_and(|v| v == "1" || v == "true") {
                out.insert(n);
            }
            n += 1;
        }
        Change::default()
    })?;
    Ok(out)
}

/// What a pivot table says of a field: the labels in order, and whether each
/// is hidden.
fn read_items(field: &str) -> Result<Vec<(u32, bool)>, XmlError> {
    let mut out = Vec::new();
    patch::map_elements(field, &mut |at| {
        if at.name == "item"
            && let Some(x) = number(at.attrs, "x")
        {
            let hidden = attr(at.attrs, "h").is_some_and(|v| v == "1" || v == "true");
            out.push((x, hidden));
        }
        Change::default()
    })?;
    Ok(out)
}

/// A field of a pivot table with the labels it lacks.
fn with_items(field: &str, order: &[u32], days: bool) -> Result<String, XmlError> {
    let there: BTreeSet<u32> = read_items(field)?.into_iter().map(|i| i.0).collect();
    let more = order.iter().filter(|x| !there.contains(x));
    let field = opened(field.to_owned())?;
    let t = tops(&field)?;
    let item = |x: &u32| format!("<item xmlns=\"{MAIN}\" x=\"{x}\"/>");
    let Some(items) = t.find("items") else {
        let mut all: String = more.map(item).collect();
        let mut n = order.len();
        // Excel repairs a list without the line of the total, unless the
        // field has none.
        if !attr(t.attrs, "defaultSubtotal").is_some_and(|v| v == "0" || v == "false") {
            all.push_str(&format!("<item xmlns=\"{MAIN}\" t=\"default\"/>"));
            n += 1;
        }
        let first = t.all.first().map_or(t.end, |f| f.all.start);
        let list = format!("<items xmlns=\"{MAIN}\" count=\"{n}\">{all}</items>");
        let new = format!("{}{list}{}", &field[..first], &field[first..]);
        if days && attr(t.attrs, "numFmtId").is_none() {
            let set = [("numFmtId", "14")];
            return Ok(set_attributes(&new, 0, "pivotField", &set)?.unwrap_or(new));
        }
        return Ok(new);
    };
    let list = opened(field[items.all.clone()].to_owned())?;
    let inside = tops(&list)?;
    // Totals come last.
    let last = inside.all.iter().find(|i| attr(i.attrs, "t").is_some());
    let at = last.map_or(inside.end, |l| l.all.start);
    let mut n = inside.all.len();
    let all: String = more
        .map(|x| {
            n += 1;
            item(x)
        })
        .collect();
    let new = format!("{}{all}{}", &list[..at], &list[at..]);
    let count = n.to_string();
    let new = set_attributes(&new, 0, "items", &[("count", &count)])?.unwrap_or(new);
    Ok(format!(
        "{}{new}{}",
        &field[..items.all.start],
        &field[items.all.end..]
    ))
}

impl Work<'_, '_> {
    /// The pivot tables of the workbook.
    pub(super) fn old_pivots(&mut self) -> Result<Vec<OldPivot>, String> {
        let mut out = Vec::new();
        for sheet in 0..self.book.sheets.len() {
            let part = self.book.sheets[sheet].part.clone();
            for (part, name, _) in super::pivots::listed(&mut self.book.pkg, &part, "/pivotTable")?
            {
                let mut all = rels(&mut self.book.pkg, &part)?.into_iter();
                let cache = all.find(|r| r.kind.ends_with("/pivotCacheDefinition") && !r.external);
                let Some(cache) = cache.filter(|c| self.book.pkg.has(&c.target)) else {
                    continue;
                };
                out.push(OldPivot {
                    sheet,
                    part,
                    name,
                    cache: cache.target,
                    source: None,
                });
            }
        }
        let known = self.book.pivots()?;
        for p in &mut out {
            let hit = known.iter().find(|k| k.cache == p.cache);
            p.source = hit.and_then(|k| k.source_in(&self.book));
        }
        Ok(out)
    }

    /// The slicers that filter pivot tables the workbook has, by their place
    /// in the instructions, with what they filter and the header of its
    /// column. The pivot tables and their sources are made ready for them.
    pub(super) fn old_slicers(
        &mut self,
        wb: &Workbook,
        old: &[OldPivot],
        tabs: &[u32],
        looks: &mut StyleBook,
    ) -> Result<HashMap<(usize, usize), (SlicerOf, String)>, String> {
        let mut out = HashMap::new();
        let timed = if wb
            .sheets
            .iter()
            .any(|s| s.slicers.iter().any(|l| l.table.is_none()))
        {
            self.old_timed()?
        } else {
            Vec::new()
        };
        for (si, sheet) in wb.sheets.iter().enumerate() {
            for (i, s) in sheet.slicers.iter().enumerate() {
                let path = format!("/add/{}/slicers/{i}", esc(&sheet.name));
                if s.table.is_some() || s.pivot.0.is_empty() {
                    continue;
                }
                let Some(found) = self.find_old(&s.pivot.0, si, old, &path) else {
                    continue;
                };
                // A column of a pivot table has a slicer or a timeline.
                let column = s.column.trim().to_lowercase();
                let timeline = found.iter().find(|p| {
                    let tab = tabs.get(p.sheet).copied().unwrap_or(0);
                    let name = p.name.trim().to_lowercase();
                    timed.iter().any(|t| {
                        t.column.trim().to_lowercase() == column
                            && (t.pivots.iter())
                                .any(|(a, b)| *a == tab && b.trim().to_lowercase() == name)
                    })
                });
                if let Some(p) = timeline {
                    let message = format!(
                        "the pivot table \"{}\" has a timeline for this column",
                        p.name
                    );
                    let hint = "a column of a pivot table has one slicer or one timeline";
                    self.err(&format!("{path}/column"), message, Some(hint.into()));
                    continue;
                }
                let others = old.iter().filter(|p| p.cache == found[0].cache);
                let others: Vec<String> = others.map(|p| p.part.clone()).collect();
                let one = self.old_slicer(&found, &others, &s.column, tabs, &path, looks)?;
                out.extend(one.map(|o| ((si, i), o)));
            }
        }
        Ok(out)
    }

    /// The pivot tables of the workbook a slicer or a timeline names, or
    /// `None` if they are new, or if something is wrong, which is said.
    pub(super) fn find_old<'o>(
        &mut self,
        names: &[String],
        si: usize,
        old: &'o [OldPivot],
        path: &str,
    ) -> Option<Vec<&'o OldPivot>> {
        let lower = |s: &str| s.trim().to_lowercase();
        let mut found: Vec<&OldPivot> = Vec::new();
        let mut new = 0;
        for want in names.iter().take(self.limits.pivots) {
            let want = lower(want);
            let mut all: Vec<&OldPivot> = old.iter().filter(|p| lower(&p.name) == want).collect();
            // With the name of its sheet, as in a formula.
            if let (true, Some((on, name))) = (all.is_empty(), want.rsplit_once('!')) {
                let bare = on.strip_prefix('\'').and_then(|o| o.strip_suffix('\''));
                let on = bare.map_or_else(|| on.to_owned(), |o| o.replace("''", "'"));
                all = (old.iter())
                    .filter(|p| lower(&p.name) == name)
                    .filter(|p| lower(&self.book.sheets[p.sheet].name) == on)
                    .collect();
            }
            match all[..] {
                [] => new += 1,
                [one] => found.push(one),
                _ => match all.iter().find(|p| p.sheet == si) {
                    Some(one) => found.push(one),
                    None => {
                        let message = format!(
                            "several sheets have a pivot table named \"{}\"",
                            all[0].name
                        );
                        let hint = "put it on the sheet of the one that is meant, or name that sheet as well, such as \"Sheet!Name\"";
                        self.err(&format!("{path}/pivot"), message, Some(hint.into()));
                    }
                },
            }
        }
        if found.is_empty() || !self.problems.is_empty() {
            return None;
        }
        found.sort_by(|a, b| (a.sheet, &a.part).cmp(&(b.sheet, &b.part)));
        found.dedup_by(|a, b| a.part == b.part);
        let other = found.iter().find(|p| p.cache != found[0].cache);
        if new > 0 || other.is_some() {
            let message = match other {
                Some(p) => format!(
                    "the pivot tables \"{}\" and \"{}\" do not share their source in the file",
                    found[0].name, p.name
                ),
                None => format!(
                    "the workbook has \"{}\" already, and the others are new",
                    found[0].name
                ),
            };
            let hint = "give each one of its own";
            self.err(&format!("{path}/pivot"), message, Some(hint.into()));
            return None;
        }
        Some(found)
    }

    fn old_slicer(
        &mut self,
        pivots: &[&OldPivot],
        all_parts: &[String],
        column: &str,
        tabs: &[u32],
        path: &str,
        looks: &mut StyleBook,
    ) -> Result<Option<(SlicerOf, String)>, String> {
        let cache = pivots[0].cache.clone();
        let bad = |e: XmlError| format!("the part {cache} cannot be read: {e}");
        let mut text = opened(self.book.pkg.read_text(&cache)?).map_err(bad)?;

        // ----- the field -----
        let (mut names, mut odd, mut cubes) = (Vec::new(), false, false);
        patch::map_elements(&text, &mut |at| {
            match at.name {
                "cacheField" => {
                    let name = attr(at.attrs, "name").unwrap_or_default();
                    let own = if attr(at.attrs, "formula").is_some() || at.depth != 2 {
                        Own::Worked
                    } else {
                        Own::No
                    };
                    names.push((crate::book::unescape_x(&name), own));
                }
                "fieldGroup" | "groupItems" | "discretePr" => {
                    if let Some(l) = names.last_mut() {
                        l.1 = l.1.max(match at.name {
                            "fieldGroup" => Own::Under,
                            "groupItems" => Own::Steps,
                            _ => Own::Groups,
                        });
                    }
                }
                "cacheSource" => {
                    odd |= attr(at.attrs, "type").is_none_or(|t| t != "worksheet");
                }
                "cacheHierarchies" => cubes = true,
                _ => {}
            }
            Change::default()
        })
        .map_err(bad)?;
        let want = column.trim().to_lowercase();
        let Some(field) = names.iter().position(|n| n.0.trim().to_lowercase() == want) else {
            let all: Vec<&str> = names.iter().map(|n| n.0.as_str()).collect();
            let hint = suggest(column, &all);
            let message = format!(
                "the source of the pivot table \"{}\" has no column \"{column}\"",
                pivots[0].name
            );
            self.err(&format!("{path}/column"), message, hint);
            return Ok(None);
        };
        let (label, own) = names.swap_remove(field);
        if own == Own::Worked || cubes {
            let (message, hint) = if cubes {
                let name = &pivots[0].name;
                let message = format!("the pivot table \"{name}\" sums up a data model or a cube");
                (message, "insert this slicer in Excel")
            } else {
                let message = format!("\"{label}\" is calculated by the pivot table itself");
                (
                    message,
                    "Excel has no slicers for such fields either; use a field that comes from the source",
                )
            };
            self.err(path, message, Some(hint.into()));
            return Ok(None);
        }
        let source = pivots[0].source.filter(|_| !odd);
        // The labels of groups, and of data from outside, are those the file
        // lists.
        let cells = source.filter(|(_, r)| own == Own::No && field < r.cols() as usize);

        // ----- its labels: those the file lists, and those of the cells -----
        let t = tops(&text).map_err(bad)?;
        let shared = t.find("cacheFields").and_then(|l| {
            let list = tops(&text[l.all.clone()]).ok()?;
            let one = list.all.get(field)?;
            let from = l.all.start + one.all.start;
            let inner = tops(&text[l.all.clone()][one.all.clone()]).ok()?;
            let place = if own >= Own::Steps {
                let g = &inner.find("fieldGroup")?.all;
                let at = one.all.start;
                let group = tops(&text[l.all.clone()][at + g.start..at + g.end]).ok()?;
                let s = &group.find("groupItems")?.all;
                g.start + s.start..g.start + s.end
            } else {
                inner.find("sharedItems")?.all.clone()
            };
            let plain = attr(one.attrs, "numFmtId").is_some_and(|v| v == "0");
            Some((from + place.start..from + place.end, from, plain))
        });
        let Some((shared, head, plain)) = shared else {
            return Err(format!(
                "the part {cache} does not list the labels of its fields"
            ));
        };
        let mut labels = read_labels(&text[shared.clone()]).map_err(bad)?;
        let listed = labels.len();
        let mut known: HashMap<Label, u32> = HashMap::new();
        for l in &labels {
            known.entry(key(&l.content)).or_insert(l.found);
        }
        let (now, open) = match cells {
            Some((sheet, range)) => self.labels_in(sheet, range, field as u32, looks)?,
            None => (Vec::new(), false),
        };
        if open {
            let message = format!(
                "the column \"{label}\" holds formulas Heseb does not calculate, so its labels are not known"
            );
            self.err(path, message, Some("insert this slicer in Excel".into()));
            return Ok(None);
        }
        let mut here: BTreeSet<u32> = BTreeSet::new();
        if cells.is_none() {
            if labels.is_empty() || labels.len() > MAX_LABELS {
                let message = if labels.is_empty() {
                    format!("the file does not say which labels \"{label}\" has")
                } else {
                    format!("\"{label}\" has more than {MAX_LABELS} labels")
                };
                let hint =
                    "insert this slicer in Excel, or use a field that stands in the pivot table";
                self.err(path, message, Some(hint.into()));
                return Ok(None);
            }
            here = still_used(&text[shared.clone()]).map_err(bad)?;
        }
        for (content, date) in now {
            let next = labels.len() as u32;
            let found = *known.entry(key(&content)).or_insert(next);
            here.insert(found);
            if found == next {
                if labels.len() >= MAX_LABELS {
                    let message = format!("\"{label}\" has more than {MAX_LABELS} labels");
                    self.err(path, message, None);
                    return Ok(None);
                }
                labels.push(PivotLabel {
                    content,
                    date,
                    found,
                    hidden: false,
                });
            }
        }

        // ----- the pivot tables -----
        let mut order: Vec<u32> = (0..labels.len() as u32).collect();
        let value = |x: &u32| match &labels[*x as usize].content {
            Content::Number(n) => Value::Num(*n),
            Content::Text(t) => Value::text(t),
            Content::Bool(b) => Value::Bool(*b),
            Content::Error(e) => Value::Err(*e),
            _ => Value::Empty,
        };
        // Steps of time and of numbers stand in their order already.
        if own != Own::Steps {
            order.sort_by(|a, b| crate::build::label_order(&value(a), &value(b)));
        }
        let full = || labels.iter().filter(|l| l.content != Content::Blank);
        let days = full().next().is_some() && full().all(|l| l.date);
        let mut shown: Vec<Vec<(u32, bool)>> = Vec::new();
        for part in all_parts {
            let bad = |e: XmlError| format!("the part {part} cannot be read: {e}");
            let xml = self.book.pkg.read_text(part)?;
            let t = tops(&xml).map_err(bad)?;
            let mine = pivots.iter().any(|p| p.part == *part);
            let place = t.find("pivotFields").and_then(|l| {
                let list = tops(&xml[l.all.clone()]).ok()?;
                let one = list.all.get(field)?;
                Some(l.all.start + one.all.start..l.all.start + one.all.end)
            });
            let Some(place) = place else {
                return Err(format!("the part {part} does not list its fields"));
            };
            let old = &xml[place.clone()];
            let had = read_items(old).map_err(bad)?;
            if !mine && had.is_empty() {
                continue;
            }
            let new = with_items(old, &order, days).map_err(bad)?;
            if mine {
                shown.push(read_items(&new).map_err(bad)?);
            }
            let low = |k: &str| number(t.attrs, k).unwrap_or(0) < 4;
            let mut set = Vec::new();
            for k in ["updatedVersion", "createdVersion"] {
                if mine && low(k) {
                    set.push((k, "4"));
                }
            }
            let mut out = format!("{}{new}{}", &xml[..place.start], &xml[place.end..]);
            if !set.is_empty() {
                let new = set_attributes(&out, 0, "pivotTableDefinition", &set);
                out = new.map_err(bad)?.unwrap_or(out);
            }
            if out != xml {
                self.book.pkg.write(part, out.into_bytes());
            }
        }
        let hidden = |items: &[(u32, bool)]| -> BTreeSet<u32> {
            items.iter().filter(|i| i.1).map(|i| i.0).collect()
        };
        if let Some(i) = shown.iter().position(|s| hidden(s) != hidden(&shown[0])) {
            let message = format!(
                "the pivot tables \"{}\" and \"{}\" filter \"{label}\" in different ways",
                pivots[0].name, pivots[i].name
            );
            let hint = "give each a slicer of its own";
            self.err(&format!("{path}/pivot"), message, Some(hint.into()));
            return Ok(None);
        }

        // ----- the source -----
        let more = labels.len() > listed;
        if more {
            let list = crate::write::shared_items(&labels);
            let says = format!(" xmlns=\"{MAIN}\"");
            text.replace_range(shared, &super::graft::with(&list, &says));
            if days && plain {
                let set = [("numFmtId", "14")];
                let new = set_attributes(&text[head..], 0, "cacheField", &set);
                if let Some(new) = new.map_err(bad)? {
                    text.replace_range(head.., &new);
                }
            }
            let set = [("saveData", "0"), ("refreshOnLoad", "1")];
            let new = set_attributes(&text, 0, "pivotCacheDefinition", &set);
            text = new.map_err(bad)?.unwrap_or(text);
            // The copy of the cells does not know the new labels. Excel
            // reads the cells again when it opens the file.
            text = self.without_records(&cache, text)?;
        }
        if own != Own::No && source.is_some() {
            // Which of the groups hold data is only known to Excel. It looks
            // when it reads the cells again.
            let set = [("refreshOnLoad", "1")];
            let new = set_attributes(&text, 0, "pivotCacheDefinition", &set);
            text = new.map_err(bad)?.unwrap_or(text);
        }
        let id = self.source_number(&cache, &mut text)?;
        self.book.pkg.write(&cache, text.into_bytes());
        let first = shown.first().cloned().unwrap_or_default();
        let items = first.into_iter().map(|(x, h)| (x, !h, here.contains(&x)));
        let of = SlicerOf::Old {
            pivots: (pivots.iter())
                .map(|p| (tabs.get(p.sheet).copied().unwrap_or(0), p.name.clone()))
                .collect(),
            source: id,
            field: label.clone(),
            items: items.collect(),
        };
        Ok(Some((of, label)))
    }

    /// The labels of a column of a source in the order of the cells, and
    /// whether some are not known.
    pub(super) fn labels_in(
        &mut self,
        sheet: usize,
        r: Range,
        field: u32,
        looks: &mut StyleBook,
    ) -> Result<(Vec<(Content, bool)>, bool), String> {
        let col = r.c1 + field;
        let mut out = Vec::new();
        let mut open = false;
        let Some(index) = self.sheets[sheet].take() else {
            return Ok((out, true));
        };
        let mut seen = std::collections::HashSet::new();
        let data = Range { r1: r.r1 + 1, ..r };
        let mut filled = 0u32;
        for x in index.rows_in(data) {
            for c in index.cells_in(x, col, col) {
                let value = self.cached(&index, c);
                open |= c.formula.is_some() && c.value.is_none() && c.inline.is_none();
                let look = looks.shown(&mut self.book, c.style)?;
                let mut content = match value {
                    Value::Num(n) => Content::Number(n),
                    Value::Text(t) if !t.is_empty() => Content::Text(t.to_string()),
                    Value::Bool(b) => Content::Bool(b),
                    Value::Err(e) => Content::Error(e),
                    _ => continue,
                };
                filled += 1;
                let days = numfmt::is_date_format(&look.code);
                let date = match &mut content {
                    Content::Number(n) if days => {
                        if self.book.date1904 {
                            *n += FROM_1904;
                        }
                        *n >= 61.0
                    }
                    _ => false,
                };
                if seen.insert(key(&content)) {
                    out.push((content, date));
                }
            }
        }
        if filled < data.rows() {
            out.push((Content::Blank, false));
        }
        self.sheets[sheet] = Some(index);
        Ok((out, open))
    }

    /// The number by which slicers know a source; it gets one if it has
    /// none.
    pub(super) fn source_number(&mut self, part: &str, text: &mut String) -> Result<u32, String> {
        let bad = |e: XmlError| format!("the part {part} cannot be read: {e}");
        let mut own = None;
        patch::map_elements(text, &mut |at| {
            own = own.or(number(at.attrs, "pivotCacheId").filter(|_| at.depth > 0));
            Change::default()
        })
        .map_err(bad)?;
        if let Some(id) = own {
            return Ok(id);
        }
        let book = self.book.workbook_part.clone();
        let used = super::pivots::source_numbers(&mut self.book.pkg, &book)?;
        let id = (1..).find(|n| !used.contains(n)).unwrap_or(1);
        let t = tops(text).map_err(bad)?;
        let low = |k: &str| number(t.attrs, k).unwrap_or(0) < 4;
        let set: Vec<(&str, &str)> = (["createdVersion", "refreshedVersion"].into_iter())
            .filter(|k| low(k))
            .map(|k| (k, "4"))
            .collect();
        if !set.is_empty() {
            let new = set_attributes(text, 0, "pivotCacheDefinition", &set).map_err(bad)?;
            if let Some(new) = new {
                *text = new;
            }
        }
        // Excel leaves the place for the number in every source it saves.
        let number = id.to_string();
        let set = [("pivotCacheId", number.as_str())];
        let new = set_attributes(text, 3, "pivotCacheDefinition", &set);
        if let Some(new) = new.map_err(bad)? {
            *text = new;
            return Ok(id);
        }
        let ext = format!(
            "<ext xmlns:x14=\"http://schemas.microsoft.com/office/spreadsheetml/2009/9/main\" uri=\"{{725AE2AE-9491-48be-B2B4-4EB974FC3084}}\"><x14:pivotCacheDefinition pivotCacheId=\"{id}\"/></ext>"
        );
        *text = super::graft::join_ext(text, &ext).map_err(bad)?;
        Ok(id)
    }

    /// The source of a pivot table without its copy of the cells.
    fn without_records(&mut self, part: &str, text: String) -> Result<String, String> {
        let bad = |e: XmlError| format!("the part {part} cannot be read: {e}");
        let mut gone = Vec::new();
        for r in rels(&mut self.book.pkg, part)? {
            if r.kind.ends_with("/pivotCacheRecords") && !r.external {
                gone.push(r);
            }
        }
        if gone.is_empty() {
            return Ok(text);
        }
        let out = patch::map_elements(&text, &mut |at| Change {
            drop: if at.depth == 0 {
                vec!["r:id"]
            } else {
                Vec::new()
            },
            ..Change::default()
        });
        let name = crate::package::rels_of(part);
        let links = self.book.pkg.read_text(&name)?;
        let left = patch::remove_elements(&links, &mut |n, attrs| {
            let id = attr(attrs, "Id");
            n == "Relationship" && id.is_some_and(|id| gone.iter().any(|g| g.id == *id))
        });
        if let Some(new) = left.map_err(bad)? {
            self.book.pkg.write(&name, new.into_bytes());
        }
        for g in &gone {
            self.book.pkg.remove(&g.target);
        }
        let types = super::graft::TYPES;
        let list = self.book.pkg.read_text(types)?;
        let left = patch::remove_elements(&list, &mut |n, attrs| {
            let part = attr(attrs, "PartName").unwrap_or_default();
            let part = part.trim_start_matches('/');
            n == "Override" && gone.iter().any(|g| g.target.eq_ignore_ascii_case(part))
        });
        if let Some(new) = left.map_err(bad)? {
            self.book.pkg.write(types, new.into_bytes());
        }
        Ok(out.map_err(bad)?.unwrap_or(text))
    }
}

/// Where a drawing has a slicer: the cell of its corner, and the cell and the
/// offsets its other corner lies in, or its size, in EMU.
#[derive(Default, Clone)]
struct Spot {
    name: String,
    /// Column, offset, row, offset.
    from: [i64; 4],
    to: Option<[i64; 4]>,
    size: Option<(i64, i64)>,
}

/// EMU in a pixel.
const EMU: f64 = 9525.0;

impl Work<'_, '_> {
    /// The slicers of a sheet in the words of the instructions, for a copy of
    /// it. Tables are called as on the sheet itself. Where the pivot tables
    /// stand on another sheet, that is given as well.
    pub(super) fn slicers_said(&mut self, si: usize) -> Result<Vec<(Said, Option<usize>)>, String> {
        let part = self.book.sheets[si].part.clone();
        let parts: Vec<String> = rels(&mut self.book.pkg, &part)?
            .into_iter()
            .filter(|r| {
                !r.external && (r.kind.ends_with("/slicer") || r.kind.ends_with("/timeline"))
            })
            .map(|r| r.target)
            .filter(|t| self.book.pkg.has(t))
            .collect();
        // Slicers, and timelines with what they show.
        let mut found: Vec<(String, String, Slicer, Option<Option<TimelineLevel>>)> = Vec::new();
        for part in parts {
            let text = self.book.pkg.read_text(&part)?;
            patch::map_elements(&text, &mut |at| {
                if at.name == "timeline" && at.depth == 1 && found.len() < MAX_COPIED {
                    let get = |k: &str| attr(at.attrs, k).map(|v| crate::book::unescape_x(&v));
                    let style = get("style").and_then(|s| {
                        let s = s.strip_prefix("TimeSlicerStyle")?.to_ascii_lowercase();
                        (s.starts_with("light") || s.starts_with("dark")).then_some(s)
                    });
                    let title = match get("showHeader").as_deref() {
                        Some("0" | "false") => SlicerTitle::None,
                        _ => get("caption").map_or(SlicerTitle::Column, SlicerTitle::Text),
                    };
                    let level = match number(at.attrs, "level") {
                        Some(0) => Some(TimelineLevel::Years),
                        Some(1) => Some(TimelineLevel::Quarters),
                        Some(3) => Some(TimelineLevel::Days),
                        _ => Some(TimelineLevel::Months),
                    };
                    let one = Slicer {
                        style,
                        title,
                        width: 480.0,
                        height: 144.0,
                        ..Slicer::default()
                    };
                    let name = get("name").unwrap_or_default();
                    found.push((name, get("cache").unwrap_or_default(), one, Some(level)));
                    return Change::default();
                }
                if at.name != "slicer" || found.len() >= MAX_COPIED {
                    return Change::default();
                }
                let get = |k: &str| attr(at.attrs, k).map(|v| crate::book::unescape_x(&v));
                let style = get("style").and_then(|s| {
                    let s = s.strip_prefix("SlicerStyle")?.to_ascii_lowercase();
                    (s.starts_with("light") || s.starts_with("dark")).then_some(s)
                });
                let title = match get("showCaption").as_deref() {
                    Some("0" | "false") => SlicerTitle::None,
                    _ => get("caption").map_or(SlicerTitle::Column, SlicerTitle::Text),
                };
                let one = Slicer {
                    style,
                    title,
                    buttons: f64::from(number(at.attrs, "columnCount").unwrap_or(1)),
                    button_height: get("rowHeight")
                        .and_then(|v| v.trim().parse::<f64>().ok())
                        .map_or(25.0, |h| (h / EMU).clamp(15.0, 400.0).round()),
                    ..Slicer::default()
                };
                let name = get("name").unwrap_or_default();
                found.push((name, get("cache").unwrap_or_default(), one, None));
                Change::default()
            })
            .map_err(|e| format!("the part {part} cannot be read: {e}"))?;
        }
        if found.is_empty() {
            return Ok(Vec::new());
        }
        // What they filter.
        let caches = self.old_caches()?;
        let tabs = self.tabs()?;
        let mut tables: HashMap<u32, (String, Vec<(u32, String)>)> = HashMap::new();
        for t in self
            .book
            .tables
            .clone()
            .into_iter()
            .filter(|t| t.sheet == si)
        {
            let ids = self.table_ids(&t.part)?;
            let columns = ids.columns.into_iter().zip(t.columns).collect();
            tables.insert(ids.id, (t.name, columns));
        }
        let timed: Vec<super::pivots::OldCache> = (self.old_timed()?.into_iter())
            .map(|t| super::pivots::OldCache {
                name: t.name,
                table: None,
                column: t.column,
                pivots: t.pivots,
            })
            .collect();
        let spots = self.spots(&part)?;
        let sheet = self.sheets[si].as_ref();
        let sizes = sheet.map(super::looks::sizes).transpose();
        let sizes = sizes.map_err(|e| format!("a sheet cannot be read: {e}"))?;
        let mut out = Vec::new();
        for (name, cache, mut one, level) in found {
            let mut elsewhere = None;
            let pool = if level.is_some() { &timed } else { &caches };
            let Some(c) = pool.iter().find(|c| c.name == cache) else {
                continue;
            };
            match c.table {
                Some((id, column)) => {
                    let Some((table, columns)) = tables.get(&id) else {
                        continue;
                    };
                    let Some(column) = columns.iter().find(|c| c.0 == column) else {
                        continue;
                    };
                    one.table = Some(table.clone());
                    one.column.clone_from(&column.1);
                }
                None => {
                    // The pivot tables of the copy, if the sheet has some of
                    // them.
                    let here = c.pivots.iter().filter(|p| Some(&p.0) == tabs.get(si));
                    let mut names: Vec<String> = here.map(|p| p.1.clone()).collect();
                    let mut on = None;
                    if names.is_empty() {
                        names = c.pivots.iter().map(|p| p.1.clone()).collect();
                        let tab = c.pivots.first().map(|p| p.0);
                        on = tabs.iter().position(|t| Some(*t) == tab);
                    }
                    one.pivot.0 = names;
                    elsewhere = on;
                    one.column.clone_from(&c.column);
                }
            }
            if let Some(s) = spots.iter().find(|s| s.name == name) {
                let cell = |i: usize| u32::try_from(s.from[i]).unwrap_or(0).min(16_383);
                one.at =
                    Some(CellRef::new(s.from[2].clamp(0, 1_048_575) as u32, cell(0)).to_string());
                let size = s.size.or_else(|| {
                    let (to, sheet, sizes) = (s.to?, sheet?, sizes.as_ref()?);
                    // As far as a slicer can reach over usual cells.
                    let reach = |a: i64, b: i64| a.max(0)..b.min(a.max(0) + 2_000);
                    let wide = |c: i64| match sizes.column(c as u32) {
                        Some((_, true)) => 0.0,
                        Some((w, false)) => (w * 7.0).round(),
                        None => 64.0,
                    };
                    let high = |r: i64| match sizes.row(sheet, r as u32) {
                        Some((_, true)) => 0.0,
                        Some((h, false)) => h * 4.0 / 3.0,
                        None => 20.0,
                    };
                    let w: f64 = reach(s.from[0], to[0]).map(wide).sum();
                    let h: f64 = reach(s.from[2], to[2]).map(high).sum();
                    let w = (w * EMU) as i64 + to[1] - s.from[1];
                    Some((w, (h * EMU) as i64 + to[3] - s.from[3]))
                });
                if let Some((w, h)) = size {
                    one.width = (w as f64 / EMU).clamp(20.0, 10_000.0).round();
                    one.height = (h as f64 / EMU).clamp(20.0, 10_000.0).round();
                }
            }
            let said = match level {
                Some(level) => Said::Timeline(Timeline {
                    pivot: one.pivot,
                    column: one.column,
                    at: one.at,
                    width: one.width,
                    height: one.height,
                    title: one.title,
                    level,
                    style: one.style,
                    alt: None,
                }),
                None => Said::Slicer(one),
            };
            out.push((said, elsewhere));
        }
        Ok(out)
    }

    /// Where the drawing of a sheet has its slicers.
    fn spots(&mut self, sheet: &str) -> Result<Vec<Spot>, String> {
        let Some(part) = super::graft::drawing_of(&mut self.book.pkg, sheet)? else {
            return Ok(Vec::new());
        };
        let text = self.book.pkg.read_text(&part)?;
        let mut out: Vec<Spot> = Vec::new();
        let mut now = Spot::default();
        patch::map_elements(&text, &mut |at| {
            if at.depth == 1 {
                now = Spot::default();
            }
            let place = ["col", "colOff", "row", "rowOff"]
                .iter()
                .position(|n| *n == at.name);
            let n = || {
                at.text
                    .and_then(|t| t.trim().parse::<i64>().ok())
                    .filter(|v| v.unsigned_abs() < 1 << 40)
                    .unwrap_or(0)
            };
            match (at.name, place) {
                (_, Some(i)) if at.parent == "from" => now.from[i] = n(),
                (_, Some(i)) if at.parent == "to" => {
                    now.to.get_or_insert_default()[i] = n();
                }
                ("ext", _) if at.depth == 2 => {
                    let get = |k| {
                        let v = attr(at.attrs, k)?.trim().parse::<i64>().ok()?;
                        (v.unsigned_abs() < 1 << 40).then_some(v)
                    };
                    now.size = get("cx").zip(get("cy"));
                }
                ("slicer" | "timeslicer", _) => {
                    let name = attr(at.attrs, "name").unwrap_or_default();
                    now.name = crate::book::unescape_x(&name);
                    out.push(now.clone());
                }
                _ => {}
            }
            Change::default()
        })
        .map_err(|e| format!("the part {part} cannot be read: {e}"))?;
        Ok(out)
    }
}
