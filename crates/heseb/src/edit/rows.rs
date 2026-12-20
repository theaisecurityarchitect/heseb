//! Rows taken out of sheets and tables, and rows put in between others.
//!
//! The places are those of the file as it was handed in. What has to happen
//! to everything else in the workbook is done in [`super::insert`].

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{Value as Json, json};

use super::grow::{Growth, filled, range_text};
use super::repeat::rows_of;
use super::{Body, EditCellSpec, EditTable, Key, MAX_WORK, Work, esc, same_value};
use crate::addr::{CellRef, MAX_COLS, MAX_ROWS, Range, col_name, parse_col};
use crate::decode::{Cx, Decode, Defs, suggest};
use crate::formula::Value;

/// What to do with rows of a sheet.
#[derive(Debug, Clone, PartialEq)]
pub enum EditRows {
    /// Rows to repeat for every entry of a list.
    Repeat(super::EditRepeat),
    /// Rows to take out, such as "5" or "5:7".
    Remove(String),
    /// Rows to put in.
    Insert(InsertRows),
}

/// Rows to put into a sheet.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct InsertRows {
    /// How many rows.
    pub count: u32,
    /// Their cells by column, if any are given.
    pub rows: Vec<Vec<(u32, EditCellSpec)>>,
    /// The row they are put in above, from 1.
    pub before: u32,
    /// The row whose looks and height they take, from 1.
    pub like: Option<u32>,
}

const KEYS: [&str; 3] = ["insert", "before", "like"];

fn row_number(v: &Json, cx: &mut Cx) -> Option<u32> {
    let n = match v {
        Json::Number(n) => n.as_u64(),
        Json::String(s) => s.trim().parse().ok(),
        _ => None,
    };
    let n = n.filter(|n| (1..=u64::from(MAX_ROWS)).contains(n));
    if n.is_none() {
        cx.expected(&format!("a row from 1 to {MAX_ROWS}"), v);
    }
    n.map(|n| n as u32)
}

/// The cells of a new row by column.
fn cells(v: &Json, cx: &mut Cx) -> Vec<(u32, EditCellSpec)> {
    match v {
        Json::Array(list) => {
            if list.len() > MAX_COLS as usize {
                cx.error(format!("a row has up to {MAX_COLS} cells"), None);
                return Vec::new();
            }
            let all = Vec::<EditCellSpec>::decode(v, cx).unwrap_or_default();
            (0..).zip(all).collect()
        }
        Json::Object(map) => {
            let mut out: Vec<(u32, EditCellSpec)> = Vec::new();
            for (k, v) in map {
                cx.key(k, |cx| {
                    let Some(col) = parse_col(k) else {
                        let hint = Some("name the cells by column, such as \"B\"".into());
                        cx.error(format!("\"{k}\" is not a column"), hint);
                        return;
                    };
                    if out.iter().any(|c| c.0 == col) {
                        cx.error(format!("the column \"{k}\" is given twice"), None);
                    } else if let Some(c) = EditCellSpec::decode(v, cx) {
                        out.push((col, c));
                    }
                });
            }
            out
        }
        _ => {
            cx.expected("a row: an array of cells, or an object by column", v);
            Vec::new()
        }
    }
}

impl Decode for EditRows {
    fn decode(v: &Json, cx: &mut Cx) -> Option<Self> {
        let Json::Object(map) = v else {
            cx.expected(
                "{ remove: \"5:7\" }, { insert, before } or { at, in, as, index }",
                v,
            );
            return None;
        };
        if let Some(rows) = map.get("remove") {
            for k in map.keys().filter(|k| *k != "remove") {
                cx.key(k, |cx| {
                    let hint = Some("give each of them an entry of its own in the list".into());
                    cx.error(format!("\"{k}\" does not go with \"remove\""), hint);
                });
            }
            return match rows {
                Json::Number(n) => Some(Self::Remove(n.to_string())),
                Json::String(s) => Some(Self::Remove(s.clone())),
                v => {
                    cx.key("remove", |cx| cx.expected("rows such as 5 or \"5:7\"", v));
                    None
                }
            };
        }
        if !map.contains_key("insert") {
            return super::EditRepeat::decode(v, cx).map(Self::Repeat);
        }
        let mut out = InsertRows::default();
        for (k, v) in map {
            cx.key(k, |cx| match k.as_str() {
                "insert" => match v {
                    Json::Number(n) => {
                        let n = n.as_u64().filter(|n| (1..u64::from(MAX_ROWS)).contains(n));
                        match n {
                            Some(n) => out.count = n as u32,
                            None => cx.expected("how many rows to put in, or a list of rows", v),
                        }
                    }
                    Json::Array(list) if !list.is_empty() && list.len() < MAX_ROWS as usize => {
                        out.count = list.len() as u32;
                        for (i, v) in list.iter().enumerate() {
                            cx.index(i, |cx| out.rows.push(cells(v, cx)));
                        }
                    }
                    _ => cx.expected("how many rows to put in, or a list of rows", v),
                },
                "before" => out.before = row_number(v, cx).unwrap_or(0),
                "like" => out.like = row_number(v, cx),
                _ => {
                    let hint = suggest(k, &KEYS).or_else(|| {
                        (k == "after").then(|| "name the row below them with \"before\"".into())
                    });
                    cx.error(format!("unknown property \"{k}\" in rows to put in"), hint);
                }
            });
        }
        if !map.contains_key("before") {
            cx.error("rows to put in need the property \"before\"", None);
        }
        (out.before > 0 && out.count > 0).then_some(Self::Insert(out))
    }

    fn schema(defs: &mut Defs) -> Json {
        let c = EditCellSpec::schema(defs);
        let repeat = super::EditRepeat::schema(defs);
        json!({
            "anyOf": [
                repeat,
                {
                    "description": "Rows to take out: { \"remove\": \"5:7\" }. What stands below moves up, and everything that names cells follows.",
                    "type": "object",
                    "properties": { "remove": { "description": "The rows, such as 5 or \"5:7\".", "type": ["string", "integer"] } },
                    "required": ["remove"],
                    "additionalProperties": false
                },
                {
                    "description": "Rows to put in above a row: { \"insert\": 2, \"before\": 8 }, or with their cells: { \"insert\": [[\"Desk\", 320]], \"before\": 8 }.",
                    "type": "object",
                    "properties": {
                        "insert": {
                            "description": "How many rows, or a list of rows: each an array of cells from column A on, or an object by column such as { \"B\": 5 }.",
                            "anyOf": [
                                { "type": "integer", "minimum": 1 },
                                { "type": "array", "minItems": 1, "items": { "anyOf": [{ "type": "array", "items": c }, { "type": "object", "additionalProperties": c }] } }
                            ]
                        },
                        "before": { "description": "The row they are put in above.", "type": "integer", "minimum": 1 },
                        "like": { "description": "The row whose looks and height they take. By default the one above them.", "type": "integer", "minimum": 1 }
                    },
                    "required": ["insert", "before"],
                    "additionalProperties": false
                }
            ]
        })
    }
}

/// Which rows of data of a table are meant.
#[derive(Debug, Clone, PartialEq)]
pub enum RowPick {
    /// By number, from 1 below the header, to the last one.
    Rows(u32, u32),
    /// All that hold these values, by the name of the column.
    Match(BTreeMap<String, EditCellSpec>),
}

impl Decode for RowPick {
    fn decode(v: &Json, cx: &mut Cx) -> Option<Self> {
        let rows = match v {
            Json::Number(n) => rows_of(&n.to_string()),
            Json::String(s) => rows_of(s),
            Json::Object(map) if !map.is_empty() => {
                return BTreeMap::decode(v, cx).map(Self::Match);
            }
            _ => None,
        };
        if rows.is_none() {
            cx.expected(
                "a row of data by number from 1, such as 2 or \"2:4\", or by its content, such as { \"Item\": \"Chair\" }",
                v,
            );
        }
        rows.map(|(a, b)| Self::Rows(a, b))
    }

    fn schema(defs: &mut Defs) -> Json {
        let c = EditCellSpec::schema(defs);
        json!({
            "description": "Rows of data of a table: by number from 1 below the header, such as 2 or \"2:4\", or by what they hold, such as { \"Item\": \"Chair\" }.",
            "anyOf": [
                { "type": "integer", "minimum": 1 },
                { "type": "string" },
                { "type": "object", "minProperties": 1, "additionalProperties": c }
            ]
        })
    }
}

/// Rows put in between others.
#[derive(Debug, Clone)]
pub(super) struct NewRows {
    pub sheet: usize,
    /// The row they stand above.
    pub at: u32,
    pub by: u32,
    /// The row whose looks they take.
    pub like: Option<u32>,
    /// For a table: which one, and its rows of data.
    pub table: Option<(usize, Range)>,
    /// Its key in the instructions, and for rows of a sheet the index there.
    pub key: (String, usize),
    pub path: String,
}

/// Rows one of the instructions takes out.
struct Gone {
    first: u32,
    last: u32,
    /// The table they are taken out of.
    table: Option<usize>,
    path: String,
}

/// What is taken out and put in between.
#[derive(Debug, Default)]
pub(super) struct Rows {
    pub new: Vec<NewRows>,
    /// The rows taken out of each sheet, in rising order and with others in
    /// between.
    pub gone: HashMap<usize, Vec<(u32, u32)>>,
    /// The row a table keeps though all are taken out; it is emptied.
    pub blank: HashMap<usize, Vec<Range>>,
}

impl Rows {
    pub fn is_gone(&self, sheet: usize, row: u32) -> bool {
        self.gone.get(&sheet).is_some_and(|l| inside(l, row))
    }

    pub fn is_blank(&self, sheet: usize, row: u32, col: u32) -> bool {
        let at = CellRef::new(row, col);
        let list = self.blank.get(&sheet);
        list.is_some_and(|l| l.iter().any(|r| r.contains(at)))
    }
}

fn inside(list: &[(u32, u32)], row: u32) -> bool {
    let i = list.partition_point(|g| g.1 < row);
    list.get(i).is_some_and(|g| g.0 <= row)
}

/// Rows in order, those next to each other together.
fn joined(mut list: Vec<(u32, u32)>) -> Vec<(u32, u32)> {
    list.sort_unstable();
    let mut out: Vec<(u32, u32)> = Vec::new();
    for (a, b) in list {
        match out.last_mut() {
            Some(l) if a <= l.1.saturating_add(1) => l.1 = l.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// The numbers of rows as a person reads them.
fn told(a: u32, b: u32) -> String {
    if a == b {
        format!("row {}", a + 1)
    } else {
        format!("rows {} to {}", a + 1, b + 1)
    }
}

impl Work<'_, '_> {
    /// Reads which rows are taken out and put in between, and looks whether
    /// they can be.
    pub(super) fn plan_rows(
        &mut self,
        rows: &BTreeMap<String, Vec<EditRows>>,
        tables: &BTreeMap<String, EditTable>,
        repeats: &[Growth],
    ) -> Result<Rows, String> {
        let mut out = Rows::default();
        let mut gone: HashMap<usize, Vec<Gone>> = HashMap::new();
        for (name, list) in rows {
            // A sheet that is not there has been reported.
            let Some(si) = self.book.sheet_by_name(name) else {
                continue;
            };
            let Some(sheet) = self.sheets[si].as_ref() else {
                continue;
            };
            let end = sheet.rows.last().map_or(0, |r| r.row);
            let end = (sheet.merges.iter().map(|m| m.r2)).fold(end, u32::max);
            let mut places: HashSet<u32> = HashSet::new();
            for (i, r) in list.iter().enumerate() {
                let path = format!("/rows/{}/{i}", esc(name));
                match r {
                    EditRows::Repeat(_) => {}
                    EditRows::Remove(text) => match rows_of(text) {
                        Some((a, b)) => {
                            if a > end {
                                let message =
                                    format!("the sheet \"{name}\" has nothing in {}", told(a, b));
                                self.warn(&path, message, None);
                            }
                            gone.entry(si).or_default().push(Gone {
                                first: a,
                                last: b,
                                table: None,
                                path,
                            });
                        }
                        None => self.err(
                            &format!("{path}/remove"),
                            format!("\"{text}\" does not name rows"),
                            Some("write \"5\" or \"5:7\"".into()),
                        ),
                    },
                    EditRows::Insert(new) => {
                        let at = new.before - 1;
                        if !places.insert(at) {
                            let hint = Some("give all of them in one list".into());
                            let message = format!("rows are put in above row {} twice", new.before);
                            self.err(&path, message, hint);
                            continue;
                        }
                        let like = new.like.map_or(at.checked_sub(1).unwrap_or(1), |l| l - 1);
                        out.new.push(NewRows {
                            sheet: si,
                            at,
                            by: new.count,
                            like: Some(like),
                            table: None,
                            key: (name.clone(), i),
                            path,
                        });
                    }
                }
            }
        }
        self.plan_tables(tables, &mut out, &mut gone);
        for (si, list) in &gone {
            let all = list.iter().map(|g| (g.first, g.last)).collect();
            out.gone.insert(*si, joined(all));
        }
        let mut sheets: Vec<usize> = gone.keys().copied().collect();
        sheets.extend(out.new.iter().map(|n| n.sheet));
        sheets.sort_unstable();
        sheets.dedup();
        for si in sheets {
            if !self.problems.is_empty() {
                break;
            }
            let pivots = self.pivots_on(si)?;
            let removed = gone.get(&si).map_or(&[][..], Vec::as_slice);
            let inputs = if removed.is_empty() {
                Vec::new()
            } else {
                self.above(si)?.inputs
            };
            for g in removed {
                if self.work > MAX_WORK {
                    break;
                }
                self.may_go(si, g, &pivots, &inputs, repeats, &out);
            }
            let new: Vec<NewRows> = (out.new.iter().filter(|n| n.sheet == si).cloned()).collect();
            for n in &new {
                self.may_part(n, &pivots, repeats);
            }
            if self.work > MAX_WORK {
                return Err("the workbook is too large to take out or put in so many rows".into());
            }
        }
        let mut cells = 0u64;
        let mut places: HashSet<(usize, u32)> = HashSet::new();
        for n in &out.new {
            if !places.insert((n.sheet, n.at)) {
                let message = format!("rows are put in above row {} twice", n.at + 1);
                self.err(&n.path, message, None);
            }
            let width = match (&n.table, rows.get(&n.key.0)) {
                (Some((_, data)), _) => u64::from(data.cols()) * u64::from(n.by),
                (None, Some(list)) => match list.get(n.key.1) {
                    Some(EditRows::Insert(new)) => new.rows.iter().map(|r| r.len() as u64).sum(),
                    _ => 0,
                },
                _ => 0,
            };
            let like = Range {
                r1: n.like.unwrap_or(0),
                r2: n.like.unwrap_or(0),
                c1: 0,
                c2: MAX_COLS - 1,
            };
            let looks: u64 = self.sheets[n.sheet].as_ref().map_or(0, |s| {
                s.rows_in(like)
                    .iter()
                    .map(|r| 1 + u64::from(r.cells.1 - r.cells.0))
                    .sum()
            });
            cells = cells.saturating_add(width + looks.saturating_mul(u64::from(n.by)));
            if cells > self.limits.cells {
                let message = format!("the new rows have more than {} cells", self.limits.cells);
                self.err(&n.path, message, None);
                break;
            }
        }
        Ok(out)
    }

    /// The rows of tables that are taken out and put in.
    fn plan_tables(
        &mut self,
        tables: &BTreeMap<String, EditTable>,
        out: &mut Rows,
        gone: &mut HashMap<usize, Vec<Gone>>,
    ) {
        for (name, change) in tables {
            if change.remove.is_empty() && change.before.is_none() {
                continue;
            }
            let path = format!("/tables/{}", esc(name));
            let wanted = name.trim().to_lowercase();
            let found = (self.book.tables.iter()).position(|t| t.name.to_lowercase() == wanted);
            // One that is not there is reported where it would grow.
            let Some(ti) = found else {
                continue;
            };
            let t = &self.book.tables[ti];
            let si = t.sheet;
            let first = t.range.r1 + u32::from(t.header);
            let last = t.range.r2.checked_sub(u32::from(t.totals));
            let Some(last) = last.filter(|l| *l >= first) else {
                let message = format!("the table \"{name}\" has no row of data in the file");
                self.err(&path, message, None);
                continue;
            };
            let data = Range {
                r1: first,
                r2: last,
                ..t.range
            };
            let mut rows: Vec<(u32, u32)> = Vec::new();
            for (i, pick) in change.remove.iter().enumerate() {
                let path = format!("{path}/remove/{i}");
                let hits = self.picked(ti, data, pick, &path);
                rows.extend(hits.iter().copied());
                let list = gone.entry(si).or_default();
                list.extend(hits.into_iter().map(|(first, last)| Gone {
                    first,
                    last,
                    table: Some(ti),
                    path: path.clone(),
                }));
            }
            rows = joined(rows);
            if let Some(list) = gone.get_mut(&si) {
                if rows == [(first, last)] {
                    // A table has at least one row of data, be it empty. The
                    // last one stays for that.
                    list.retain_mut(|g| {
                        if g.last == last && g.table == Some(ti) {
                            g.last = last.wrapping_sub(1);
                            return g.first < last;
                        }
                        true
                    });
                    let row = Range { r1: last, ..data };
                    out.blank.entry(si).or_default().push(row);
                }
                if list.is_empty() {
                    gone.remove(&si);
                }
            }
            let Some(pick) = &change.before else {
                continue;
            };
            if change.add.is_empty() {
                if change.from.is_none() {
                    let hint = Some("give the rows with \"add\" or \"from\"".into());
                    self.err(&path, "\"before\" belongs to rows that are added", hint);
                }
                continue;
            }
            let hits = self.picked(ti, data, pick, &format!("{path}/before"));
            let Some((at, _)) = hits.into_iter().min() else {
                continue;
            };
            out.new.push(NewRows {
                sheet: si,
                at,
                by: change.add.len() as u32,
                like: Some(if at > first { at - 1 } else { at }),
                table: Some((ti, data)),
                key: (name.clone(), 0),
                path: path.clone(),
            });
        }
    }

    /// The rows of a table that are meant.
    fn picked(&mut self, ti: usize, data: Range, pick: &RowPick, path: &str) -> Vec<(u32, u32)> {
        let name = self.book.tables[ti].name.clone();
        let wanted = match pick {
            RowPick::Rows(a, b) => {
                let n = data.rows();
                if *b < n {
                    return vec![(data.r1 + a, data.r1 + b)];
                }
                let message = format!("the table \"{name}\" has {n} row(s) of data, not {}", b + 1);
                self.err(
                    path,
                    message,
                    Some("count them from 1 below the header".into()),
                );
                return Vec::new();
            }
            RowPick::Match(wanted) => wanted,
        };
        let mut want: Vec<(u32, Value)> = Vec::new();
        for (column, spec) in wanted {
            let path = format!("{path}/{}", esc(column));
            let columns = &self.book.tables[ti].columns;
            let Some(i) = columns.iter().position(|c| c == column) else {
                let names: Vec<&str> = columns.iter().map(String::as_str).collect();
                let hint = suggest(column, &names).or_else(|| {
                    let some: Vec<&str> = names.iter().take(30).copied().collect();
                    Some(format!("its columns are {}", some.join(", ")))
                });
                let message = format!("the table \"{name}\" has no column \"{column}\"");
                self.err(&path, message, hint);
                continue;
            };
            match self.spec(spec, &path).map(|op| op.body) {
                Some(Body::Value(v)) => want.push((data.c1 + i as u32, v)),
                Some(Body::Blank) => want.push((data.c1 + i as u32, Value::Empty)),
                Some(Body::Formula(_)) => {
                    self.err(&path, "a row is found by a value, not by a formula", None);
                }
                None => {}
            }
        }
        if want.len() < wanted.len() {
            return Vec::new();
        }
        let si = self.book.tables[ti].sheet;
        let work = u64::from(data.rows()) * want.len() as u64;
        self.work = self.work.saturating_add(work);
        let Some(sheet) = self.sheets[si].as_ref().filter(|_| self.work <= MAX_WORK) else {
            self.err(
                path,
                "the tables are too large to look for so many rows",
                None,
            );
            return Vec::new();
        };
        let holds = |row: u32| {
            want.iter().all(|(col, v)| {
                let there = sheet
                    .cell(row, *col)
                    .map_or(Value::Empty, |c| self.cached(sheet, c));
                same_value(&there, v)
            })
        };
        let hits: Vec<(u32, u32)> = (data.r1..=data.r2)
            .filter(|r| holds(*r))
            .map(|r| (r, r))
            .collect();
        if hits.is_empty() {
            self.err(
                path,
                format!("the table \"{name}\" has no row of data that holds this"),
                Some("texts have to be the same to the letter".into()),
            );
        }
        hits
    }

    /// Whether rows can be taken out; says so otherwise.
    fn may_go(
        &mut self,
        si: usize,
        gone: &Gone,
        pivots: &[Range],
        inputs: &[CellRef],
        repeats: &[Growth],
        plan: &Rows,
    ) {
        let Some(sheet) = self.sheets[si].as_ref() else {
            return;
        };
        let (a, b, path) = (gone.first, gone.last, &gone.path);
        let hit = |r: &Range| r.r1 <= b && r.r2 >= a;
        let whole = |r: &Range| (r.r1..=r.r2).all(|row| plan.is_gone(si, row));
        let mut work = (self.arrays.len() + self.wide.len() + self.book.tables.len()) as u64;
        let mut wrong: Option<(String, Option<String>)> = None;
        for t in self
            .book
            .tables
            .iter()
            .filter(|t| t.sheet == si && hit(&t.range))
        {
            let data = Range {
                r1: t.range.r1 + u32::from(t.header),
                r2: t.range.r2.saturating_sub(u32::from(t.totals)),
                ..t.range
            };
            work += u64::from(data.rows());
            let name = &t.name;
            if gone
                .table
                .is_some_and(|ti| self.book.tables[ti].part == t.part)
            {
                // What stands beside the table would go as well.
                let rows = Range {
                    r1: a,
                    r2: b,
                    c1: 0,
                    c2: MAX_COLS - 1,
                };
                let beside = sheet.rows_in(rows).iter().find_map(|r| {
                    let cells = &sheet.cells[r.cells.0 as usize..r.cells.1 as usize];
                    cells.iter().find(|c| {
                        (c.col < t.range.c1 || c.col > t.range.c2)
                            && (c.formula.is_some() || filled(c))
                    })
                });
                if let Some(c) = beside {
                    wrong = Some((
                        format!(
                            "rows of the table \"{name}\" go with the whole row of the sheet, and {} beside it holds something",
                            CellRef::new(c.row, c.col)
                        ),
                        Some(format!(
                            "if that may go as well, take out the rows under \"rows\": {{ \"remove\": \"{}\" }}",
                            a + 1
                        )),
                    ));
                }
            }
            if a < data.r1 || b > data.r2 {
                wrong = Some((
                    format!("the rows hold the header or the totals of the table \"{name}\""),
                    Some("take out rows of data only".into()),
                ));
            } else if whole(&data) {
                wrong = Some((
                    format!("the rows hold all the data of the table \"{name}\""),
                    Some(format!(
                        "write \"tables\": {{ \"{name}\": {{ \"remove\": [\"1:{}\"] }} }}; it keeps an empty row then",
                        data.rows()
                    )),
                ));
            }
        }
        if let Some(r) = pivots.iter().find(|r| hit(r)) {
            let place = range_text(*r);
            wrong = Some((
                format!("the rows hold a part of the pivot table in {place}"),
                None,
            ));
        }
        let arrays = self.arrays.iter().filter(|(k, r)| k.0 == si && hit(r));
        let wide = self.wide.iter().filter(|w| w.0 == si && hit(&w.1));
        for r in arrays.map(|(_, r)| *r).chain(wide.map(|w| w.1)) {
            work += u64::from(r.rows());
            if !whole(&r) {
                wrong = Some((
                    format!(
                        "the rows hold some of the cells {} that one formula fills",
                        range_text(r)
                    ),
                    Some("take out all of its rows, or none".into()),
                ));
            }
        }
        if let Some(c) = inputs.iter().find(|c| c.row >= a && c.row <= b) {
            wrong = Some((format!("a data table puts its inputs into {c}"), None));
        }
        if repeats
            .iter()
            .any(|g| g.sheet == si && g.first <= b && g.last >= a)
        {
            wrong = Some(("rows that are repeated cannot be taken out".into(), None));
        }
        self.work = self.work.saturating_add(work);
        if let Some((message, hint)) = wrong {
            self.err(path, message, hint);
        }
    }

    /// Whether rows can be put in above a row; says so otherwise.
    fn may_part(&mut self, n: &NewRows, pivots: &[Range], repeats: &[Growth]) {
        let (si, at) = (n.sheet, n.at);
        let Some(sheet) = self.sheets[si].as_ref() else {
            return;
        };
        let cut = |r: &Range| r.r1 < at && r.r2 >= at;
        let own = n.table.map(|t| t.0);
        let mut wrong: Option<(String, Option<String>)> = None;
        let mut tables = (self.book.tables.iter().enumerate())
            .filter(|(i, t)| t.sheet == si && cut(&t.range) && Some(*i) != own);
        if let Some((_, t)) = tables.next() {
            let first = t.range.r1 + u32::from(t.header);
            wrong = Some((
                format!("the rows would cut through the table \"{}\"", t.name),
                own.is_none().then(|| {
                    format!(
                        "write \"tables\": {{ \"{}\": {{ \"add\": […], \"before\": {} }} }}",
                        t.name,
                        at.saturating_sub(first) + 1
                    )
                }),
            ));
        }
        if let Some(r) = pivots.iter().find(|r| cut(r)) {
            let place = range_text(*r);
            wrong = Some((
                format!("the rows would cut through the pivot table in {place}"),
                None,
            ));
        }
        let arrays = self
            .arrays
            .iter()
            .filter(|(k, _)| k.0 == si)
            .map(|(_, r)| *r);
        let wide = self.wide.iter().filter(|w| w.0 == si).map(|w| w.1);
        if let Some(r) = arrays.chain(wide).find(|r| cut(r)) {
            let place = range_text(r);
            wrong = Some((
                format!("the rows would cut through the cells {place} that one formula fills"),
                None,
            ));
        }
        if repeats
            .iter()
            .any(|g| g.sheet == si && g.first < at && g.last >= at)
        {
            wrong = Some((
                "the rows would cut through rows that are repeated".into(),
                None,
            ));
        }
        let work = self.arrays.len() + self.wide.len() + self.book.tables.len();
        // Blocks of cells beside the table are torn apart.
        let torn = n.table.is_some_and(|(_, data)| {
            let columns = |row: u32| -> HashSet<u32> {
                let here = Range {
                    r1: row,
                    r2: row,
                    c1: 0,
                    c2: MAX_COLS - 1,
                };
                let rows = sheet.rows_in(here).iter();
                rows.flat_map(|r| sheet.cells_in(r, here.c1, here.c2))
                    .filter(|c| c.formula.is_some() || filled(c))
                    .map(|c| c.col)
                    .filter(|c| *c < data.c1 || *c > data.c2)
                    .collect()
            };
            at > 0 && !columns(at - 1).is_disjoint(&columns(at))
        });
        self.work = self.work.saturating_add(work as u64);
        if let Some((message, hint)) = wrong {
            self.err(&n.path, message, hint);
        } else if torn {
            self.warn(
                &n.path,
                format!("the new rows go through the whole sheet; cells beside the table above and below row {} are apart now", at + 1),
                None,
            );
        }
    }

    /// The new rows of tables as they stand now.
    pub(super) fn rows_between(&self, plan: &Rows) -> Vec<Growth> {
        let mut out = Vec::new();
        for n in &plan.new {
            let (Some((table, _)), Some(ins)) = (n.table, &self.inserted) else {
                continue;
            };
            let t = &self.book.tables[table];
            let start = ins.first_new(n);
            out.push(Growth {
                table,
                repeats: false,
                sheet: n.sheet,
                old: t.range,
                first: t.range.r1 + u32::from(t.header),
                last: t.range.r2 - u32::from(t.totals),
                by: 0,
                start,
                rows: n.by,
                key: n.key.0.clone(),
                path: n.path.clone(),
            });
        }
        out
    }

    /// Writes what the new rows of sheets hold.
    pub(super) fn set_rows(
        &mut self,
        rows: &BTreeMap<String, Vec<EditRows>>,
        plan: &Rows,
        growths: &[Growth],
    ) {
        let Some(ins) = self.inserted.take() else {
            return;
        };
        for n in plan.new.iter().filter(|n| n.table.is_none()) {
            let list = rows.get(&n.key.0).and_then(|l| l.get(n.key.1));
            let Some(EditRows::Insert(new)) = list else {
                continue;
            };
            let start = ins.first_new(n);
            let grown = growths.iter().find(|g| {
                g.sheet == n.sheet && g.start < start + n.by && g.start + g.rows.max(1) > start
            });
            if let Some(g) = grown.filter(|g| !g.repeats && !new.rows.is_empty()) {
                let message = format!("the table \"{}\" grows into these rows", g.key);
                let hint = Some("put them in farther down, or without content".into());
                self.err(&n.path, message, hint);
                continue;
            }
            for (i, row) in new.rows.iter().enumerate() {
                for (col, spec) in row {
                    if matches!(spec, EditCellSpec::Empty) {
                        continue;
                    }
                    let path = format!("{}/insert/{i}/{}", n.path, col_name(*col));
                    let Some(op) = self.spec(spec, &path) else {
                        continue;
                    };
                    let op = ins.adopt(op, n.sheet);
                    self.set((n.sheet, start + i as u32, *col), op);
                }
            }
        }
        self.inserted = Some(ins);
    }

    /// Says which formulas read nothing any more.
    pub(super) fn tell_lost(&mut self, path: &str, lost: &[Key], now: &dyn Fn(Key) -> Key) {
        let left: Vec<Key> = (lost.iter().map(|k| now(*k)))
            .filter(|k| !self.ops.contains_key(k))
            .collect();
        if left.is_empty() {
            return;
        }
        let shown: Vec<String> = left.iter().take(8).map(|k| self.place(*k)).collect();
        let more = match left.len() {
            n @ 9.. => format!(" and {} more", n - 8),
            _ => String::new(),
        };
        self.err(
            path,
            format!(
                "{} formula(s) name cells of which none is left when the rows are taken out (the cells as they stand then): {}{more}",
                left.len(),
                shown.join(", ")
            ),
            Some("give these cells a new content under \"cells\", or empty the rows instead of taking them out".into()),
        );
    }
}
