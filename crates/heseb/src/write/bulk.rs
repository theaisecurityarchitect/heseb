//! Large sheets: most of their cells are written here and not by the writer,
//! which would hold them all a second time.
//!
//! The writer gets the rows with something special in them, and at least one
//! cell of every look. From those the numbers of the looks are read; then the
//! other rows are put between them.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use super::{MARK, Plain, TEXT};
use crate::addr::{CellRef, Range, col_name};
use crate::build::{Content, Plan, PlanCell, PlanSheet, SeriesName};
use crate::edit::patch::{cell_text, number_text};
use crate::formula::Value;
use crate::package::Package;
use crate::xml::attr;

/// From how many cells on a sheet counts as large.
pub(super) const LARGE: usize = 20_000;

/// For each sheet whether a row is written here. Empty for sheets that the
/// writer gets as a whole.
pub(super) struct Bulk {
    rows: Vec<Vec<bool>>,
    plain: Plain,
}

/// Whether a cell is one the writer has to write.
fn special(cell: &PlanCell) -> bool {
    cell.extra.is_some()
        || match &cell.content {
            Content::Rich(_) => true,
            Content::Formula(f) => f.dynamic || as_array(&f.text),
            _ => false,
        }
}

/// Whether the writer may store a formula as a dynamic array because of a
/// newer function or a trimmed range in it. Where it does not, the row costs
/// nothing but memory.
fn as_array(formula: &str) -> bool {
    ["_xlfn.", ".:", ":."].iter().any(|s| formula.contains(s))
}

/// A look as the plan numbers it, and whether it is a plain one in a row or
/// a column with a look.
type Look = (u32, bool);

fn look(plain: &Plain, s: &PlanSheet, at: (u32, u32), cell: &PlanCell) -> Look {
    (cell.style, plain.against(s, at, cell.style))
}

/// Whether the writer gives a cell a look that is not the one of the plan:
/// the only piece of a rich text adds its own.
fn own_look(cell: &PlanCell) -> bool {
    matches!(cell.content, Content::Rich(_))
}

impl Bulk {
    /// Chooses the rows. `large` is from how many cells on a sheet is large.
    pub(super) fn new(plan: &Plan, large: usize) -> Self {
        let mut out: Vec<Vec<bool>> = plan
            .sheets
            .iter()
            .map(|s| {
                if s.cells.len() < large.max(1) {
                    return Vec::new();
                }
                let last = s.cells.keys().next_back().map_or(0, |k| k.0);
                vec![true; last as usize + 1]
            })
            .collect();
        let plain = Plain::new(plan);
        if out.iter().all(Vec::is_empty) {
            return Self { rows: out, plain };
        }
        // The writer looks at what charts and pivot tables name.
        let mut named: Vec<Vec<(u32, u32)>> = vec![Vec::new(); plan.sheets.len()];
        let mut name = |sheet: usize, r1: u32, r2: u32| {
            if !out[sheet].is_empty() {
                named[sheet].push((r1, r2));
            }
        };
        for (si, s) in plan.sheets.iter().enumerate() {
            let newer = s.new_charts.iter().flat_map(|c| &c.series);
            for series in s.charts.iter().flat_map(|c| &c.series).chain(newer) {
                let names = match &series.name {
                    Some(SeriesName::Cell(r)) => Some(*r),
                    _ => None,
                };
                let ranges = [Some(series.values), series.categories, series.sizes, names];
                for r in ranges.into_iter().flatten() {
                    name(r.sheet, r.range.r1, r.range.r2);
                }
            }
            for p in &s.pivots {
                name(p.source.sheet, p.source.range.r1, p.source.range.r1);
            }
            for t in &s.tables {
                name(si, t.range.r1, t.range.r1);
                if t.totals {
                    name(si, t.range.r2, t.range.r2);
                }
            }
            for m in &s.merges {
                name(si, m.r1, m.r2);
            }
            if out[si].is_empty() {
                continue;
            }
            for f in s.cells.values() {
                if let Content::Formula(f) = &f.content {
                    if let Some(r) = f.spill {
                        name(si, r.r1, r.r2);
                    }
                }
            }
        }
        for (rows, mut list) in out.iter_mut().zip(named) {
            list.sort_unstable();
            let mut done = 0usize;
            for (r1, r2) in list {
                let to = (r2 as usize + 1).min(rows.len());
                if let Some(part) = rows.get_mut((r1 as usize).max(done)..to) {
                    part.fill(false);
                }
                done = done.max(to);
            }
        }
        for (rows, s) in out.iter_mut().zip(&plan.sheets) {
            if rows.is_empty() {
                continue;
            }
            for (&(r, _), cell) in &s.cells {
                if special(cell) {
                    rows[r as usize] = false;
                }
            }
            // One cell of every look, and a text, so that there is a table
            // of texts.
            let mut seen: HashSet<Look> = HashSet::new();
            let mut text = false;
            for (&(r, c), cell) in &s.cells {
                let new = !own_look(cell) && seen.insert(look(&plain, s, (r, c), cell));
                let first = !text && matches!(cell.content, Content::Text(_));
                text |= first;
                if new || first {
                    rows[r as usize] = false;
                }
            }
        }
        Self { rows: out, plain }
    }

    /// Whether the writer leaves a row out.
    pub(super) fn has(&self, sheet: usize, row: u32) -> bool {
        let rows = self.rows.get(sheet);
        rows.and_then(|r| r.get(row as usize)).is_some_and(|b| *b)
    }

    pub(super) fn any(&self) -> bool {
        self.rows.iter().flatten().any(|b| *b)
    }

    /// Puts the cells into the file.
    pub(super) fn put(&self, plan: &Plan, pkg: &mut Package<'_>) -> Result<(), String> {
        let mut texts = Texts::read(pkg)?;
        for (si, s) in plan.sheets.iter().enumerate() {
            if !self.rows[si].contains(&true) {
                continue;
            }
            let part = format!("xl/worksheets/sheet{}.xml", si + 1);
            let xml = pkg.read_text(&part)?;
            let new = self.sheet(si, s, &xml, &mut texts)?;
            pkg.write(&part, new.into_bytes());
        }
        texts.write(pkg)
    }

    fn sheet<'p>(
        &self,
        si: usize,
        s: &'p PlanSheet,
        xml: &str,
        texts: &mut Texts<'p>,
    ) -> Result<String, String> {
        let lost = || "a large sheet was written in an unknown form".to_owned();
        let start = xml.find("<sheetData>").ok_or_else(lost)? + "<sheetData>".len();
        let end = xml[start..].find("</sheetData>").ok_or_else(lost)? + start;
        let data = &xml[start..end];
        let looks = looks(s, &self.plain, data, |row| self.has(si, row)).ok_or_else(lost)?;

        let mut out = String::with_capacity(xml.len() + s.cells.len() * 32);
        out.push_str(&size_again(&xml[..start], s).ok_or_else(lost)?);
        let mut rows = Rows(data).peekable();
        let mut cells = s.cells.iter().peekable();
        let mut columns: HashMap<u32, String> = HashMap::new();
        loop {
            // The next row of either.
            while cells.next_if(|c| !self.has(si, c.0.0)).is_some() {}
            let ours = cells.peek().map(|c| c.0.0);
            let theirs = match rows.peek() {
                Some(r) => Some(r.as_ref().ok_or_else(lost)?.row),
                None => None,
            };
            let row = match (ours, theirs) {
                (None, None) => break,
                (a, b) => a.unwrap_or(u32::MAX).min(b.unwrap_or(u32::MAX)),
            };
            let same = |r: &Option<Row<'_>>| r.as_ref().is_some_and(|r| r.row == row);
            let given = rows.next_if(same).flatten();
            if ours != Some(row) {
                // What it says about the columns in use may be wrong now.
                let given = given.ok_or_else(lost)?;
                out.push_str("<row");
                push_attrs(&mut out, given.attrs);
                out.push_str(given.rest);
                continue;
            }
            match &given {
                Some(g) => {
                    out.push_str("<row");
                    push_attrs(&mut out, g.attrs);
                }
                None => {
                    let _ = write!(out, "<row r=\"{}\"", row + 1);
                }
            }
            out.push('>');
            while let Some((&(_, c), cell)) = cells.next_if(|e| e.0.0 == row) {
                let column = columns.entry(c).or_insert_with(|| col_name(c));
                let look = look(&self.plain, s, (row, c), cell);
                let look = looks.get(&look).copied().unwrap_or(0);
                write_cell(&mut out, column, row + 1, look, &cell.content, texts);
            }
            out.push_str("</row>");
        }
        out.push_str(&xml[end..]);
        Ok(out)
    }
}

fn push_attrs(out: &mut String, attrs: &str) {
    match (attrs.find(" spans=\""), attrs) {
        (Some(at), a) => {
            let rest = &a[at + " spans=\"".len()..];
            out.push_str(&a[..at]);
            out.push_str(rest.split_once('"').map_or("", |r| r.1));
        }
        (None, a) => out.push_str(a),
    }
}

/// The numbers of the looks as the writer gave them, from the cells it wrote.
/// In a row that is `ours` it may have put a formula of a table by itself.
fn looks(
    s: &PlanSheet,
    plain: &Plain,
    data: &str,
    ours: impl Fn(u32) -> bool,
) -> Option<HashMap<Look, u32>> {
    let mut out: HashMap<Look, u32> = HashMap::new();
    for (at, _) in data.match_indices("<c ") {
        let tag = data[at + 3..].split('>').next()?.trim_end_matches('/');
        let at = CellRef::parse(&attr(tag, "r")?)?;
        if ours(at.row) {
            continue;
        }
        let at = (at.row, at.col);
        let Some(cell) = s.cells.get(&at).filter(|c| !own_look(c)) else {
            continue;
        };
        let number: u32 = match attr(tag, "s") {
            Some(n) => n.parse().ok()?,
            None => 0,
        };
        if *out.entry(look(plain, s, at, cell)).or_insert(number) != number {
            return None;
        }
    }
    Some(out)
}

/// The beginning of the sheet with the size it has with all the cells.
fn size_again(head: &str, s: &PlanSheet) -> Option<String> {
    let from = head.find("<dimension ref=\"")? + "<dimension ref=\"".len();
    let to = from + head[from..].find('"')?;
    let mut r = Range::parse(&head[from..to])?;
    for &(row, col) in s.cells.keys() {
        r.r1 = r.r1.min(row);
        r.r2 = r.r2.max(row);
        r.c1 = r.c1.min(col);
        r.c2 = r.c2.max(col);
    }
    let size = super::plain_range(&r);
    Some(format!("{}{size}{}", &head[..from], &head[to..]))
}

/// A row as the writer wrote it.
struct Row<'a> {
    row: u32,
    /// Its attributes, with the space before them.
    attrs: &'a str,
    /// The end of the tag and everything after it.
    rest: &'a str,
}

/// The rows of a sheet. `None` for one in an unknown form.
struct Rows<'a>(&'a str);

impl<'a> Iterator for Rows<'a> {
    type Item = Option<Row<'a>>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.0.is_empty() {
            return None;
        }
        let mut read = || {
            let body = self.0.strip_prefix("<row")?;
            let tag = body.find('>')?;
            let empty = body[..tag].ends_with('/');
            let attrs = &body[..tag - usize::from(empty)];
            let end = if empty {
                tag + 1
            } else {
                tag + body[tag..].find("</row>")? + "</row>".len()
            };
            let row: u32 = attr(attrs, "r")?.parse().ok()?;
            self.0 = &body[end..];
            Some(Row {
                row: row.checked_sub(1)?,
                attrs,
                rest: &body[attrs.len()..end],
            })
        };
        let row = read();
        if row.is_none() {
            self.0 = "";
        }
        Some(row)
    }
}

/// The table of the texts of all sheets.
struct Texts<'p> {
    xml: String,
    /// Where the table begins, after its tag, and what the tag said: how
    /// many cells hold a text, and how many texts there are.
    start: usize,
    cells: u64,
    given: u32,
    ours: HashMap<&'p str, u32>,
    more: String,
}

const TEXTS: &str = "xl/sharedStrings.xml";

impl<'p> Texts<'p> {
    fn read(pkg: &mut Package<'_>) -> Result<Self, String> {
        let mut out = Self {
            xml: String::new(),
            start: 0,
            cells: 0,
            given: 0,
            ours: HashMap::new(),
            more: String::new(),
        };
        if !pkg.has(TEXTS) {
            // Then no sheet has a text.
            return Ok(out);
        }
        out.xml = pkg.read_text(TEXTS)?;
        let mut read = || {
            let at = out.xml.find("<sst ")?;
            let end = at + out.xml[at..].find('>')?;
            let tag = &out.xml[at + 5..end];
            out.cells = attr(tag, "count")?.parse().ok()?;
            out.given = attr(tag, "uniqueCount")?.parse().ok()?;
            out.start = end + 1;
            Some(())
        };
        read().ok_or("the texts were written in an unknown form")?;
        Ok(out)
    }

    /// The number of a text.
    fn number(&mut self, text: &'p str) -> u32 {
        self.cells += 1;
        let next = self.given + self.ours.len() as u32;
        let more = &mut self.more;
        *self.ours.entry(text).or_insert_with(|| {
            let edge = |c: char| matches!(c, ' ' | '\t' | '\n');
            let keep = text.starts_with(edge) || text.ends_with(edge);
            let space = if keep { " xml:space=\"preserve\"" } else { "" };
            let _ = write!(more, "<si><t{space}>{}</t></si>", cell_text(text));
            next
        })
    }

    fn write(self, pkg: &mut Package<'_>) -> Result<(), String> {
        if self.ours.is_empty() {
            return Ok(());
        }
        let body = self.xml[self.start..].strip_suffix("</sst>");
        let body = body.ok_or("the texts were written in an unknown form")?;
        let out = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<sst xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" count=\"{}\" uniqueCount=\"{}\">{body}{}</sst>",
            self.cells,
            u64::from(self.given) + self.ours.len() as u64,
            self.more
        );
        pkg.write(TEXTS, out.into_bytes());
        Ok(())
    }
}

/// Writes a cell as the writer does.
fn write_cell<'p>(
    out: &mut String,
    column: &str,
    row: u32,
    look: u32,
    content: &'p Content,
    texts: &mut Texts<'p>,
) {
    if matches!(content, Content::Blank) && look == 0 {
        return;
    }
    let _ = write!(out, "<c r=\"{column}{row}\"");
    if look > 0 {
        let _ = write!(out, " s=\"{look}\"");
    }
    if matches!(content, Content::Blank) {
        out.push_str("/>");
        return;
    }
    let mut value = |out: &mut String, v: &'p Value| match v {
        Value::Num(n) => {
            let _ = write!(out, "><v>{}</v>", number_text(*n));
        }
        Value::Text(t) => {
            let _ = write!(out, " t=\"s\"><v>{}</v>", texts.number(t));
        }
        Value::Bool(b) => {
            let _ = write!(out, " t=\"b\"><v>{}</v>", u8::from(*b));
        }
        Value::Err(k) => {
            let _ = write!(out, " t=\"e\"><v>{}</v>", k.stored());
        }
        _ => out.push('>'),
    };
    match content {
        Content::Number(n) => {
            let _ = write!(out, "><v>{}</v>", number_text(*n));
        }
        Content::Bool(b) => {
            let _ = write!(out, " t=\"b\"><v>{}</v>", u8::from(*b));
        }
        Content::Error(k) => {
            let _ = write!(out, " t=\"e\"><v>{}</v>", k.stored());
        }
        Content::Text(t) => {
            let _ = write!(out, " t=\"s\"><v>{}</v>", texts.number(t));
        }
        Content::Spilled(v) => value(out, v),
        Content::Formula(f) => {
            let (kind, result) = match &f.result {
                None => ("", None),
                Some(Value::Num(n)) => ("", Some(number_text(*n))),
                // What begins like a mark gets one, which is taken away later.
                Some(Value::Text(t)) if t.starts_with(MARK) => {
                    (" t=\"str\"", Some(format!("{MARK}{TEXT}{}", cell_text(t))))
                }
                Some(Value::Text(t)) => (" t=\"str\"", Some(cell_text(t))),
                Some(Value::Bool(b)) => (" t=\"b\"", Some(u8::from(*b).to_string())),
                Some(Value::Err(k)) => (" t=\"e\"", Some(k.stored().to_owned())),
                Some(_) => ("", Some("0".to_owned())),
            };
            let _ = write!(out, "{kind}><f>{}</f>", cell_text(&f.text));
            if let Some(v) = result {
                let _ = write!(out, "<v>{v}</v>");
            }
        }
        // The writer writes these.
        Content::Blank | Content::Rich(_) => out.push('>'),
    }
    out.push_str("</c>");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Limits;
    use crate::package::PackageLimits;
    use std::collections::BTreeMap;

    /// The parts of a file, with the texts in the cells and without what
    /// may differ.
    fn read(bytes: &[u8]) -> BTreeMap<String, String> {
        let mut pkg = Package::open(bytes, &PackageLimits::default()).expect("a package");
        let names: Vec<String> = pkg.names().map(str::to_owned).collect();
        let mut parts = BTreeMap::new();
        for n in names.into_iter().filter(|n| !n.ends_with(".png")) {
            let text = pkg.read_text(&n).expect("a part");
            parts.insert(n, text);
        }
        let texts: Vec<String> = parts
            .remove(TEXTS)
            .unwrap_or_default()
            .split("<si>")
            .skip(1)
            .map(|t| t.replace("</sst>", ""))
            .collect();
        for (name, xml) in &mut parts {
            if !name.starts_with("xl/worksheets/sheet") {
                continue;
            }
            let mut out = String::new();
            for (i, piece) in xml.split(" t=\"s\"><v>").enumerate() {
                if i == 0 {
                    out.push_str(piece);
                    continue;
                }
                let (n, rest) = piece.split_once('<').expect("a number");
                out.push_str(&texts[n.parse::<usize>().expect("a number")]);
                out.push('<');
                out.push_str(rest);
            }
            let mut rows = out.split(" spans=\"");
            let mut bare = rows.next().unwrap_or_default().to_owned();
            for r in rows {
                bare.push_str(r.split_once('"').expect("an end").1);
            }
            *xml = bare;
        }
        parts
    }

    fn same(json: &str, files: &crate::Files) -> usize {
        let plan = crate::plan_with_files(json, files, &Limits::default());
        let plan = plan.unwrap_or_else(|e| panic!("{e}"));
        let bulk = Bulk::new(&plan, 1);
        let all = super::super::write_from(&plan, usize::MAX).expect("written");
        let ours = super::super::write_from(&plan, 1).expect("written");
        let (a, b) = (read(&all), read(&ours));
        assert!(a.keys().eq(b.keys()));
        for (k, v) in &a {
            assert_eq!(v, &b[k], "{k}");
        }
        bulk.rows.iter().flatten().filter(|b| **b).count()
    }

    #[test]
    fn both_ways_give_the_same_file() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");
        let mut files = crate::Files::new();
        let logo = std::fs::read(format!("{root}/logo.png")).expect("a picture");
        files.insert("logo.png", logo);
        let mut rows = 0;
        for e in std::fs::read_dir(root).expect("examples").flatten() {
            if e.path().extension().is_some_and(|x| x == "json") {
                rows += same(&std::fs::read_to_string(e.path()).expect("JSON"), &files);
            }
        }
        assert!(rows > 30, "{rows}");
        let lines = (0..60)
            .map(|i| {
                format!(
                    r#"[{i}, "text {}", {{ "formula": "=A{}*2" }}, {{ "formula": "=IF(A{}>9,\"a&b\",\"\")" }}, {{ "value": {i}.5, "bold": true }}, true, {{ "formula": "=1/0" }}, {{ "formula": "=A1>3" }}]"#,
                    i % 7,
                    i + 1,
                    i + 1
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let json = format!(
            r##"{{ "heseb": 1, "sheets": [
            {{ "name": "S", "rows": [{lines}], "cells": {{
                "K1": {{ "formula": "=SEQUENCE(3)" }}, "K30:K40": {{ "fill": "#ff0000" }},
                "L50": {{ "value": "x", "note": "n" }}, "L51": {{ "value": " edge " }}, "L52": {{ "value": "_x0041_ <&>" }},
                "L53": {{ "error": "#N/A" }}, "L54": {{ "rich": ["a", {{ "text": "b", "bold": true }}] }},
                "M55": {{ "formula": "=INDIRECT(\"P!A1\")" }}, "L56": 1e18,
                "O1": {{ "rich": [{{ "text": "b", "bold": true, "color": "red" }}] }}, "O2:O30": 1,
                "A61:A64": {{ "value": 1, "bold": false }}, "Q61:Q64": {{ "value": 1, "bold": false }},
                "P1:P9": {{ "value": 2, "italic": false }}, "P62": {{ "italic": false }},
                "Q1": {{ "formula": "=SUM(UNIQUE(A1:A9))" }}, "Q2": {{ "formula": "=COUNT(SORT(A1:A9))" }},
                "Q3": {{ "formula": "=\"\\u{{10FFFD}}1abc\"" }}, "Q4": {{ "formula": "=\"\\u{{10FFFD}}0\"" }}, "L57": 0.1, "L58": -1.5e-9 }},
              "row_heights": {{ "20": 40, "45": 30, "80": 12 }},
              "columns": {{ "A": {{ "bold": true }}, "P": {{ "italic": true }} }},
              "merge": ["N3:N6"] }},
            {{ "name": "P", "rows": [["only", "texts"], ["text 1", "y"], ["text 1", "y"], ["z", "y"]] }},
            {{ "name": "N", "rows": [[1], [2], [3]] }}] }}"##
        );
        assert!(same(&json, &files) > 45);
        // Not a text anywhere.
        let json = r#"{ "heseb": 1, "sheets": [{ "name": "N", "rows": [[1], [2], [3]] }] }"#;
        assert_eq!(same(json, &files), 2);
    }
}
