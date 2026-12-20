//! Pivot tables and slicers taken out of an existing workbook, and the
//! timelines that filtered nothing but these.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use super::add::Which;
use super::fill::replace;
use super::graft::{Graft, drawing_of, live, rels, tops};
use super::patch::{self, Change};
use super::pivots::{listed, number};
use super::shape::without_hollow;
use super::{Edit, Key, Work, esc};
use crate::decode::suggest;
use crate::xml::{XmlError, attr, attr_local, unescape};

/// What goes: the parts of pivot tables by their sheet, and slicers and
/// timelines.
#[derive(Default)]
struct Gone {
    pivots: BTreeMap<usize, BTreeSet<String>>,
    slicers: HashSet<Own>,
}

/// A slicer by its name in small letters, or a timeline (`true`).
type Own = (bool, String);

/// A slicer of a sheet, or a timeline.
struct Shown {
    sheet: usize,
    time: bool,
    name: String,
    cache: String,
}

/// A cache of slicers or of a timeline: its name and its part, and the pivot tables it
/// filters, as the sheet's number and the name.
struct Cache {
    name: String,
    part: String,
    pivots: Vec<(u32, String)>,
    /// The column it filters by.
    source: String,
}

impl Shown {
    fn key(&self) -> Own {
        (self.time, low(&self.name))
    }
}

fn low(s: &str) -> String {
    s.trim().to_lowercase()
}

impl Work<'_, '_> {
    /// Takes out the pivot tables and slicers the instructions name, with
    /// the cells the pivot tables fill. Gives these cells, which are emptied
    /// where nothing new goes into them.
    pub(super) fn unpivot(&mut self, edit: &Edit) -> Result<Vec<Key>, String> {
        let mut cleared = Vec::new();
        let wanted = |w: &Which| *w != Which::None;
        if !(edit.remove.values())
            .any(|r| wanted(&r.pivots) || wanted(&r.slicers) || wanted(&r.timelines))
        {
            return Ok(cleared);
        }
        let shown = self.slicers_shown()?;
        let mut gone = Gone::default();
        let mut names: BTreeSet<(usize, String)> = BTreeSet::new();
        for (name, ask) in &edit.remove {
            let path = format!("/remove/{}", esc(name));
            let Some(si) = self.sheet_named(name, &path) else {
                continue;
            };
            let part = self.book.sheets[si].part.clone();
            let pivots = listed(&mut self.book.pkg, &part, "/pivotTable")?;
            let all: Vec<&str> = pivots.iter().map(|p| p.1.as_str()).collect();
            let picked = self.named_things(&ask.pivots, &all, &format!("{path}/pivots"));
            let cells = self.pivots_on(si)?;
            for i in picked {
                names.insert((si, pivots[i].1.clone()));
                (gone.pivots.entry(si).or_default()).insert(pivots[i].0.clone());
                let (Some(sheet), Some(r)) = (self.sheets[si].as_ref(), cells.get(i)) else {
                    continue;
                };
                let filled = (sheet.rows_in(*r).iter())
                    .flat_map(|x| sheet.cells_in(x, r.c1, r.c2))
                    .filter(|c| c.formula.is_none() && super::grow::filled(c));
                cleared.extend(filled.map(|c| (si, c.row, c.col)));
            }
            for (time, which, key) in [
                (false, &ask.slicers, "slicers"),
                (true, &ask.timelines, "timelines"),
            ] {
                let mine: Vec<&str> = (shown.iter())
                    .filter(|s| s.sheet == si && s.time == time)
                    .map(|s| s.name.as_str())
                    .collect();
                let picked = self.named_things(which, &mine, &format!("{path}/{key}"));
                gone.slicers
                    .extend(picked.into_iter().map(|i| (time, low(mine[i]))));
            }
        }
        if !self.problems.is_empty() {
            return Ok(cleared);
        }
        // Slicers that filtered nothing but what goes.
        let tabs = self.tabs()?;
        let lost: HashSet<(u32, String)> = (names.iter())
            .map(|(si, n)| (tabs.get(*si).copied().unwrap_or(0), n.clone()))
            .collect();
        let caches = self.slicer_caches()?;
        for c in &caches {
            let left = c.pivots.iter().any(|p| !lost.contains(p));
            if c.pivots.is_empty() || left {
                continue;
            }
            for s in shown.iter().filter(|s| s.cache == c.name) {
                if gone.slicers.insert(s.key()) {
                    let kind = if s.time { "timeline" } else { "slicer" };
                    let message = format!(
                        "the {kind} \"{}\" goes with the pivot table it filtered",
                        s.name
                    );
                    self.warn("/remove", message, None);
                }
            }
        }
        if gone.pivots.is_empty() && gone.slicers.is_empty() {
            return Ok(cleared);
        }
        // Excel lets the days a timeline chose go with it.
        let mut untimed: Vec<(String, String)> = Vec::new();
        for c in caches.iter().filter(|c| c.part.contains("/timelineCache")) {
            let mut mine = shown.iter().filter(|s| s.cache == c.name).peekable();
            if mine.peek().is_none() || !mine.all(|s| gone.slicers.contains(&s.key())) {
                continue;
            }
            for (tab, name) in c.pivots.iter().filter(|p| !lost.contains(*p)) {
                if let Some(si) = tabs.iter().position(|t| t == tab) {
                    if let Some(cache) = self.untime(si, name, &c.source)? {
                        untimed.push((cache, name.clone()));
                    }
                }
            }
        }
        let mut graft = Graft::new(self, None)?;
        graft.take_pivots(&gone, &lost, &shown, &caches)?;
        graft.finish()?;
        self.refill(&untimed)?;
        for si in 0..self.book.sheets.len() {
            let changed = gone.pivots.contains_key(&si)
                || (shown.iter()).any(|s| s.sheet == si && gone.slicers.contains(&s.key()));
            if let Some(n) = self.sheets[si].as_ref().map(|s| s.cells.len())
                && changed
            {
                self.sheets[si] = Some(self.book.sheet_again(si, n)?);
            }
        }
        Ok(cleared)
    }

    /// Takes out of a pivot table the days a timeline that goes chose, as
    /// Excel does, and asks Excel to fill it again.
    fn untime(&mut self, si: usize, name: &str, source: &str) -> Result<Option<String>, String> {
        let sheet = self.book.sheets[si].part.clone();
        let found = listed(&mut self.book.pkg, &sheet, "/pivotTable")?;
        let Some((part, ..)) = found.into_iter().find(|p| p.1 == name) else {
            return Ok(None);
        };
        let Some(cache) = rels(&mut self.book.pkg, &part)?
            .into_iter()
            .find(|r| !r.external && r.kind.ends_with("/pivotCacheDefinition"))
            .map(|r| r.target)
        else {
            return Ok(None);
        };
        fn bad(part: &str) -> impl Fn(XmlError) -> String + '_ {
            move |e| format!("the part {part} cannot be read: {e}")
        }
        let text = self.book.pkg.read_text(&cache)?;
        let mut fields = Vec::new();
        patch::map_elements(&text, &mut |at| {
            if at.name == "cacheField" && at.depth == 2 {
                let name = attr(at.attrs, "name").unwrap_or_default();
                fields.push(crate::book::unescape_x(&name));
            }
            Change::default()
        })
        .map_err(bad(&cache))?;
        let Some(field) = fields.iter().position(|f| f == source) else {
            return Ok(None);
        };
        let table = self.book.pkg.read_text(&part)?;
        let (mut cut, mut left) = (0, 0);
        let new = patch::map_elements(&table, &mut |at| {
            // Those of the table, not those inside one.
            if at.name != "filter" || at.depth != 2 {
                return Change::default();
            }
            let date = attr(at.attrs, "type").is_some_and(|t| t.starts_with("date"));
            if date && number(at.attrs, "fld") == Some(field as u32) {
                cut += 1;
                Change::gone()
            } else {
                left += 1;
                Change::default()
            }
        })
        .map_err(bad(&part))?;
        let Some(table) = new.filter(|_| cut > 0) else {
            return Ok(None);
        };
        let table = match left {
            0 => without_hollow(table, &["filters"]).map_err(bad(&part))?,
            n => patch::set_attributes(&table, 1, "filters", &[("count", &n.to_string())])
                .ok()
                .flatten()
                .unwrap_or(table),
        };
        self.book.pkg.write(&part, table.into_bytes());
        let set = [("refreshOnLoad", "1")];
        if let Some(new) = patch::set_attributes(&text, 0, "pivotCacheDefinition", &set)
            .ok()
            .flatten()
        {
            self.book.pkg.write(&cache, new.into_bytes());
        }
        Ok(Some(cache))
    }

    /// Lets Excel fill the pivot tables anew that lost the days of their
    /// timelines, and says which. It does so when it opens the file only if
    /// no slicer or timeline knows their source by its number any more.
    fn refill(&mut self, untimed: &[(String, String)]) -> Result<(), String> {
        if untimed.is_empty() {
            return Ok(());
        }
        const NUMBERED: &str = "{725AE2AE-9491-48be-B2B4-4EB974FC3084}";
        let book = self.book.workbook_part.clone();
        let mut used: HashSet<u32> = HashSet::new();
        for r in rels(&mut self.book.pkg, &book)? {
            let kind = r.kind.ends_with("/slicerCache") || r.kind.ends_with("/timelineCache");
            if r.external || !kind || !self.book.pkg.has(&r.target) {
                continue;
            }
            let text = self.book.pkg.read_text(&r.target)?;
            patch::map_elements(&text, &mut |at| {
                used.extend(number(at.attrs, "pivotCacheId"));
                Change::default()
            })
            .map_err(|e| format!("the part {} cannot be read: {e}", r.target))?;
        }
        for (cache, name) in untimed {
            let bad = |e: XmlError| format!("the part {cache} cannot be read: {e}");
            let text = self.book.pkg.read_text(cache)?;
            let mut own = None;
            patch::map_elements(&text, &mut |at| {
                own = own.or(number(at.attrs, "pivotCacheId").filter(|_| at.depth > 0));
                Change::default()
            })
            .map_err(bad)?;
            let free = own.is_none_or(|id| !used.contains(&id));
            if free {
                let left = patch::remove_elements(&text, &mut |n, attrs| {
                    n == "ext" && attr(attrs, "uri").is_some_and(|u| u == NUMBERED)
                })
                .map_err(bad)?;
                if let Some(left) = left {
                    let left = without_hollow(left, &["extLst"]).map_err(bad)?;
                    self.book.pkg.write(cache, left.into_bytes());
                }
            }
            let message = if free {
                format!(
                    "the pivot table \"{name}\" loses the days its timeline chose; Excel fills it anew when it opens the file, and other programs show the numbers of those days"
                )
            } else {
                format!(
                    "the pivot table \"{name}\" loses the days its timeline chose; its cells keep the numbers of those days until it is refreshed in Excel, as a slicer or a timeline still filters its source"
                )
            };
            self.warn("/remove", message, None);
        }
        Ok(())
    }

    /// Those of some things that are named.
    fn named_things(&mut self, which: &Which, all: &[&str], path: &str) -> Vec<usize> {
        let Which::These(list) = which else {
            return match which {
                Which::All => (0..all.len()).collect(),
                _ => Vec::new(),
            };
        };
        let mut out = Vec::new();
        for (i, want) in list.iter().enumerate() {
            match all.iter().position(|n| low(n) == low(want)) {
                Some(at) => out.push(at),
                None => {
                    let hint = suggest(want, all).or_else(|| {
                        let list = crate::build::ellipsis(&all.join(", "), 300);
                        (!all.is_empty()).then(|| format!("there are {list}"))
                    });
                    let message = format!("nothing of this kind is called \"{want}\" on the sheet");
                    self.err(&format!("{path}/{i}"), message, hint);
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    fn slicers_shown(&mut self) -> Result<Vec<Shown>, String> {
        let mut out = Vec::new();
        for sheet in 0..self.book.sheets.len() {
            let part = self.book.sheets[sheet].part.clone();
            for r in rels(&mut self.book.pkg, &part)? {
                let time = r.kind.ends_with("/timeline");
                if r.external
                    || !(time || r.kind.ends_with("/slicer"))
                    || !self.book.pkg.has(&r.target)
                {
                    continue;
                }
                let text = self.book.pkg.read_text(&r.target)?;
                patch::map_elements(&text, &mut |at| {
                    if at.name == if time { "timeline" } else { "slicer" } {
                        let get = |k: &str| attr(at.attrs, k).unwrap_or_default().into_owned();
                        out.push(Shown {
                            sheet,
                            time,
                            name: get("name"),
                            cache: get("cache"),
                        });
                    }
                    Change::default()
                })
                .map_err(|e| format!("the part {} cannot be read: {e}", r.target))?;
            }
        }
        Ok(out)
    }

    fn slicer_caches(&mut self) -> Result<Vec<Cache>, String> {
        let book = self.book.workbook_part.clone();
        let mut out = Vec::new();
        for r in rels(&mut self.book.pkg, &book)? {
            let wanted = ["/slicerCache", "/timelineCache"];
            if r.external
                || !wanted.iter().any(|k| r.kind.ends_with(k))
                || !self.book.pkg.has(&r.target)
            {
                continue;
            }
            let text = self.book.pkg.read_text(&r.target)?;
            let mut one = Cache {
                name: String::new(),
                part: r.target.clone(),
                pivots: Vec::new(),
                source: String::new(),
            };
            patch::map_elements(&text, &mut |at| {
                let name = attr(at.attrs, "name").unwrap_or_default().into_owned();
                if at.depth == 0 {
                    one.name = name;
                    let source = attr(at.attrs, "sourceName").unwrap_or_default();
                    one.source = crate::book::unescape_x(&source);
                } else if at.name == "pivotTable" {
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
}

impl Graft<'_, '_, '_, '_> {
    fn take_pivots(
        &mut self,
        gone: &Gone,
        lost: &HashSet<(u32, String)>,
        shown: &[Shown],
        caches: &[Cache],
    ) -> Result<(), String> {
        self.before = Some(live(&mut self.w.book.pkg)?);
        let sheets: BTreeSet<usize> = (shown.iter())
            .filter(|s| gone.slicers.contains(&s.key()))
            .map(|s| s.sheet)
            .collect();
        for si in sheets {
            self.take_slicers(si, &gone.slicers)?;
        }
        for (si, parts) in &gone.pivots {
            let sheet = self.w.book.sheets[*si].part.clone();
            self.unrelate(&sheet, &|r| {
                r.kind.ends_with("/pivotTable") && parts.contains(&r.target)
            })?;
        }

        // ----- what nothing uses any more -----
        let mut used: HashSet<String> = HashSet::new();
        for si in 0..self.w.book.sheets.len() {
            let part = self.w.book.sheets[si].part.clone();
            for r in rels(&mut self.w.book.pkg, &part)? {
                if r.kind.ends_with("/pivotTable") && !r.external {
                    let all = rels(&mut self.w.book.pkg, &r.target)?;
                    used.extend(all.into_iter().map(|r| r.target.to_lowercase()));
                }
            }
        }
        let mut dead: HashSet<&str> = HashSet::new();
        for c in caches {
            let mut mine = shown.iter().filter(|s| s.cache == c.name);
            if mine.any(|s| !gone.slicers.contains(&s.key())) {
                // It goes on without the pivot tables that went.
                if c.pivots.iter().any(|p| lost.contains(p)) {
                    let text = self.w.book.pkg.read_text(&c.part)?;
                    let new = patch::map_elements(&text, &mut |at| {
                        let name = attr(at.attrs, "name").unwrap_or_default().into_owned();
                        let key = (number(at.attrs, "tabId").unwrap_or(0), name);
                        match at.name == "pivotTable" && lost.contains(&key) {
                            true => Change::gone(),
                            false => Change::default(),
                        }
                    });
                    let new =
                        new.map_err(|e| format!("the part {} cannot be read: {e}", c.part))?;
                    if let Some(new) = new {
                        self.w.book.pkg.write(&c.part, new.into_bytes());
                    }
                }
            } else {
                dead.insert(&c.part);
            }
        }
        let home = self.w.book.workbook_part.clone();
        let mut ids: HashSet<String> = HashSet::new();
        for r in rels(&mut self.w.book.pkg, &home)? {
            let cache = r.kind.ends_with("/pivotCacheDefinition")
                && !used.contains(&r.target.to_lowercase())
                && !gone.pivots.is_empty();
            if !r.external && (cache || dead.contains(&*r.target)) {
                ids.insert(r.id);
            }
        }
        if ids.is_empty() {
            return Ok(());
        }
        let names: HashSet<&str> = (caches.iter())
            .filter(|c| dead.contains(&*c.part))
            .map(|c| c.name.as_str())
            .collect();
        let bad = |e: XmlError| format!("the part {home} cannot be read: {e}");
        let text = self.w.book.pkg.read_text(&home)?;
        let new = patch::map_elements(&text, &mut |at| {
            let cut = match at.name {
                "pivotCache" | "slicerCache" | "timelineCacheRef" => {
                    attr_local(at.attrs, "id").is_some_and(|id| ids.contains(&*id))
                }
                "definedName" => {
                    let name = attr(at.attrs, "name").unwrap_or_default();
                    names.contains(&*name)
                }
                _ => false,
            };
            if cut {
                Change::gone()
            } else {
                Change::default()
            }
        });
        let text = new.map_err(bad)?.unwrap_or(text);
        let lists = [
            "pivotCaches",
            "slicerCaches",
            "timelineCacheRefs",
            "definedNames",
            "ext",
            "extLst",
        ];
        let text = without_hollow(text, &lists).map_err(bad)?;
        self.w.book.pkg.write(&home, text.into_bytes());
        self.unrelate(&home, &|r| ids.contains(&r.id))
    }

    /// Takes slicers and timelines out of a sheet, and their places above its cells.
    fn take_slicers(&mut self, si: usize, gone: &HashSet<Own>) -> Result<(), String> {
        let sheet = self.w.book.sheets[si].part.clone();
        let pkg = &mut self.w.book.pkg;
        let mut ids: HashSet<String> = HashSet::new();
        for r in rels(pkg, &sheet)? {
            let time = r.kind.ends_with("/timeline");
            if r.external || !(time || r.kind.ends_with("/slicer")) || !pkg.has(&r.target) {
                continue;
            }
            let bad = |e: XmlError| format!("the part {} cannot be read: {e}", r.target);
            let text = pkg.read_text(&r.target)?;
            let mut left = false;
            let new = patch::map_elements(&text, &mut |at| {
                if at.name != if time { "timeline" } else { "slicer" } {
                    return Change::default();
                }
                if gone.contains(&(time, low(&attr(at.attrs, "name").unwrap_or_default()))) {
                    return Change::gone();
                }
                left = true;
                Change::default()
            });
            let new = new.map_err(bad)?;
            if !left {
                ids.insert(r.id);
            } else if let Some(new) = new {
                pkg.write(&r.target, new.into_bytes());
            }
        }
        if let Some(part) = drawing_of(pkg, &sheet)? {
            let bad = |e: XmlError| format!("the part {part} cannot be read: {e}");
            let text = pkg.read_text(&part)?;
            let t = tops(&text).map_err(bad)?;
            let mut cuts = Vec::new();
            let mut left = 0;
            for one in &t.all {
                let mut hit = false;
                patch::map_elements(&text[one.all.clone()], &mut |at| {
                    let name = attr(at.attrs, "name").unwrap_or_default();
                    let time = at.name == "timeslicer";
                    hit |= (time || at.name == "slicer") && gone.contains(&(time, low(&name)));
                    Change::default()
                })
                .map_err(bad)?;
                if hit {
                    cuts.push((one.all.clone(), String::new()));
                } else {
                    left += 1;
                }
            }
            if !cuts.is_empty() {
                let out = replace(&text, 0..text.len(), &cuts);
                pkg.write(&part, out.into_bytes());
                if left == 0 {
                    let all = rels(pkg, &sheet)?.into_iter();
                    ids.extend(all.filter(|r| r.kind.ends_with("/drawing")).map(|r| r.id));
                }
            }
        }
        if ids.is_empty() {
            return Ok(());
        }
        let bad = |e: XmlError| format!("the part {sheet} cannot be read: {e}");
        let text = pkg.read_text(&sheet)?;
        let new = patch::map_elements(&text, &mut |at| {
            if at.name == "sheetData" {
                return Change::skip();
            }
            let mut all = crate::xml::Attrs::new(at.attrs).flatten();
            let hit = matches!(at.name, "slicer" | "timelineRef" | "drawing")
                && all.any(|a| a.name.ends_with(":id") && ids.contains(&*unescape(a.raw)));
            if hit {
                Change::gone()
            } else {
                Change::default()
            }
        });
        let text = new.map_err(bad)?.unwrap_or(text);
        let text =
            without_hollow(text, &["slicerList", "timelineRefs", "ext", "extLst"]).map_err(bad)?;
        pkg.write(&sheet, text.into_bytes());
        self.unrelate(&sheet, &|r| ids.contains(&r.id))
    }
}
