//! Rows of a sheet repeated for every entry of a list, as `each` does in a
//! description.
//!
//! The rows take part in everything tables do that grow: the new ones are put
//! in below, and what names all the rows of the block by place takes in the
//! new ones as well.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use medu_template::Filler;
use serde_json::{Value as Json, json};

use super::fill::Filled;
use super::grow::{self, Growth, range_text};
use super::patch::{self, cell_again, copy_attrs};
use super::rows::EditRows;
use super::styles::StyleBook;
use super::{Body, Key, MAX_NEW_BYTES, MAX_WORK, SetOp, Source, Work, esc, shared_formulas, shift};
use crate::addr::{CellRef, MAX_COLS, MAX_ROWS, Range};
use crate::book::SheetData;
use crate::decode::{Cx, Decode, Defs, suggest};
use crate::formula::ast::{AreaKind, Expr};

/// The most rows of one block.
const MAX_BLOCK: u32 = 1000;

/// Rows of a sheet to repeat.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EditRepeat {
    /// The rows, such as "5" or "5:6".
    pub at: String,
    /// The list, as a path into the data.
    pub list: String,
    /// The name of the entry in the placeholders of the rows.
    pub entry: String,
    /// The name of a counter that begins at 1.
    pub index: Option<String>,
}

const KEYS: [&str; 4] = ["at", "in", "as", "index"];

impl Decode for EditRepeat {
    fn decode(v: &Json, cx: &mut Cx) -> Option<Self> {
        let Json::Object(map) = v else {
            cx.expected("rows to repeat: { at, in, as, index }", v);
            return None;
        };
        let mut out = Self {
            entry: "item".into(),
            ..Self::default()
        };
        for (k, v) in map {
            cx.key(k, |cx| {
                if !KEYS.contains(&k.as_str()) {
                    let message = format!("unknown property \"{k}\" in rows to repeat");
                    cx.error(message, suggest(k, &KEYS));
                    return;
                }
                let text = match v {
                    Json::Number(n) if k == "at" => Some(n.to_string()),
                    v => String::decode(v, cx),
                };
                let Some(text) = text else {
                    return;
                };
                let name = !text.is_empty()
                    && !text.starts_with(|c: char| c.is_ascii_digit())
                    && text.chars().all(|c| c.is_alphanumeric() || c == '_');
                if matches!(k.as_str(), "as" | "index") && !name {
                    cx.error(
                        format!("\"{text}\" is not a name"),
                        Some("a name has letters, digits and \"_\", such as \"it\"".into()),
                    );
                    return;
                }
                match k.as_str() {
                    "at" => out.at = text,
                    "in" => out.list = text,
                    "as" => out.entry = text,
                    _ => out.index = Some(text),
                }
            });
        }
        for (k, v) in [("at", &out.at), ("in", &out.list)] {
            if !map.contains_key(k) {
                cx.error(format!("rows to repeat need the property \"{k}\""), None);
                return None;
            }
            if v.is_empty() {
                return None;
            }
        }
        Some(out)
    }

    fn schema(_: &mut Defs) -> Json {
        json!({
            "description": "Rows of a sheet to repeat for every entry of a list: { \"at\": \"5\", \"in\": \"items\", \"as\": \"it\", \"index\": \"n\" }. Their cells hold placeholders such as {{it.price}}.",
            "type": "object",
            "properties": {
                "at": { "description": "The rows, such as 5 or \"5:6\".", "type": ["string", "integer"] },
                "in": { "description": "The list in the data, such as \"order.items\".", "type": "string" },
                "as": { "description": "The name of the entry in the placeholders. By default \"item\".", "type": "string" },
                "index": { "description": "The name of a counter that begins at 1.", "type": "string" }
            },
            "required": ["at", "in"],
            "additionalProperties": false
        })
    }
}

/// Rows to repeat, with the list they are repeated for.
pub(super) struct Repeat {
    sheet: usize,
    /// The rows in the file as it was handed in.
    first: u32,
    last: u32,
    list: Vec<Json>,
    entry: String,
    index: Option<String>,
    path: String,
}

impl Repeat {
    const fn height(&self) -> u32 {
        self.last - self.first + 1
    }
}

pub(super) fn rows_of(at: &str) -> Option<(u32, u32)> {
    let row = |s: &str| {
        let s = s.trim();
        s.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| s.parse::<u32>().ok())
            .flatten()
            .filter(|r| (1..=MAX_ROWS).contains(r))
            .map(|r| r - 1)
    };
    match at.split_once(':') {
        Some((a, b)) => row(a).zip(row(b)).filter(|(a, b)| a <= b),
        None => row(at).map(|r| (r, r)),
    }
}

impl Work<'_, '_> {
    /// Reads which rows are repeated, and looks whether they can be.
    pub(super) fn repeats(
        &mut self,
        rows: &BTreeMap<String, Vec<EditRows>>,
        filler: &mut Filler,
    ) -> Result<Vec<Repeat>, String> {
        let mut out: Vec<Repeat> = Vec::new();
        for (name, list) in rows {
            let path = format!("/rows/{}", esc(name));
            let Some(si) = self.book.sheet_by_name(name) else {
                let names: Vec<&str> = self.book.sheets.iter().map(|s| s.name.as_str()).collect();
                let hint = suggest(name, &names)
                    .or_else(|| Some(format!("the workbook has the sheets {}", names.join(", "))));
                self.err(&path, format!("the workbook has no sheet \"{name}\""), hint);
                continue;
            };
            if self.sheets[si].is_none() {
                self.err(&path, format!("\"{name}\" is not a sheet of cells"), None);
                continue;
            }
            let pivots = self.pivots_on(si)?;
            // Which of the rows are taken, by their first one.
            let mut taken: BTreeMap<u32, usize> = BTreeMap::new();
            for (i, r) in list.iter().enumerate() {
                let EditRows::Repeat(r) = r else {
                    continue;
                };
                if self.problems.len() >= 100 {
                    return Ok(out);
                }
                let path = format!("{path}/{i}");
                let block = rows_of(&r.at).filter(|(a, b)| b - a < MAX_BLOCK);
                let Some((first, last)) = block else {
                    self.err(
                        &format!("{path}/at"),
                        format!("\"{}\" does not name rows to repeat", r.at),
                        Some(format!("write \"5\" or \"5:6\", up to {MAX_BLOCK} rows")),
                    );
                    continue;
                };
                if let Some(what) = self.in_the_way(si, first, last, &pivots) {
                    self.err(&path, what.0, what.1);
                    continue;
                }
                let before = taken.range(..=last).next_back().map(|(_, i)| &out[*i]);
                if let Some(o) = before.filter(|o| o.last >= first) {
                    let message = format!("its rows are those of {} as well", o.path);
                    self.err(&path, message, None);
                    continue;
                }
                let list = match filler.value(&r.list, &format!("{path}/in"), &[]) {
                    Ok(Json::Array(list)) => list,
                    Ok(v) => {
                        self.err(
                            &format!("{path}/in"),
                            format!("expected a list, found {}", crate::decode::describe(&v)),
                            None,
                        );
                        continue;
                    }
                    Err(e) => {
                        self.wrong(e);
                        continue;
                    }
                };
                let one = Repeat {
                    sheet: si,
                    first,
                    last,
                    list,
                    entry: r.entry.clone(),
                    index: r.index.clone(),
                    path: path.clone(),
                };
                if let Some(message) = self.too_many(&one) {
                    self.err(&path, message, None);
                    continue;
                }
                taken.insert(first, out.len());
                out.push(one);
            }
        }
        Ok(out)
    }

    /// What keeps rows from being repeated, and what helps.
    fn in_the_way(
        &self,
        si: usize,
        first: u32,
        last: u32,
        pivots: &[Range],
    ) -> Option<(String, Option<String>)> {
        let sheet = self.sheets[si].as_ref()?;
        let hit = |r: &Range| r.r1 <= last && r.r2 >= first;
        if let Some(t) = self
            .book
            .tables
            .iter()
            .find(|t| t.sheet == si && hit(&t.range))
        {
            return Some((
                format!("the rows hold a part of the table \"{}\"", t.name),
                Some("give the table its rows under \"tables\"".into()),
            ));
        }
        if let Some(r) = pivots.iter().find(|r| hit(r)) {
            return Some((
                format!(
                    "the rows hold a part of the pivot table in {}",
                    range_text(*r)
                ),
                None,
            ));
        }
        let arrays = self.arrays.iter().filter(|(k, _)| k.0 == si);
        let arrays = arrays.map(|(_, r)| *r).filter(|r| r.area() > 1);
        let wide = self.wide.iter().filter(|w| w.0 == si).map(|w| w.1);
        if let Some(r) = arrays.chain(wide).find(|r| hit(r)) {
            return Some((
                format!(
                    "the rows hold some of the cells {} that one formula fills",
                    range_text(r)
                ),
                None,
            ));
        }
        sheet
            .merges
            .iter()
            .find(|m| hit(m) && (m.r1 < first || m.r2 > last))
            .map(|m| {
                (
                    format!("the rows cut through the merged cells {}", range_text(*m)),
                    Some("repeat all the rows of the merged cells together".into()),
                )
            })
    }

    /// Whether a list is too long for a sheet or for the limits.
    fn too_many(&self, r: &Repeat) -> Option<String> {
        let sheet = self.sheets[r.sheet].as_ref()?;
        let (n, h) = (r.list.len() as u64, u64::from(r.height()));
        if u64::from(r.first) + n * h > u64::from(MAX_ROWS) {
            return Some(format!(
                "repeated {n} times the rows would end below row {MAX_ROWS}, the last row of a sheet"
            ));
        }
        let block = Range {
            r1: r.first,
            c1: 0,
            r2: r.last,
            c2: MAX_COLS - 1,
        };
        let (mut cells, mut bytes) = (0u64, 0u64);
        for row in sheet.rows_in(block) {
            cells += u64::from(row.cells.1 - row.cells.0);
            bytes += u64::from(row.span.1 - row.span.0);
        }
        if (cells + h).saturating_mul(n) > self.limits.cells {
            let limit = self.limits.cells;
            return Some(format!("the repeated rows have more than {limit} cells"));
        }
        if (bytes + 64 * h).saturating_mul(n) > MAX_NEW_BYTES as u64 {
            return Some(format!(
                "the repeated rows have more than {MAX_NEW_BYTES} bytes"
            ));
        }
        None
    }

    /// The rows that are repeated as tables that grow, where they stand now.
    pub(super) fn repeated(&self, repeats: &[Repeat]) -> Vec<Growth> {
        let place = |r: &Repeat| {
            let first = self
                .inserted
                .as_ref()
                .map_or(r.first, |i| i.row(r.sheet, r.first));
            let last = first + r.height() - 1;
            let by = (r.list.len() as u32).saturating_sub(1) * r.height();
            Growth {
                table: usize::MAX,
                repeats: true,
                sheet: r.sheet,
                old: Range {
                    r1: first,
                    c1: 0,
                    r2: last,
                    c2: MAX_COLS - 1,
                },
                first,
                last,
                by,
                start: first,
                rows: r.height() + by,
                key: String::new(),
                path: r.path.clone(),
            }
        };
        repeats.iter().map(place).collect()
    }

    /// Writes the new rows with the looks, heights, merged cells and fixed
    /// content of the rows they repeat.
    pub(super) fn copy_rows(&mut self, growths: &[Growth]) -> Result<(), String> {
        let mut by_sheet: BTreeMap<usize, Vec<&Growth>> = BTreeMap::new();
        for g in growths.iter().filter(|g| g.repeats && g.by > 0) {
            by_sheet.entry(g.sheet).or_default().push(g);
        }
        if by_sheet.is_empty() {
            return Ok(());
        }
        for (si, mut list) in by_sheet {
            let Some(sheet) = self.sheets[si].as_ref() else {
                continue;
            };
            let p = sheet.prefix.as_str();
            list.sort_by_key(|g| g.first);
            let end = match sheet.data {
                SheetData::Open(_, end) => end,
                // Without any row there is nothing to repeat.
                SheetData::Empty(..) => continue,
            };
            let mut out = String::new();
            let mut merges = String::new();
            let mut merged = 0usize;
            let mut copied = 0usize;
            for g in list {
                let next = sheet.rows.partition_point(|r| r.row <= g.last);
                let at = sheet.rows.get(next).map_or(end, |r| r.span.0) as usize;
                out.push_str(&sheet.text[copied..at]);
                copied = at;
                let rows = sheet.rows_in(g.old);
                let height = g.last - g.first + 1;
                let boxes: Vec<&Range> = sheet
                    .merges
                    .iter()
                    .filter(|m| m.r1 >= g.first && m.r2 <= g.last)
                    .collect();
                for down in (height..=g.by).step_by(height as usize) {
                    for row in rows {
                        let to = row.row + down;
                        out.push_str(&format!("<{p}row r=\"{}\"", to + 1));
                        copy_attrs(&mut out, sheet.slice(row.attrs), &["r", "spans"]);
                        out.push('>');
                        for c in &sheet.cells[row.cells.0 as usize..row.cells.1 as usize] {
                            let at = CellRef::new(to, c.col);
                            if c.formula.is_none() && !self.asks(sheet, c) {
                                out.push_str(&cell_again(sheet, c, at, None));
                            } else if let Some(s) = c.style {
                                out.push_str(&format!("<{p}c r=\"{at}\" s=\"{s}\"/>"));
                            }
                        }
                        out.push_str(&format!("</{p}row>"));
                    }
                    for m in &boxes {
                        let to = Range {
                            r1: m.r1 + down,
                            r2: m.r2 + down,
                            ..**m
                        };
                        merges.push_str(&format!("<{p}mergeCell ref=\"{}\"/>", range_text(to)));
                        merged += 1;
                    }
                    if out.len() + merges.len() > 2 * MAX_NEW_BYTES + sheet.text.len() {
                        return Err("the repeated rows are too long".into());
                    }
                }
            }
            out.push_str(&sheet.text[copied..]);
            if merged > 0 {
                let last = patch::after_last(&out, 2, "mergeCell").map_err(|e| e.to_string())?;
                if let Some(at) = last {
                    out.insert_str(at, &merges);
                    let count = (sheet.merges.len() + merged).to_string();
                    let set = [("count", count.as_str())];
                    let new = patch::set_attributes(&out, 1, "mergeCells", &set)
                        .map_err(|e| e.to_string())?;
                    out = new.unwrap_or(out);
                }
            }
            let cells = sheet.cells.len();
            let part = self.book.sheets[si].part.clone();
            self.book.pkg.write(&part, out.into_bytes());
            self.sheets[si] = Some(self.book.sheet_again(si, cells)?);
        }
        self.members.clear();
        self.arrays.clear();
        self.wide.clear();
        self.index_arrays()
    }

    /// Fills the repeated rows, each copy with its entry.
    pub(super) fn fill_rows(
        &mut self,
        repeats: &[Repeat],
        growths: &[Growth],
        filler: &mut Filler,
        styles: &mut StyleBook,
    ) -> Result<(), String> {
        let mut filled = Filled::new(self)?;
        let mut braces: Vec<Key> = Vec::new();
        let mut masters = HashMap::new();
        let growths = growths.iter().filter(|g| g.repeats);
        for (r, g) in repeats.iter().zip(growths) {
            let (mut texts, mut formulas, mut others) = (Vec::new(), Vec::new(), Vec::new());
            // Formulas whose texts are filled, for each copy anew.
            let mut own: Vec<(Key, Option<Expr>, Source)> = Vec::new();
            {
                let Some(sheet) = self.sheets[r.sheet].as_ref() else {
                    continue;
                };
                let masters = masters
                    .entry(r.sheet)
                    .or_insert_with(|| shared_formulas(sheet));
                for c in sheet
                    .rows_in(g.old)
                    .iter()
                    .flat_map(|row| &sheet.cells[row.cells.0 as usize..row.cells.1 as usize])
                {
                    let key = (r.sheet, c.row, c.col);
                    if let Some(f) = &c.formula {
                        let source = super::fill::source_of(sheet, c, key);
                        let e = grow::formula_of(c, masters);
                        let mut asks = false;
                        if let Some(e) = &e {
                            e.walk(|e| asks |= matches!(e, Expr::Str(s) if s.contains("{{")));
                        }
                        if asks {
                            own.push((key, e, source));
                        } else {
                            if f.text.contains("{{") {
                                braces.push(key);
                            }
                            formulas.push((key, e, source));
                        }
                    } else if let Some(found) = self.found(r.sheet, sheet, c) {
                        texts.push(found);
                    } else if grow::filled(c) {
                        others.push(key);
                    }
                }
            }
            if r.list.is_empty() {
                let texts = texts.into_iter().map(|f| f.key);
                let formulas = formulas.into_iter().chain(own).map(|f| f.0);
                for key in texts.chain(formulas).chain(others) {
                    self.set(key, plain(Body::Blank, &r.path));
                }
                self.warn(
                    &r.path,
                    "the list has no entries; the rows are left empty",
                    None,
                );
                continue;
            }
            self.formulas_down(r, g, formulas);
            let mut steps = 0u64;
            for e in own.iter().filter_map(|o| o.1.as_ref()) {
                e.walk(|_| steps += 1);
            }
            self.work = self.work.saturating_add(steps * r.list.len() as u64);
            if self.work > MAX_WORK {
                return Err("the formulas of the rows are too long to repeat that often".into());
            }
            let numbers: Vec<Json> = (1..=r.list.len()).map(Json::from).collect();
            for (n, entry) in r.list.iter().enumerate() {
                let mut names: Vec<(&str, &Json)> = vec![(&r.entry, entry)];
                if let Some(index) = &r.index {
                    names.push((index, &numbers[n]));
                }
                for (key, e, source) in &own {
                    let (si, row, col) = *key;
                    let was = CellRef::new(row - g.first + r.first, col);
                    let path = format!("{}/{was}/{n}", r.path);
                    let down = n as u32 * r.height();
                    let Some(e) = e.as_ref().and_then(|e| shift(e, i64::from(down), 0)) else {
                        let message = format!(
                            "repeated, the formula in {} would point outside the sheet",
                            self.place(*key)
                        );
                        self.err(&path, message, None);
                        continue;
                    };
                    let to = ((si, row + down, col), *source);
                    self.fill_copied(filler, &e, &names, to, &path);
                }
                for f in &texts {
                    if self.problems.len() >= 100 {
                        return Ok(());
                    }
                    let (si, row, col) = f.key;
                    let was = CellRef::new(row - g.first + r.first, col);
                    let path = format!("{}/{was}/{n}", r.path);
                    let to = (si, row + n as u32 * r.height(), col);
                    self.fill_cell(filler, &names, f, to, &path, &mut filled, styles)?;
                }
            }
        }
        self.tell_braces(&braces, "/rows");
        self.finish_filled(filled)
    }

    /// Carries the formulas of rows on to their copies.
    fn formulas_down(
        &mut self,
        r: &Repeat,
        g: &Growth,
        formulas: Vec<(Key, Option<Expr>, Source)>,
    ) {
        let mut outside: Option<(Key, String)> = None;
        if r.list.len() < 2 {
            return;
        }
        for (key, e, source) in formulas {
            let Some(e) = e else {
                let message = format!("Heseb cannot repeat the formula in {}", self.place(key));
                self.err(&r.path, message, None);
                continue;
            };
            let mut size = 0u64;
            e.walk(|e| {
                size += 1;
                let Expr::Ref(a) = e else {
                    return;
                };
                let (a, rows) = (a.area, a.area.range);
                // The row right above is that of the entry before.
                let near = rows.r1 + 1 >= g.first && rows.r2 <= g.last;
                let loose = matches!(a.kind, AreaKind::Cell | AreaKind::Range)
                    && !(a.abs[1] && (a.kind == AreaKind::Cell || a.abs[3]));
                if loose && !near && outside.is_none() {
                    outside = Some((key, range_text(rows)));
                }
            });
            self.work = self.work.saturating_add(size * r.list.len() as u64);
            if self.work > MAX_WORK {
                self.err(
                    &r.path,
                    "the formulas of the rows are too long to repeat that often",
                    None,
                );
                return;
            }
            for n in 1..r.list.len() as u32 {
                let down = n * r.height();
                let Some(moved) = shift(&e, i64::from(down), 0) else {
                    let message = format!(
                        "repeated, the formula in {} would point outside the sheet",
                        self.place(key)
                    );
                    self.err(&r.path, message, None);
                    break;
                };
                let mut op = plain(Body::Formula(Arc::new(moved)), &r.path);
                op.from = Some(source);
                self.set((key.0, key.1 + down, key.2), op);
            }
        }
        if let Some((key, what)) = outside {
            let place = self.place(key);
            self.warn(
                &r.path,
                format!("the formula in {place} names {what}, outside of the repeated rows and without \"$\"; in each copy it names cells farther down"),
                Some("fix the rows with \"$\", such as B$1, if all copies mean the same cells".into()),
            );
        }
    }
}

fn plain(body: Body, path: &str) -> SetOp {
    SetOp {
        body,
        date: None,
        path: Arc::from(path),
        look: None,
        props: None,
        from: None,
    }
}

/// Filled texts that are to join the shared ones, with their index.
pub(super) type Added = HashMap<String, usize>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_as_they_are_written() {
        assert_eq!(rows_of("5"), Some((4, 4)));
        assert_eq!(rows_of(" 5 : 6 "), Some((4, 5)));
        for bad in ["", "0", "6:5", "A5", "5:", "+5", "1048577", "99999999999"] {
            assert_eq!(rows_of(bad), None, "{bad}");
        }
    }
}
