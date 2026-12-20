//! Timelines for pivot tables an existing workbook has already.
//!
//! A timeline shows the days its pivot tables count: all of them, or those a
//! filter between two days lets through, as the pivot tables of a sheet that
//! was copied with its timeline have. Their numbers stay as they are.

use std::collections::{HashMap, HashSet};

use super::graft::{opened, rels};
use super::patch::{self, Change, set_attributes};
use super::pivots::number;
use super::slicers::OldPivot;
use super::styles::StyleBook;
use super::{Work, esc};
use crate::build::{Content, PlanTimed, SlicerOf, year_start};
use crate::date::{FROM_1904, parse_iso};
use crate::model::{TimelineLevel, Workbook};
use crate::xml::{XmlError, attr};

/// What a timeline of the workbook remembers.
pub(super) struct OldTimed {
    /// The name, which is a defined name as well.
    pub(super) name: String,
    /// The header of the column.
    pub(super) column: String,
    /// The number of the sheet and the name of each pivot table.
    pub(super) pivots: Vec<(u32, String)>,
}

/// The timelines for pivot tables of the workbook, by their place in the
/// instructions, with what they filter and the header of its column; and
/// what those remember that share it with one there is.
#[derive(Default)]
pub(super) struct Readied {
    pub(super) ready: HashMap<(usize, usize), (SlicerOf, String)>,
    pub(super) together: Vec<((usize, SlicerOf), String)>,
}

/// What a field of a source is, as far as a timeline asks.
#[derive(Default)]
struct Field {
    name: String,
    /// Calculated, or made of groups of labels somebody has chosen.
    own: bool,
    /// What the file says of its labels: whether there are other ones than
    /// days, and the first and the last day.
    others: bool,
    least: Option<f64>,
    most: Option<f64>,
}

/// What a pivot table does to the field of a timeline: nothing, the days
/// between two, or something else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Chosen {
    All,
    Days(i64, i64),
    Other,
}

impl Work<'_, '_> {
    /// What the timelines of the workbook remember.
    pub(super) fn old_timed(&mut self) -> Result<Vec<OldTimed>, String> {
        let book = self.book.workbook_part.clone();
        let mut out = Vec::new();
        for r in rels(&mut self.book.pkg, &book)? {
            if r.external || !r.kind.ends_with("/timelineCache") || !self.book.pkg.has(&r.target) {
                continue;
            }
            let text = self.book.pkg.read_text(&r.target)?;
            let mut one = OldTimed {
                name: String::new(),
                column: String::new(),
                pivots: Vec::new(),
            };
            patch::map_elements(&text, &mut |at| {
                if at.depth == 0 {
                    let name = attr(at.attrs, "name").unwrap_or_default();
                    one.name = crate::book::unescape_x(&name);
                    let column = attr(at.attrs, "sourceName").unwrap_or_default();
                    one.column = crate::book::unescape_x(&column);
                } else if at.name == "pivotTable" {
                    let name = attr(at.attrs, "name").unwrap_or_default();
                    let name = crate::book::unescape_x(&name);
                    one.pivots
                        .push((number(at.attrs, "tabId").unwrap_or(0), name));
                }
                Change::default()
            })
            .map_err(|e| format!("the part {} cannot be read: {e}", r.target))?;
            out.push(one);
        }
        Ok(out)
    }

    /// The timelines that filter pivot tables the workbook has, by their
    /// place in the instructions, with what they filter and the header of
    /// its column. The pivot tables and their sources are made ready for
    /// them.
    pub(super) fn old_timelines(
        &mut self,
        wb: &Workbook,
        old: &[OldPivot],
        tabs: &[u32],
        looks: &mut StyleBook,
    ) -> Result<Readied, String> {
        let mut out = Readied::default();
        if wb.sheets.iter().all(|s| s.timelines.is_empty()) {
            return Ok(out);
        }
        // The column, the pivot tables, the kind and the name.
        let mut there: Vec<(String, Vec<(u32, String)>, &str, String)> = Vec::new();
        for t in self.old_timed()? {
            there.push((t.column, t.pivots, "timeline", t.name));
        }
        for c in self.old_caches()?.into_iter().filter(|c| c.table.is_none()) {
            there.push((c.column, c.pivots, "slicer", c.name));
        }
        // The pivot tables and columns that get one, and the slicers asked
        // for with them, by the number of the sheet and the name.
        let mut taken: HashSet<(u32, String, String)> = HashSet::new();
        for (si, sheet) in wb.sheets.iter().enumerate() {
            for s in sheet.slicers.iter().filter(|s| s.table.is_none()) {
                for p in self.named_quietly(&s.pivot.0, si, old) {
                    let tab = tabs.get(p.sheet).copied().unwrap_or(0);
                    let column = s.column.trim().to_lowercase();
                    taken.insert((tab, p.name.trim().to_lowercase(), column));
                }
            }
        }
        let slicers = taken.clone();
        for (si, sheet) in wb.sheets.iter().enumerate() {
            for (i, t) in sheet.timelines.iter().enumerate() {
                let path = format!("/add/{}/timelines/{i}", esc(&sheet.name));
                let Some(found) = self.find_old(&t.pivot.0, si, old, &path) else {
                    continue;
                };
                let column = t.column.trim().to_lowercase();
                let mine: HashSet<(u32, String)> = (found.iter())
                    .map(|p| {
                        (
                            tabs.get(p.sheet).copied().unwrap_or(0),
                            p.name.trim().to_lowercase(),
                        )
                    })
                    .collect();
                // One more for the same pivot tables shares what the one
                // there remembers, as that of a copied sheet does.
                let same = there.iter().find(|(c, pivots, kind, _)| {
                    let theirs: HashSet<(u32, String)> = (pivots.iter())
                        .map(|(t, n)| (*t, n.trim().to_lowercase()))
                        .collect();
                    *kind == "timeline" && c.trim().to_lowercase() == column && theirs == mine
                });
                let together = same.map(|s| s.3.clone());
                // One timeline or slicer for a column of a pivot table.
                let mut clash = None;
                for p in &found {
                    let tab = tabs.get(p.sheet).copied().unwrap_or(0);
                    let key = (tab, p.name.trim().to_lowercase(), column.clone());
                    let had = there.iter().find(|(c, pivots, kind, name)| {
                        let shared = *kind == "timeline" && together.as_ref() == Some(name);
                        !shared
                            && c.trim().to_lowercase() == column
                            && pivots
                                .iter()
                                .any(|(t, n)| *t == tab && n.trim().to_lowercase() == key.1)
                    });
                    if let Some((_, _, kind, _)) = had {
                        clash = Some(format!(
                            "the pivot table \"{}\" has a {kind} for this column already",
                            p.name
                        ));
                    } else if slicers.contains(&key) {
                        clash = Some(format!(
                            "the pivot table \"{}\" gets a slicer for this column",
                            p.name
                        ));
                    } else if !taken.insert(key) {
                        clash = Some(format!(
                            "the pivot table \"{}\" gets another timeline for this column",
                            p.name
                        ));
                    }
                    if clash.is_some() {
                        break;
                    }
                }
                if let Some(message) = clash {
                    let hint = "a column of a pivot table has one slicer or one timeline";
                    self.err(&format!("{path}/column"), message, Some(hint.into()));
                    continue;
                }
                let level = t.level.unwrap_or(TimelineLevel::Months);
                let one = self.old_timeline(&found, &t.column, level, tabs, &path, looks)?;
                if let (Some((of, _)), Some(name)) = (&one, together) {
                    out.together.push(((0, of.clone()), name));
                }
                out.ready.extend(one.map(|o| ((si, i), o)));
            }
        }
        Ok(out)
    }

    /// The pivot tables of the workbook some names mean, as far as they
    /// are clear; what is not is said elsewhere.
    fn named_quietly<'o>(
        &self,
        names: &[String],
        si: usize,
        old: &'o [OldPivot],
    ) -> Vec<&'o OldPivot> {
        let lower = |s: &str| s.trim().to_lowercase();
        let mut out = Vec::new();
        for want in names.iter().take(self.limits.pivots) {
            let want = lower(want);
            let mut all: Vec<&OldPivot> = old.iter().filter(|p| lower(&p.name) == want).collect();
            if let (true, Some((on, name))) = (all.is_empty(), want.rsplit_once('!')) {
                let bare = on.strip_prefix('\'').and_then(|o| o.strip_suffix('\''));
                let on = bare.map_or_else(|| on.to_owned(), |o| o.replace("''", "'"));
                all = (old.iter())
                    .filter(|p| lower(&p.name) == name)
                    .filter(|p| lower(&self.book.sheets[p.sheet].name) == on)
                    .collect();
            }
            match all[..] {
                [one] => out.push(one),
                _ => out.extend(all.iter().find(|p| p.sheet == si)),
            }
        }
        out
    }

    fn old_timeline(
        &mut self,
        pivots: &[&OldPivot],
        column: &str,
        level: TimelineLevel,
        tabs: &[u32],
        path: &str,
        looks: &mut StyleBook,
    ) -> Result<Option<(SlicerOf, String)>, String> {
        let cache = pivots[0].cache.clone();
        let bad = |e: XmlError| format!("the part {cache} cannot be read: {e}");
        let mut text = opened(self.book.pkg.read_text(&cache)?).map_err(bad)?;
        let from_1904 = self.book.date1904;

        // ----- the field -----
        let (mut fields, mut odd, mut cubes) = (Vec::<Field>::new(), false, false);
        patch::map_elements(&text, &mut |at| {
            match at.name {
                "cacheField" => fields.push(Field {
                    name: crate::book::unescape_x(&attr(at.attrs, "name").unwrap_or_default()),
                    own: attr(at.attrs, "formula").is_some() || at.depth != 2,
                    ..Field::default()
                }),
                "discretePr" => {
                    if let Some(f) = fields.last_mut() {
                        f.own = true;
                    }
                }
                "sharedItems" if at.depth == 3 => {
                    if let Some(f) = fields.last_mut() {
                        let yes =
                            |k: &str| attr(at.attrs, k).is_some_and(|v| v == "1" || v == "true");
                        let no =
                            |k: &str| attr(at.attrs, k).is_some_and(|v| v == "0" || v == "false");
                        // Texts unless it says otherwise.
                        f.others =
                            !yes("containsDate") || !no("containsNonDate") || !no("containsString");
                        let day = |k: &str| attr(at.attrs, k).and_then(|v| parse_iso(&v));
                        f.least = day("minDate");
                        f.most = day("maxDate");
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
        let Some(field) = fields
            .iter()
            .position(|f| f.name.trim().to_lowercase() == want)
        else {
            let all: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
            let hint = crate::decode::suggest(column, &all);
            let message = format!(
                "the source of the pivot table \"{}\" has no column \"{column}\"",
                pivots[0].name
            );
            self.err(&format!("{path}/column"), message, hint);
            return Ok(None);
        };
        let f = fields.swap_remove(field);
        let label = f.name.clone();
        if f.own || cubes {
            let message = if cubes {
                format!(
                    "the pivot table \"{}\" sums up a data model or a cube",
                    pivots[0].name
                )
            } else {
                format!("\"{label}\" is made by the pivot table itself")
            };
            self.err(path, message, Some("insert this timeline in Excel".into()));
            return Ok(None);
        }

        // ----- its days -----
        let source = pivots[0].source.filter(|_| !odd);
        let cells = source.filter(|(_, r)| field < r.cols() as usize);
        let span = match cells {
            Some((sheet, range)) => {
                let (now, open) = self.labels_in(sheet, range, field as u32, looks)?;
                if open {
                    let message = format!(
                        "the column \"{label}\" holds formulas Heseb does not calculate, so its days are not known"
                    );
                    self.err(path, message, Some("insert this timeline in Excel".into()));
                    return Ok(None);
                }
                let mut span: Option<(f64, f64)> = None;
                for (content, date) in now {
                    match content {
                        Content::Blank => {}
                        Content::Number(n) if date => {
                            span = Some(span.map_or((n, n), |(a, b)| (a.min(n), b.max(n))));
                        }
                        _ => {
                            let message = format!(
                                "a timeline needs dates, and \"{label}\" holds something else as well"
                            );
                            self.err(&format!("{path}/column"), message, None);
                            return Ok(None);
                        }
                    }
                }
                span
            }
            None if f.others => {
                let message =
                    format!("the file does not say that \"{label}\" holds dates and nothing else");
                let hint = "insert this timeline in Excel";
                self.err(&format!("{path}/column"), message, Some(hint.into()));
                return Ok(None);
            }
            None => f.least.zip(f.most),
        };
        let Some((least, most)) = span else {
            let message = format!("\"{label}\" holds no dates");
            self.err(&format!("{path}/column"), message, None);
            return Ok(None);
        };
        let bounds = year_start(least.floor(), 0).zip(year_start(most.floor(), 1));
        let Some(bounds) = bounds else {
            let message = format!("the dates of \"{label}\" are out of reach");
            self.err(&format!("{path}/column"), message, None);
            return Ok(None);
        };

        // ----- what the pivot tables choose -----
        let mut chosen: Option<Chosen> = None;
        for p in pivots {
            let xml = self.book.pkg.read_text(&p.part)?;
            let here = choice(&xml, field as u32, from_1904)
                .map_err(|e| format!("the part {} cannot be read: {e}", p.part))?;
            if here == Chosen::Other {
                let message = format!(
                    "the pivot table \"{}\" filters \"{label}\" otherwise than by the days between two dates",
                    p.name
                );
                let hint = "a timeline chooses days between two dates; insert it in Excel";
                self.err(path, message, Some(hint.into()));
                return Ok(None);
            }
            if chosen.is_some_and(|c| c != here) {
                let message = format!(
                    "the pivot tables \"{}\" and \"{}\" filter \"{label}\" in different ways",
                    pivots[0].name, p.name
                );
                let hint = "give each a timeline of its own";
                self.err(&format!("{path}/pivot"), message, Some(hint.into()));
                return Ok(None);
            }
            chosen = Some(here);
        }
        let days = match chosen {
            Some(Chosen::Days(a, b)) => Some((a, b)),
            _ => None,
        };

        // ----- for Excel 2013 and later -----
        for p in pivots {
            let bad = |e: XmlError| format!("the part {} cannot be read: {e}", p.part);
            let xml = self.book.pkg.read_text(&p.part)?;
            let t = super::graft::tops(&xml).map_err(bad)?;
            let low = |k: &str| number(t.attrs, k).unwrap_or(0) < 6;
            let set: Vec<(&str, &str)> = (["updatedVersion", "createdVersion"].into_iter())
                .filter(|k| low(k))
                .map(|k| (k, "6"))
                .collect();
            if !set.is_empty() {
                let new = set_attributes(&xml, 0, "pivotTableDefinition", &set).map_err(bad)?;
                if let Some(new) = new {
                    self.book.pkg.write(&p.part, new.into_bytes());
                }
            }
        }
        {
            let t = super::graft::tops(&text).map_err(bad)?;
            let low = |k: &str| number(t.attrs, k).unwrap_or(0) < 6;
            let set: Vec<(&str, &str)> = (["createdVersion", "refreshedVersion"].into_iter())
                .filter(|k| low(k))
                .map(|k| (k, "6"))
                .collect();
            if !set.is_empty() {
                let new = set_attributes(&text, 0, "pivotCacheDefinition", &set).map_err(bad)?;
                if let Some(new) = new {
                    text = new;
                }
            }
        }
        let id = self.source_number(&cache, &mut text)?;
        self.book.pkg.write(&cache, text.into_bytes());
        let of = SlicerOf::Timeline {
            pivots: Vec::new(),
            old: Some((
                (pivots.iter())
                    .map(|p| (tabs.get(p.sheet).copied().unwrap_or(0), p.name.clone()))
                    .collect(),
                id,
            )),
            timed: PlanTimed {
                field,
                days,
                bounds,
                from_1904,
            },
            level,
        };
        Ok(Some((of, label)))
    }
}

/// What a pivot table chooses of a field: all, the whole days between two,
/// as a timeline does, or something else: labels it hides, one it shows as
/// a filter, or another filter of the field.
fn choice(xml: &str, field: u32, from_1904: bool) -> Result<Chosen, XmlError> {
    let mut fields = 0u32;
    let (mut other, mut between, mut mine, mut whole) = (false, false, false, false);
    let (mut from, mut to): (Option<f64>, Option<f64>) = (None, None);
    patch::map_elements(xml, &mut |at| {
        match (at.name, at.depth) {
            ("pivotField", 2) => fields += 1,
            ("item", 4) if fields == field + 1 => {
                other |= attr(at.attrs, "h").is_some_and(|v| v == "1" || v == "true");
            }
            ("pageField", 2) if number(at.attrs, "fld") == Some(field) => {
                other |= attr(at.attrs, "item").is_some();
            }
            ("filter", 2) => {
                mine = number(at.attrs, "fld") == Some(field);
                if mine {
                    if between {
                        other = true;
                    }
                    between = attr(at.attrs, "type").as_deref() == Some("dateBetween");
                    other |= !between;
                }
            }
            ("customFilters", _) if mine => {
                other |= !attr(at.attrs, "and").is_some_and(|v| v == "1" || v == "true");
            }
            ("pivotFilter", _) if mine => {
                whole = attr(at.attrs, "useWholeDay").is_some_and(|v| v == "1" || v == "true");
            }
            ("customFilter", _) if mine => {
                let val = attr(at.attrs, "val").and_then(|v| v.trim().parse::<f64>().ok());
                match (attr(at.attrs, "operator").as_deref(), val) {
                    (Some("greaterThanOrEqual"), Some(v)) if from.is_none() => from = Some(v),
                    (Some("lessThanOrEqual"), Some(v)) if to.is_none() => to = Some(v),
                    _ => other = true,
                }
            }
            _ => {}
        }
        Change::default()
    })?;
    if other {
        return Ok(Chosen::Other);
    }
    if !between {
        return Ok(Chosen::All);
    }
    // A timeline chooses whole days.
    if !whole {
        return Ok(Chosen::Other);
    }
    let (shift, lowest) = if from_1904 {
        (FROM_1904, FROM_1904)
    } else {
        (0.0, 61.0)
    };
    let day = |v: Option<f64>| {
        let d = (v? + shift).floor();
        (d.is_finite() && (lowest..2_958_466.0).contains(&d)).then_some(d as i64)
    };
    Ok(match (day(from), day(to)) {
        (Some(a), Some(b)) if a <= b => Chosen::Days(a, b),
        _ => Chosen::Other,
    })
}
