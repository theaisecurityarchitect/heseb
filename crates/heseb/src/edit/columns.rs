//! Columns of tables that get another name.
//!
//! The header of a table stands in a cell and in the part of the table, and
//! Excel repairs a file where they differ. Formulas name the column, and so
//! do the pivot tables over it and the slicers. All of them follow, after
//! everything else is done.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use super::grow::{DATA_PARTS, printed};
use super::patch::{self, Change, set_attributes};
use super::pivots::number;
use super::{Body, Earlier, SetOp, Work};
use crate::book::{Book, unescape_x};
use crate::build::ellipsis;
use crate::formula::ast::Expr;
use crate::formula::parse::{MAX_FORMULA_LEN, parse_stored};
use crate::formula::value::{Value, general};
use crate::xml::{XmlError, attr, unescape};

/// A column that gets another name.
#[derive(Debug, Clone)]
pub(super) struct Renamed {
    /// The table, as the workbook calls it.
    pub(super) table: String,
    /// Its column, from 0.
    pub(super) column: usize,
    pub(super) name: String,
    pub(super) path: Arc<str>,
}

/// The text a header gets, or why it can be none.
pub(super) fn header_of(body: &Body) -> Result<String, &'static str> {
    let text = match body {
        Body::Value(Value::Text(t)) => t.to_string(),
        // Excel makes a text of it.
        Body::Value(Value::Num(n)) => general(*n),
        Body::Blank => return Err("the header of a column of a table cannot be empty"),
        Body::Formula(_) => return Err("the header of a column of a table cannot be a formula"),
        Body::Value(_) => return Err("the header of a column of a table has to be a text"),
    };
    if text.trim().is_empty() {
        return Err("the header of a column of a table cannot be empty");
    }
    if text.encode_utf16().count() > 255 {
        return Err("the header of a column of a table holds up to 255 characters");
    }
    if text.chars().any(|c| c.is_control() && c != '\n') {
        return Err("the header of a column of a table cannot hold control characters");
    }
    Ok(text)
}

/// A name as the part of a table holds it.
fn escape_x(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for (i, c) in s.char_indices() {
        let code = |s: &str| {
            let b = s.as_bytes();
            b.len() >= 7
                && b[1] == b'x'
                && b[6] == b'_'
                && b[2..6].iter().all(u8::is_ascii_hexdigit)
        };
        match c {
            '\n' => out.push_str("_x000a_"),
            '_' if code(&s[i..]) => out.push_str("_x005F_"),
            _ => out.push(c),
        }
    }
    out
}

/// The new names, by the table and the old name, all in small letters.
struct Names {
    tables: HashMap<String, HashMap<String, String>>,
    /// Formulas that may name such a column and cannot be read.
    unread: usize,
    /// Texts in formulas that name such a column.
    texts: usize,
    /// Formulas that ask a pivot table for a field by such a name.
    asking: usize,
}

impl Names {
    /// Whether one of the tables is named in front of a bracket. The text is
    /// in small letters.
    fn named(&self, text: &str) -> bool {
        let part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | '\\');
        let mut from = 0;
        for (i, _) in text.match_indices('[') {
            let before = &text[from..i];
            let word = before.trim_end_matches(part).len();
            if self.tables.contains_key(&before[word..]) {
                return true;
            }
            from = i + 1;
        }
        false
    }

    /// A formula with the new names. `None` if it stays as it is. `own` is
    /// the table the formula belongs to.
    fn text(&mut self, text: &str, own: &str) -> Option<String> {
        let low = text.to_lowercase();
        let asks = low.contains("getpivotdata");
        if !text.contains('[') && !asks {
            return None;
        }
        let named = !own.is_empty() || self.named(&low);
        if !named && !asks {
            return None;
        }
        let body = text.trim();
        let body = body.strip_prefix('=').unwrap_or(body);
        let read = (body.len() <= 4 * MAX_FORMULA_LEN).then(|| parse_stored(body).ok());
        let Some(mut e) = read.flatten() else {
            self.unread += usize::from(named);
            return None;
        };
        let mut any = false;
        e.walk_mut(&mut |e| match e {
            Expr::Table(t) => {
                let table = if t.table.is_empty() {
                    own.to_owned()
                } else {
                    t.table.to_lowercase()
                };
                let Some(names) = self.tables.get(&table) else {
                    return;
                };
                if let Some((a, b)) = &mut t.columns {
                    for c in [a, b] {
                        if let Some(new) = names.get(&c.to_lowercase()) {
                            c.clone_from(new);
                            any = true;
                        }
                    }
                }
            }
            Expr::Str(s) => {
                let low = s.to_lowercase();
                let holds = |names: &HashMap<String, String>| names.contains_key(low.trim());
                if asks && self.tables.values().any(holds) {
                    self.asking += 1;
                } else if low.contains('[') && self.named(&low) {
                    self.texts += 1;
                }
            }
            _ => {}
        });
        any.then(|| printed(&e))
    }

    /// A part with the formulas in it.
    fn part(&mut self, xml: &str, own: &str) -> Result<Option<String>, XmlError> {
        patch::map_elements(xml, &mut |at| {
            let formula = matches!(
                at.name,
                "f" | "formula"
                    | "formula1"
                    | "formula2"
                    | "calculatedColumnFormula"
                    | "totalsRowFormula"
                    | "definedName"
            );
            match at.text.filter(|_| formula) {
                Some(t) => Change::text(self.text(&unescape(t), own)),
                None => Change::default(),
            }
        })
    }
}

impl Work<'_, '_> {
    /// Gives columns of tables other names, wherever they are named. The
    /// cells of the headers come last, with the other changes of cells.
    pub(super) fn rename_columns(&mut self, list: &[Renamed]) -> Result<Option<Earlier>, String> {
        let mut names = Names {
            tables: HashMap::new(),
            unread: 0,
            texts: 0,
            asking: 0,
        };
        // By the part of the table: the columns by their place.
        let mut parts: HashMap<String, BTreeMap<usize, String>> = HashMap::new();
        let mut tables: BTreeMap<usize, Vec<&Renamed>> = BTreeMap::new();
        for r in list {
            let low = r.table.to_lowercase();
            let found = (self.book.tables.iter()).position(|t| t.name.to_lowercase() == low);
            let Some(i) = found else {
                return Err(format!("the table \"{}\" is gone", r.table));
            };
            tables.entry(i).or_default().push(r);
        }
        for (i, renamed) in &tables {
            let t = &self.book.tables[*i];
            let mut now = t.columns.clone();
            for r in renamed {
                if let Some(c) = now.get_mut(r.column) {
                    c.clone_from(&r.name);
                }
            }
            let mut seen: HashSet<String> = HashSet::new();
            let twice = now.iter().find(|c| !seen.insert(c.to_lowercase())).cloned();
            if let Some(name) = twice {
                let low = name.to_lowercase();
                let of = renamed.iter().find(|r| r.name.to_lowercase() == low);
                let path = Arc::clone(&of.unwrap_or(&renamed[0]).path);
                let message = format!(
                    "the table \"{}\" would have two columns named \"{}\"",
                    t.name,
                    ellipsis(&name, 60)
                );
                let hint = "every column of a table has a name of its own";
                self.err(&path, message, Some(hint.into()));
                continue;
            }
            let olds = renamed.iter().filter_map(|r| {
                let old = t.columns.get(r.column)?;
                Some((old.to_lowercase(), r.name.clone()))
            });
            names.tables.insert(t.name.to_lowercase(), olds.collect());
            let new = renamed.iter().map(|r| (r.column, r.name.clone()));
            parts.insert(t.part.clone(), new.collect());
        }
        if !self.problems.is_empty() {
            return Ok(None);
        }
        let earlier = self.has_formulas().then(|| self.earlier(&[]));
        let path = Arc::clone(&list[0].path);
        self.rename_fields(&tables, &path)?;

        // ----- the tables and every formula -----
        let mut own: HashMap<String, String> = HashMap::new();
        for t in &self.book.tables {
            own.insert(t.part.clone(), t.name.to_lowercase());
        }
        let mut all: Vec<String> = vec![self.book.workbook_part.clone()];
        all.extend(self.book.sheets.iter().map(|s| s.part.clone()));
        all.extend(own.keys().cloned());
        let more = self.book.pkg.names().filter(|n| {
            let n = n.to_ascii_lowercase();
            n.ends_with(".xml")
                && DATA_PARTS.iter().any(|d| n.contains(d))
                && !n.contains("records")
        });
        all.extend(more.map(str::to_owned));
        all.sort_unstable();
        all.dedup();
        for part in all {
            if !self.book.pkg.has(&part) {
                continue;
            }
            let bad = |e: XmlError| format!("the part {part} cannot be read: {e}");
            let text = self.book.pkg.read_text(&part)?;
            let table = own.get(&part).map_or("", String::as_str);
            let table = if names.tables.contains_key(table) {
                table
            } else {
                ""
            };
            let mut new = names.part(&text, table).map_err(bad)?;
            if let Some(columns) = parts.get(&part) {
                let mut n = 0;
                let from = new.as_deref().unwrap_or(&text);
                let named = patch::map_elements(from, &mut |at| {
                    if at.name != "tableColumn" {
                        return Change::default();
                    }
                    n += 1;
                    match columns.get(&(n - 1)) {
                        Some(name) => Change::attr("name", escape_x(name)),
                        None => Change::default(),
                    }
                });
                new = named.map_err(bad)?.or(new);
            }
            if let Some(new) = new {
                self.book.pkg.write(&part, new.into_bytes());
            }
        }
        if names.unread > 0 {
            let message = format!(
                "{} formula(s) name the table of a column that gets another name and cannot be read by Heseb, so they cannot follow",
                names.unread
            );
            self.err(&path, message, None);
            return Ok(None);
        }
        if names.texts > 0 {
            let message = format!(
                "{} formula(s) name the table in a text, as INDIRECT(\"Sales[Amount]\") does; such texts stay as they are",
                names.texts
            );
            self.warn(&path, message, None);
        }
        if names.asking > 0 {
            let message = format!(
                "{} GETPIVOTDATA name(s) a field as the column was called; such texts stay as they are",
                names.asking
            );
            self.warn(
                &path,
                message,
                Some("change them where they ask for that column".into()),
            );
        }

        // ----- the workbook as it is now -----
        let limits = self.book.limits.clone();
        self.book = Book::of(self.book.pkg.clone(), &limits)?;
        self.sheets.clear();
        for si in 0..self.book.sheets.len() {
            let sheet = match self.book.sheets[si].cells {
                true => Some(self.book.sheet(si)?),
                false => None,
            };
            self.sheets.push(sheet);
        }
        self.members.clear();
        self.arrays.clear();
        self.wide.clear();
        self.index_arrays()?;
        for (i, renamed) in &tables {
            let (sheet, r) = (self.book.tables[*i].sheet, self.book.tables[*i].range);
            for c in renamed {
                let op = SetOp {
                    body: Body::Value(Value::text(&c.name)),
                    date: None,
                    path: Arc::clone(&c.path),
                    look: None,
                    props: None,
                    from: None,
                };
                self.set((sheet, r.r1, r.c1 + c.column as u32), op);
            }
        }
        Ok(earlier)
    }

    /// The fields of pivot tables over these columns, and the slicers of
    /// both.
    fn rename_fields(
        &mut self,
        tables: &BTreeMap<usize, Vec<&Renamed>>,
        path: &Arc<str>,
    ) -> Result<(), String> {
        // The sources: their fields that change, by the part.
        let mut fields: BTreeMap<String, BTreeMap<usize, String>> = BTreeMap::new();
        for p in self.book.pivots()? {
            let Some((sheet, range)) = p.source_in(&self.book) else {
                continue;
            };
            for (i, renamed) in tables {
                let t = &self.book.tables[*i];
                if t.sheet != sheet || t.range.r1 != range.r1 {
                    continue;
                }
                for r in renamed {
                    let col = t.range.c1 + r.column as u32;
                    if (range.c1..=range.c2).contains(&col) {
                        let of = fields.entry(p.cache.clone()).or_default();
                        of.insert((col - range.c1) as usize, r.name.clone());
                    }
                }
            }
        }
        // The slicers by what they filter: a number of a source, or of a
        // table, and the old name in small letters.
        let mut sliced: HashMap<(bool, u32, String), String> = HashMap::new();
        for (cache, new) in &fields {
            let bad = |e: XmlError| format!("the part {cache} cannot be read: {e}");
            let mut text = self.book.pkg.read_text(cache)?;
            let (mut n, mut id) = (0, None);
            let mut olds: Vec<(String, String)> = Vec::new();
            let mut formulas: Vec<String> = Vec::new();
            let out = patch::map_elements(&text, &mut |at| {
                id = id.or(number(at.attrs, "pivotCacheId").filter(|_| at.depth > 0));
                formulas.extend(attr(at.attrs, "formula").map(|f| f.to_lowercase()));
                if at.name != "cacheField" || at.depth != 2 {
                    return Change::default();
                }
                n += 1;
                let Some(name) = new.get(&(n - 1)) else {
                    return Change::default();
                };
                let old = attr(at.attrs, "name").unwrap_or_default();
                olds.push((unescape_x(&old).to_lowercase(), name.clone()));
                Change::attr("name", escape_x(name))
            });
            let out = out.map_err(bad)?;
            if (olds.iter()).any(|(old, _)| formulas.iter().any(|f| f.contains(old.as_str()))) {
                let message = "a pivot table calculates with this column in a field of its own, whose formula Heseb does not change";
                let hint = "give the column its new name in Excel";
                self.err(path, message, Some(hint.into()));
                return Ok(());
            }
            if let Some(out) = out {
                text = out;
            }
            // Excel gives the pivot table its labels when it opens the file.
            let set = [("refreshOnLoad", "1")];
            let again = set_attributes(&text, 0, "pivotCacheDefinition", &set).map_err(bad)?;
            let text = again.unwrap_or(text);
            self.book.pkg.write(cache, text.into_bytes());
            if let Some(id) = id {
                sliced.extend(olds.into_iter().map(|(old, new)| ((true, id, old), new)));
            }
        }
        for (i, renamed) in tables {
            let t = &self.book.tables[*i];
            let (part, columns) = (t.part.clone(), t.columns.clone());
            let text = self.book.pkg.read_text(&part)?;
            let mut id = None;
            patch::map_elements(&text, &mut |at| {
                id = id.or(number(at.attrs, "id").filter(|_| at.depth == 0));
                Change::default()
            })
            .map_err(|e| format!("the part {part} cannot be read: {e}"))?;
            for r in renamed {
                if let (Some(id), Some(old)) = (id, columns.get(r.column)) {
                    sliced.insert((false, id, old.to_lowercase()), r.name.clone());
                }
            }
        }
        let caches = self.book.pkg.names().filter(|n| {
            let n = n.to_ascii_lowercase();
            n.ends_with(".xml") && (n.contains("slicercache") || n.contains("timelinecache"))
        });
        for part in caches.map(str::to_owned).collect::<Vec<_>>() {
            let bad = |e: XmlError| format!("the part {part} cannot be read: {e}");
            let text = self.book.pkg.read_text(&part)?;
            let (mut name, mut of) = (String::new(), None);
            patch::map_elements(&text, &mut |at| {
                if at.depth == 0 {
                    let old = attr(at.attrs, "sourceName").unwrap_or_default();
                    name = unescape_x(&old).to_lowercase();
                }
                let source = number(at.attrs, "pivotCacheId").map(|n| (true, n));
                let table = number(at.attrs, "tableId").map(|n| (false, n));
                of = of.or(source).or(table);
                Change::default()
            })
            .map_err(bad)?;
            let Some((pivot, id)) = of else {
                continue;
            };
            let Some(new) = sliced.get(&(pivot, id, name)) else {
                continue;
            };
            let new = escape_x(new);
            let out = patch::map_elements(&text, &mut |at| match at.depth {
                0 => Change::attr("sourceName", new.clone()),
                _ => Change::default(),
            });
            if let Some(out) = out.map_err(bad)? {
                self.book.pkg.write(&part, out.into_bytes());
            }
        }
        Ok(())
    }
}
