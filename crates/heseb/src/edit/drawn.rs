//! What charts and shapes of an existing workbook keep of its cells.

use std::collections::{BTreeSet, HashMap, HashSet};

use super::Work;
use super::patch::set_attributes;
use super::styles::StyleBook;
use crate::book::{BookPivot, SheetIndex};
use crate::caches::{Caches, Cells, Shown};
use crate::formula::Value;
use crate::xml::{Reader, Token, attr, local};

/// What charts of the kinds of 2016 are written in.
const NEWER: &str = "http://schemas.microsoft.com/office/drawing/2014/chartex";

/// The cells of the workbook as it is written.
struct Now<'w, 'a, 'l> {
    work: &'w mut Work<'a, 'l>,
    looks: &'w mut StyleBook,
    /// The sheets that have been written, read again.
    again: HashMap<usize, SheetIndex>,
    /// The columns that are hidden, by sheet.
    hidden: HashMap<usize, HashSet<u32>>,
    changed: &'w HashSet<usize>,
    touched: &'w dyn Fn(usize, u32, u32) -> bool,
    /// The cells a name works out.
    worked: &'w dyn Fn(&str, Option<usize>) -> Option<String>,
}

impl Now<'_, '_, '_> {
    fn ready(&mut self, sheet: usize) -> Result<(), String> {
        if !self.changed.contains(&sheet) || self.again.contains_key(&sheet) {
            return Ok(());
        }
        let cells = self.work.sheets[sheet]
            .as_ref()
            .map_or(0, |s| s.cells.len());
        let now = self.work.book.sheet_again(sheet, cells)?;
        self.again.insert(sheet, now);
        Ok(())
    }

    fn at(&self, sheet: usize) -> Option<&SheetIndex> {
        let now = self.again.get(&sheet);
        now.or_else(|| self.work.sheets.get(sheet)?.as_ref())
    }
}

impl Cells for Now<'_, '_, '_> {
    fn sheet(&mut self, name: &str) -> Option<usize> {
        let si = self.work.book.sheet_by_name(name)?;
        self.work.sheets[si].as_ref().map(|_| si)
    }

    fn name(&mut self, name: &str, sheet: Option<usize>) -> Option<String> {
        let name = name.to_lowercase();
        let all = self.work.book.names.iter();
        let hits: Vec<_> = all.filter(|n| n.name.to_lowercase() == name).collect();
        let own = hits.iter().find(|n| n.scope.is_some() && n.scope == sheet);
        let pick = own.or_else(|| hits.iter().find(|n| n.scope.is_none()))?;
        // Behind a function stands a formula that works the cells out.
        match pick.refers.contains('(') && !pick.refers.starts_with('(') {
            true => (self.worked)(&name, sheet),
            false => Some(pick.refers.clone()),
        }
    }

    fn cell(&mut self, sheet: usize, row: u32, col: u32) -> Result<Shown, String> {
        self.ready(sheet)?;
        let touched = (self.touched)(sheet, row, col);
        let mut out = Shown {
            value: Some(Value::Empty),
            code: Some("General".into()),
            touched,
        };
        let Some(index) = self.at(sheet) else {
            return Ok(out);
        };
        let Some(c) = index.cell(row, col) else {
            return Ok(out);
        };
        let (style, left) = (c.style, c.formula.is_some() && c.value.is_none());
        out.value = (!left).then(|| self.work.cached(index, c));
        let look = self.looks.shown(&mut self.work.book, style)?;
        out.code = look.sure.then_some(look.code);
        Ok(out)
    }

    fn row_hidden(&mut self, sheet: usize, row: u32) -> Result<bool, String> {
        self.ready(sheet)?;
        Ok(self.at(sheet).is_some_and(|s| {
            let i = s.rows.binary_search_by_key(&row, |r| r.row);
            i.is_ok_and(|i| s.rows[i].hidden)
        }))
    }

    fn col_hidden(&mut self, sheet: usize, col: u32) -> Result<bool, String> {
        self.ready(sheet)?;
        if !self.hidden.contains_key(&sheet) {
            let cols = self.at(sheet).map(hidden_columns).unwrap_or_default();
            self.hidden.insert(sheet, cols);
        }
        Ok(self.hidden[&sheet].contains(&col))
    }
}

/// The columns of a sheet that are not seen.
fn hidden_columns(sheet: &SheetIndex) -> HashSet<u32> {
    let mut out = HashSet::new();
    let mut r = Reader::new(&sheet.text);
    while let Ok(Some((t, _))) = r.next_token() {
        let Token::Start { name, attrs, .. } = t else {
            continue;
        };
        match local(name) {
            "sheetData" => break,
            "col" => {
                let says = attr(attrs, "hidden");
                if !says.is_some_and(|v| matches!(v.trim(), "1" | "true")) {
                    continue;
                }
                let num = |n: &str| attr(attrs, n).and_then(|v| v.trim().parse::<u32>().ok());
                if let (Some(min @ 1..), Some(max)) = (num("min"), num("max")) {
                    out.extend(min - 1..max.min(crate::addr::MAX_COLS));
                }
            }
            _ => {}
        }
    }
    out
}

impl Work<'_, '_> {
    /// The codes of the formats some cells have now, where they are the same in
    /// every language.
    pub(super) fn formats_of(
        &mut self,
        cells: &[(usize, u32, u32)],
        changed: &HashSet<usize>,
        looks: &mut StyleBook,
    ) -> Result<Vec<Option<String>>, String> {
        let mut now = Now {
            work: self,
            looks,
            again: HashMap::new(),
            hidden: HashMap::new(),
            changed,
            touched: &|_, _, _| true,
            worked: &|_, _| None,
        };
        let cells = cells.iter();
        cells.map(|c| Ok(now.cell(c.0, c.1, c.2)?.code)).collect()
    }

    /// What some cells show now.
    pub(super) fn shown_at(
        &mut self,
        cells: &[(usize, u32, u32)],
        changed: &HashSet<usize>,
        looks: &mut StyleBook,
    ) -> Result<Vec<Shown>, String> {
        let mut now = Now {
            work: self,
            looks,
            again: HashMap::new(),
            hidden: HashMap::new(),
            changed,
            touched: &|_, _, _| true,
            worked: &|_, _| None,
        };
        let cells = cells.iter();
        cells.map(|c| now.cell(c.0, c.1, c.2)).collect()
    }

    /// Writes into new charts what their cells say.
    pub(super) fn copy_into(
        &mut self,
        charts: &[String],
        changed: &HashSet<usize>,
        looks: &mut StyleBook,
    ) -> Result<(), String> {
        let locale = self.fmt.locale;
        let from_1904 = self.book.date1904;
        let mut texts = Vec::new();
        for part in charts {
            texts.push((part, self.book.pkg.read_text(part)?));
        }
        let mut now = Now {
            work: self,
            looks,
            again: HashMap::new(),
            hidden: HashMap::new(),
            changed,
            touched: &|_, _, _| true,
            worked: &|_, _| None,
        };
        let mut caches = Caches::new(&mut now, &locale, true);
        caches.from_1904 = from_1904;
        let mut new = Vec::new();
        for (part, text) in texts {
            new.extend(caches.chart(&text, part)?.map(|t| (part, t)));
        }
        for (part, text) in new {
            self.book.pkg.write(part, text.into_bytes());
        }
        Ok(())
    }

    /// Has Excel fill pivot tables anew, and says so.
    pub(super) fn fill_anew(&mut self, pivots: &[BookPivot]) -> Result<(), String> {
        let mut caches: BTreeSet<&str> = BTreeSet::new();
        for p in pivots.iter().filter(|p| !p.on_opening) {
            if caches.insert(&p.cache) {
                let text = self.book.pkg.read_text(&p.cache)?;
                let set = [("refreshOnLoad", "1")];
                let new = set_attributes(&text, 0, "pivotCacheDefinition", &set)
                    .map_err(|e| format!("the part {} cannot be read: {e}", p.cache))?;
                if let Some(new) = new {
                    self.book.pkg.write(&p.cache, new.into_bytes());
                }
            }
        }
        if !pivots.is_empty() {
            let shown = pivots.iter().take(8);
            let shown = shown.map(|p| self.place((p.sheet, p.place.r1, p.place.c1)));
            let shown: Vec<String> = shown.collect();
            let more = match pivots.len() {
                n @ 9.. => format!(" and {} more", n - 8),
                _ => String::new(),
            };
            self.warn(
                "",
                format!(
                    "{} pivot table(s) count cells that have changed; Excel fills them anew when it opens the file: {}{more}",
                    pivots.len(),
                    shown.join(", ")
                ),
                Some("programs that do not calculate show the old numbers".into()),
            );
        }
        Ok(())
    }

    /// Writes what charts and shapes keep of cells anew, where the cells say
    /// something else now. `changed` are the sheets that were written,
    /// `worked` says which cells a name works out.
    pub(super) fn draw(
        &mut self,
        changed: &HashSet<usize>,
        touched: &dyn Fn(usize, u32, u32) -> bool,
        worked: &dyn Fn(&str, Option<usize>) -> Option<String>,
        looks: &mut StyleBook,
    ) -> Result<(), String> {
        let mut parts: Vec<String> = Vec::new();
        for name in self.typed_parts()? {
            if !name.contains("pivotcache") {
                parts.push(name);
            }
        }
        parts.sort_unstable();
        let locale = self.fmt.locale;
        let from_1904 = self.book.date1904;
        let mut new: Vec<(String, String)> = Vec::new();
        let mut texts: Vec<(String, String)> = Vec::new();
        for name in parts {
            let all = self.book.pkg.names();
            let found = all.filter(|n| crate::formula::value::same_name(n, &name));
            let Some(part) = found.map(str::to_owned).next() else {
                continue;
            };
            let text = self.book.pkg.read_text(&part)?;
            if text.contains(NEWER) || text.contains("Ref>") || text.contains("textlink=") {
                texts.push((part, text));
            }
        }
        let mut now = Now {
            work: self,
            looks,
            again: HashMap::new(),
            hidden: HashMap::new(),
            changed,
            touched,
            worked,
        };
        let mut caches = Caches::new(&mut now, &locale, false);
        caches.from_1904 = from_1904;
        for (part, text) in texts {
            if text.contains(NEWER) && !text.contains("textlink=") {
                new.extend(caches.newer(&text, &part)?.map(|t| (part, t)));
                continue;
            }
            let out = match caches.chart(&text, &part)? {
                Some(t) => Some(caches.drawing(&t, &part)?.unwrap_or(t)),
                None => caches.drawing(&text, &part)?,
            };
            new.extend(out.map(|t| (part, t)));
        }
        for (part, text) in new {
            self.book.pkg.write(&part, text.into_bytes());
        }
        Ok(())
    }
}
