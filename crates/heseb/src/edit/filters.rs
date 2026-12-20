//! Filters with conditions on the sheets and tables of an existing workbook.
//!
//! Which rows are shown depends on what the cells hold once everything else
//! is done, so the filters come after that. Each is tried out in a small
//! new workbook with only its cells, which says what is hidden and how the
//! filter is written. Then formulas that count what is seen are calculated
//! again.

use std::collections::{BTreeMap, HashSet};

use super::graft::{MAIN, tops, with};
use super::looks::{hidden_rows, spliced};
use super::styles::StyleBook;
use super::{Edit, Key, Work, esc};
use crate::addr::Range;
use crate::build::{FilterRule, FilterValue, HostCell, HostSheet};
use crate::date::FROM_1904;
use crate::decode::{Cx, suggest};
use crate::files::Files;
use crate::formula::Value;
use crate::model::{Filter, FilterColumn, FilterSpec, Sheet, TableFilter, Workbook};
use crate::numfmt;
use crate::package::{Package, PackageLimits};
use crate::xml::XmlError;

/// The most filters set at a time.
const MAX_FILTERS: usize = 1000;

type Columns = BTreeMap<String, FilterColumn>;

/// What is asked of the filters.
#[derive(Default)]
pub(super) struct Asked {
    /// The ranges of sheets with their conditions, by the name of the sheet.
    sheets: BTreeMap<String, Filter>,
    /// Those of tables that were there, by name.
    tables: BTreeMap<String, TableFilter>,
    /// Those of tables that are laid over cells: the sheet, the number in
    /// the instructions and the cells.
    over: Vec<(String, usize, String, Columns)>,
    /// The rows that filters of sheets hid which are gone.
    pub(super) opened: Vec<(usize, Range)>,
}

impl Asked {
    pub(super) fn of(edit: &Edit) -> Self {
        let mut out = Self::default();
        for (name, l) in &edit.layout {
            if let Some(FilterSpec(f)) = l.filter.as_ref().and_then(|f| f.0.as_ref())
                && !f.columns.is_empty()
            {
                out.sheets.insert(name.clone(), f.clone());
            }
            for (i, t) in l.tables.iter().enumerate() {
                if let TableFilter::Columns(c) = &t.filter
                    && !c.is_empty()
                {
                    out.over.push((name.clone(), i, t.range.clone(), c.clone()));
                }
            }
        }
        for (name, t) in &edit.tables {
            if let Some(f) = &t.filter {
                out.tables.insert(name.clone(), f.clone());
            }
        }
        out
    }

    pub(super) fn is_empty(&self) -> bool {
        self.sheets.is_empty()
            && self.tables.is_empty()
            && self.over.is_empty()
            && self.opened.is_empty()
    }
}

/// A filter to set: on a sheet, or on a table of it.
struct Job {
    sheet: usize,
    table: Option<usize>,
    range: Range,
    columns: Columns,
    /// Where the instructions say it.
    path: String,
    /// Whether the conditions stand there under "columns".
    named: bool,
}

/// What became of one.
struct Tried {
    hidden: Vec<u32>,
    xml: String,
}

impl Work<'_, '_> {
    /// Sets the filters, and hides and shows rows. Gives the formulas that
    /// may say something else now, and the sheets with such rows.
    pub(super) fn filter_rows(
        &mut self,
        asked: &Asked,
        lang: &Edit,
        looks: &mut StyleBook,
    ) -> Result<(HashSet<Key>, HashSet<usize>), String> {
        let mut none = (HashSet::new(), HashSet::new());
        // Rows that are shown again unless a filter hides them: `true` for
        // hidden ones.
        let mut rows: BTreeMap<usize, BTreeMap<u32, bool>> = BTreeMap::new();
        for (si, r) in &asked.opened {
            self.show(&mut rows, *si, *r);
        }
        let jobs = self.jobs(asked, &mut rows)?;
        if !self.problems.is_empty() {
            return Ok(none);
        }
        let tried = self.try_filters(&jobs, lang, looks)?;
        if !self.problems.is_empty() {
            return Ok(none);
        }
        for (job, tried) in jobs.iter().zip(&tried) {
            let rows = rows.entry(job.sheet).or_default();
            rows.extend(tried.hidden.iter().map(|r| (*r, true)));
            match job.table {
                Some(t) => self.table_filter(t, Some(&tried.xml))?,
                None => {
                    let part = self.book.sheets[job.sheet].part.clone();
                    let text = self.book.pkg.read_text(&part)?;
                    let new = super::layout::whole(&text, "autoFilter", Some(&tried.xml));
                    let new = new.map_err(|e| {
                        let name = &self.book.sheets[job.sheet].name;
                        format!("the sheet \"{name}\" cannot be changed: {e}")
                    })?;
                    self.again(job.sheet, new)?;
                }
            }
        }
        for (si, rows) in rows {
            let Some(sheet) = &self.sheets[si] else {
                continue;
            };
            let turned: Vec<(u32, bool)> = (rows.into_iter())
                .filter(|(r, hide)| {
                    let i = sheet.rows.binary_search_by_key(r, |x| x.row);
                    i.is_ok_and(|i| sheet.rows[i].hidden) != *hide
                })
                .collect();
            if turned.is_empty() {
                continue;
            }
            let text = spliced(&sheet.text, &hidden_rows(sheet, &turned));
            self.again(si, text)?;
            none.1.insert(si);
        }
        none.0 = self.formulas_with(&["SUBTOTAL", "AGGREGATE"], false);
        Ok(none)
    }

    /// Takes rows for shown.
    fn show(&self, rows: &mut BTreeMap<usize, BTreeMap<u32, bool>>, si: usize, r: Range) {
        let Some(sheet) = &self.sheets[si] else {
            return;
        };
        let hidden = sheet.rows_in(r).iter().filter(|x| x.hidden);
        let rows = rows.entry(si).or_default();
        rows.extend(hidden.map(|x| (x.row, false)));
    }

    /// The filters that are asked for, where they are. Those without
    /// conditions are set at once.
    fn jobs(
        &mut self,
        asked: &Asked,
        rows: &mut BTreeMap<usize, BTreeMap<u32, bool>>,
    ) -> Result<Vec<Job>, String> {
        let mut jobs: Vec<Job> = Vec::new();
        for (name, f) in &asked.sheets {
            let path = format!("/layout/{}", esc(name));
            let (Some(sheet), Some(range)) =
                (self.sheet_named(name, &path), Range::parse(f.range.trim()))
            else {
                continue;
            };
            jobs.push(Job {
                sheet,
                table: None,
                range,
                columns: f.columns.clone(),
                path: format!("{path}/filter"),
                named: true,
            });
        }
        let data = |t: &crate::book::BookTable| Range {
            r2: t.range.r2 - u32::from(t.totals),
            ..t.range
        };
        for (name, i, range, columns) in &asked.over {
            let path = format!("/layout/{}", esc(name));
            let Some(sheet) = self.sheet_named(name, &path) else {
                continue;
            };
            let range = Range::parse(range.trim());
            let mut all = self.book.tables.iter();
            let table = all.position(|t| t.sheet == sheet && Some(t.range) == range);
            let table = table.ok_or("a table that was laid over cells is not there")?;
            jobs.push(Job {
                sheet,
                table: Some(table),
                range: data(&self.book.tables[table]),
                columns: columns.clone(),
                path: format!("{path}/tables/{i}/filter"),
                named: false,
            });
        }
        for (name, filter) in &asked.tables {
            let path = format!("/tables/{}/filter", esc(name));
            let wanted = name.trim().to_lowercase();
            let mut all = self.book.tables.iter();
            let Some(i) = all.position(|t| t.name.to_lowercase() == wanted) else {
                let names: Vec<&str> = self.book.tables.iter().map(|t| t.name.as_str()).collect();
                let hint = suggest(name, &names);
                self.err(&path, format!("there is no table \"{name}\""), hint);
                continue;
            };
            let t = self.book.tables[i].clone();
            if !t.header {
                let message = "the table has no header row, so it has no buttons to filter with";
                self.err(&path, message, None);
                continue;
            }
            if let Some(r) = t.filter {
                self.show(rows, t.sheet, r);
            }
            match filter {
                TableFilter::Columns(c) if !c.is_empty() => jobs.push(Job {
                    sheet: t.sheet,
                    table: Some(i),
                    range: data(&t),
                    columns: c.clone(),
                    path,
                    named: false,
                }),
                TableFilter::Off => self.table_filter(i, None)?,
                _ => {
                    let at = crate::build::plain(data(&t));
                    self.table_filter(i, Some(&format!("<autoFilter ref=\"{at}\"/>")))?;
                }
            }
        }
        if jobs.len() > MAX_FILTERS {
            let message = format!("up to {MAX_FILTERS} filters are set at a time");
            self.err("", message, None);
        }
        for j in &jobs {
            self.show(rows, j.sheet, j.range);
        }
        Ok(jobs)
    }

    /// Writes the filter of a table, or takes it away.
    fn table_filter(&mut self, table: usize, new: Option<&str>) -> Result<(), String> {
        let part = self.book.tables[table].part.clone();
        let bad = |e: XmlError| format!("the part {part} cannot be read: {e}");
        let text = super::graft::opened(self.book.pkg.read_text(&part)?).map_err(bad)?;
        let t = tops(&text).map_err(bad)?;
        let first = t.all.first().map_or(t.end, |x| x.all.start);
        let new = new.map_or_else(String::new, |n| with(n, &format!(" xmlns=\"{MAIN}\"")));
        let mut swaps = vec![(first..first, new)];
        let old = t.all.iter().filter(|x| x.name == "autoFilter");
        swaps.extend(old.map(|x| (x.all.clone(), String::new())));
        let out = super::fill::replace(&text, 0..text.len(), &swaps);
        self.book.pkg.write(&part, out.into_bytes());
        let t = &mut self.book.tables[table];
        t.filter = None;
        Ok(())
    }

    /// Tries the filters out, each on a sheet of its own.
    fn try_filters(
        &mut self,
        jobs: &[Job],
        lang: &Edit,
        looks: &mut StyleBook,
    ) -> Result<Vec<Tried>, String> {
        if jobs.is_empty() {
            return Ok(Vec::new());
        }
        let mut wb = Workbook {
            heseb: crate::model::FORMAT_VERSION,
            lang: lang.lang.clone(),
            region: lang.region.clone(),
            ..Workbook::default()
        };
        let mut sheets = Vec::new();
        let mut read = 0u64;
        // The columns with days, which are counted as from 1900 there.
        let mut days: Vec<HashSet<u32>> = Vec::new();
        let date = |id: u32| match id {
            14 => Some(self.fmt.resolve("date")),
            22 => Some(self.fmt.resolve("datetime")),
            _ => None,
        };
        let local = [date(14), date(22)];
        let from_1904 = self.book.date1904;
        for (k, job) in jobs.iter().enumerate() {
            wb.sheets.push(Sheet {
                name: format!("F{}", k + 1),
                filter: Some(FilterSpec(Filter {
                    range: crate::build::plain(job.range),
                    columns: job.columns.clone(),
                })),
                ..Sheet::default()
            });
            let mut host = HostSheet::default();
            let mut dated = HashSet::new();
            let Some(index) = self.sheets[job.sheet].take() else {
                return Err("a sheet with a filter holds no cells".into());
            };
            let mut trouble = None;
            for c in (index.rows_in(job.range).iter())
                .flat_map(|x| index.cells_in(x, job.range.c1, job.range.c2))
            {
                read += 1;
                if read > self.limits.cells.saturating_mul(4) {
                    trouble = Some("the filters look at too many cells".to_owned());
                    break;
                }
                let open = c.formula.is_some() && c.value.is_none() && c.inline.is_none();
                let mut value = (!open).then(|| self.cached(&index, c));
                let look = match looks.shown(&mut self.book, c.style) {
                    Ok(l) => l,
                    Err(e) => {
                        trouble = Some(e);
                        break;
                    }
                };
                let format = match look.code.as_str() {
                    "m/d/yyyy" if !look.sure => local[0].clone(),
                    "m/d/yyyy h:mm" if !look.sure => local[1].clone(),
                    "General" => None,
                    code => Some(code.to_owned()),
                };
                if from_1904
                    && let Some(Value::Num(n)) = &mut value
                    && format.as_deref().is_some_and(numfmt::is_date_format)
                {
                    *n += FROM_1904;
                    dated.insert(c.col);
                }
                if open || super::grow::filled(c) {
                    host.used.0 = host.used.0.max(c.row + 1);
                    host.used.1 = host.used.1.max(c.col + 1);
                }
                host.cells.push(HostCell {
                    row: c.row,
                    col: c.col,
                    value,
                    format,
                });
            }
            self.sheets[job.sheet] = Some(index);
            if let Some(e) = trouble {
                return Err(e);
            }
            days.push(dated);
            sheets.push(host);
        }
        let host = crate::build::Host {
            sheets,
            ..crate::build::Host::default()
        };
        let limits = crate::Limits {
            sheets: MAX_FILTERS,
            ..self.limits.clone()
        };
        let mut cx = Cx::new(64);
        let plan = crate::build::build_on(&wb, &limits, &Files::new(), &mut cx, Some(host));
        let place = |path: &str| -> String {
            let hit = (path.strip_prefix("/sheets/"))
                .and_then(|r| r.split_once('/'))
                .and_then(|(i, r)| Some((jobs.get(i.parse::<usize>().ok()?)?, r)));
            let Some((job, rest)) = hit else {
                return String::new();
            };
            let rest = rest.strip_prefix("filter").unwrap_or(rest);
            match rest.strip_prefix("/columns") {
                Some(rest) if !job.named => format!("{}{rest}", job.path),
                _ if !job.named => job.path.clone(),
                _ => format!("{}{rest}", job.path),
            }
        };
        for p in cx.finish() {
            self.err(&place(&p.path), p.message, p.hint);
        }
        let Some(mut plan) = plan.filter(|_| self.problems.is_empty()) else {
            return Ok(Vec::new());
        };
        for p in std::mem::take(&mut plan.warnings) {
            self.warn(
                &place(&p.path),
                p.message,
                p.hint.as_deref().map(Into::into),
            );
        }
        let mut hidden: Vec<Vec<u32>> = Vec::new();
        for (s, days) in plan.sheets.iter_mut().zip(&days) {
            hidden.push(
                (s.rows.iter())
                    .filter(|r| r.1.hidden)
                    .map(|r| *r.0)
                    .collect(),
            );
            // Only the filters are wanted.
            drop(std::mem::take(&mut s.cells));
            s.rows.clear();
            let Some(f) = &mut s.filter else {
                continue;
            };
            for (col, rule) in &mut f.columns {
                if let FilterRule::Custom { first, second, .. } = rule
                    && days.contains(col)
                {
                    for (_, v) in std::iter::once(first).chain(second) {
                        if let FilterValue::Number(n) = v {
                            *n -= FROM_1904;
                        }
                    }
                }
            }
        }
        let bytes = crate::write::write(&plan)?;
        let limits = PackageLimits {
            file_bytes: usize::MAX,
            parts: usize::MAX,
            part_bytes: u64::from(u32::MAX),
            total_bytes: u64::MAX,
        };
        let mut pkg = Package::open(&bytes, &limits)?;
        let mut out = Vec::new();
        for (k, hidden) in hidden.into_iter().enumerate() {
            let text = pkg.read_text(&format!("xl/worksheets/sheet{}.xml", k + 1))?;
            let t = tops(&text).map_err(|e| e.to_string())?;
            let f = t.find("autoFilter").map(|f| text[f.all.clone()].to_owned());
            let xml = f.ok_or("a filter was not written")?;
            out.push(Tried { hidden, xml });
        }
        Ok(out)
    }
}
