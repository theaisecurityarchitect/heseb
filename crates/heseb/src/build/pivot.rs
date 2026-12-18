//! Pivot tables: what they sum up and where they stand.
//!
//! The file says what a pivot table is made of, and holds its numbers. Excel
//! works out its content again when it opens the file, so Heseb checks all
//! it can before: the fields exist, and the place the table will need is
//! free.

use super::*;
use crate::model::{Pivot, PivotFunction, PivotLayout};

/// A field a pivot table sums up.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanPivotValue {
    /// The header of the column in the source.
    pub field: String,
    /// How it is summed up.
    pub function: PivotFunction,
    /// The heading shown.
    pub name: Option<String>,
    /// The number format as a format code.
    pub format: Option<String>,
}

/// A checked pivot table.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanPivot {
    /// The name Excel gives it: PivotTable1, PivotTable2 and so on.
    pub name: String,
    /// The cell of its top left corner.
    pub at: CellRef,
    /// The cells it sums up, with the header row.
    pub source: ChartRange,
    /// The headers of the source, in the order of its columns.
    pub fields: Vec<String>,
    /// The fields down the side.
    pub rows: Vec<String>,
    /// The fields across the top.
    pub columns: Vec<String>,
    /// The fields that filter the whole table.
    pub filters: Vec<String>,
    /// The fields summed up.
    pub values: Vec<PlanPivotValue>,
    /// The look: the tone (`Light`, `Medium`, `Dark`) and its number;
    /// `Some(None)` for no look, `None` for Excel's usual one.
    pub style: Option<Option<(char, u8)>>,
    /// How the row fields are laid out.
    pub layout: PivotLayout,
    /// Whether each row ends with a total.
    pub row_totals: bool,
    /// Whether each column ends with a total.
    pub column_totals: bool,
    /// The cells it may come to fill, at the most.
    pub room: Range,
    /// The cells it fills, without its filters. `None` if its numbers were
    /// not worked out here.
    pub body: Option<Range>,
}

/// The most fields of a kind in a pivot table.
const MAX_FIELDS: usize = 64;

/// The look of a pivot table from a word such as "medium4".
fn pivot_style(s: &str) -> Option<Option<(char, u8)>> {
    let lower = s.trim().to_ascii_lowercase();
    if lower == "none" {
        return Some(None);
    }
    for (word, tone) in [("light", 'L'), ("medium", 'M'), ("dark", 'D')] {
        if let Some(n) = lower.strip_prefix(word) {
            let n: u8 = n.trim_start_matches(['-', ' ']).parse().ok()?;
            return (1..=28).contains(&n).then_some(Some((tone, n)));
        }
    }
    None
}

impl Builder<'_> {
    /// The text a cell shows, for a header or a label.
    pub(super) fn shown(&self, sheet: usize, row: u32, col: u32) -> String {
        match self.sheets[sheet].cells.get(&(row, col)) {
            Some(cell) => {
                let style = &self.styles[cell.style as usize];
                display_text(&cell.content, style, &self.fmt)
            }
            None => String::new(),
        }
    }

    fn pivot_field(&mut self, name: &str, fields: &[String], path: &str) -> Option<usize> {
        let wanted = name.trim().to_lowercase();
        let found = fields.iter().position(|f| f.to_lowercase() == wanted);
        if found.is_none() {
            let names: Vec<&str> = fields.iter().map(String::as_str).collect();
            let hint = suggest(name, &names)
                .or_else(|| Some(format!("the source has the columns {}", names.join(", "))));
            self.err(path, format!("the source has no column \"{name}\""), hint);
        }
        found
    }

    fn pivot(&mut self, si: usize, p: &Pivot, path: &str, number: usize) -> Option<PlanPivot> {
        let at = self.origin(p.at.as_deref(), &format!("{path}/at"))?;
        let sp = format!("{path}/source");
        let source = self.area(&p.source, si, &sp, true)?;
        let r = source.range;
        if r.rows() < 2 {
            self.err(
                &sp,
                format!("\"{}\" has no rows under its header", p.source),
                Some("a pivot table sums up a header row and at least one row of data".into()),
            );
            return None;
        }
        if r.cols() > 16_384 || r.r2 >= self.sheets[source.sheet].used_rows.max(1) + 1_000_000 {
            return None;
        }
        // The headers: every column needs one, and no two the same.
        let mut fields: Vec<String> = Vec::with_capacity(r.cols() as usize);
        for col in r.c1..=r.c2 {
            let text = self.shown(source.sheet, r.r1, col);
            let text = text.trim().to_owned();
            let place = format!(
                "{}!{}{}",
                self.sheets[source.sheet].name,
                col_name(col),
                r.r1 + 1
            );
            if text.is_empty() {
                self.err(
                    &sp,
                    format!("the header cell {place} is empty; every column of the source of a pivot table needs a header"),
                    None,
                );
                return None;
            }
            if utf16_len(&text) > 255 {
                self.err(
                    &sp,
                    format!("the header in {place} is longer than 255 characters"),
                    None,
                );
                return None;
            }
            if fields
                .iter()
                .any(|f| f.to_lowercase() == text.to_lowercase())
            {
                self.err(
                    &sp,
                    format!("two columns of the source are headed \"{text}\""),
                    None,
                );
                return None;
            }
            fields.push(text);
        }
        for (key, list) in [
            ("rows", &p.rows),
            ("columns", &p.columns),
            ("filters", &p.filters),
        ] {
            if list.len() > MAX_FIELDS {
                self.err(
                    &format!("{path}/{key}"),
                    format!("a pivot table has up to {MAX_FIELDS} fields of a kind"),
                    None,
                );
                return None;
            }
        }
        if p.values.is_empty() || p.values.len() > MAX_FIELDS {
            self.err(
                &format!("{path}/values"),
                format!("a pivot table sums up from 1 to {MAX_FIELDS} fields"),
                Some(
                    "such as \"values\": [{ \"field\": \"Amount\", \"function\": \"sum\" }]".into(),
                ),
            );
            return None;
        }
        // A field stands in one place only.
        let mut used: HashMap<usize, &str> = HashMap::new();
        let mut placed: [Vec<usize>; 3] = [Vec::new(), Vec::new(), Vec::new()];
        let mut ok = true;
        for (k, (key, list)) in [
            ("rows", &p.rows),
            ("columns", &p.columns),
            ("filters", &p.filters),
        ]
        .into_iter()
        .enumerate()
        {
            for (i, name) in list.iter().enumerate() {
                let fp = format!("{path}/{key}/{i}");
                let Some(f) = self.pivot_field(name, &fields, &fp) else {
                    ok = false;
                    continue;
                };
                if let Some(other) = used.insert(f, key) {
                    self.err(
                        &fp,
                        format!(
                            "the field \"{}\" is already among the {other}; a field stands in one place",
                            fields[f]
                        ),
                        None,
                    );
                    ok = false;
                    continue;
                }
                placed[k].push(f);
            }
        }
        let mut values: Vec<PlanPivotValue> = Vec::new();
        let mut captions: HashSet<String> = HashSet::new();
        let lang = self.fmt.locale.lang;
        for (i, v) in p.values.iter().enumerate() {
            let v = &v.0;
            let vp = format!("{path}/values/{i}");
            let Some(f) = self.pivot_field(&v.field, &fields, &format!("{vp}/field")) else {
                ok = false;
                continue;
            };
            let name = match &v.name {
                Some(n) => {
                    let np = format!("{vp}/name");
                    let n = self.clean(n, &np)?;
                    if n.trim().is_empty() || utf16_len(&n) > 255 {
                        self.err(&np, "the heading has 1 to 255 characters", None);
                        ok = false;
                        continue;
                    }
                    if fields
                        .iter()
                        .any(|f| f.to_lowercase() == n.trim().to_lowercase())
                    {
                        self.err(
                            &np,
                            format!("\"{n}\" is already the header of a column of the source"),
                            Some(format!(
                                "Excel wants another heading, such as \"Total {n}\""
                            )),
                        );
                        ok = false;
                        continue;
                    }
                    Some(n)
                }
                None => None,
            };
            let caption = name
                .clone()
                .unwrap_or_else(|| pivot_fill::caption(lang, v.function, &fields[f]));
            if !captions.insert(caption.to_lowercase()) {
                self.err(
                    &vp,
                    format!(
                        "\"{}\" is summed up the same way twice; give one of them another \"name\" or \"function\"",
                        fields[f]
                    ),
                    None,
                );
                ok = false;
                continue;
            }
            let format = match &v.format {
                Some(f) => {
                    let code = self.fmt.resolve(f);
                    if let Err(e) = numfmt::validate(&code) {
                        self.err(
                            &format!("{vp}/format"),
                            format!("\"{f}\" is not a number format: {e}"),
                            None,
                        );
                        ok = false;
                        continue;
                    }
                    Some(code)
                }
                None => None,
            };
            values.push(PlanPivotValue {
                field: fields[f].clone(),
                function: v.function,
                name: Some(caption),
                format,
            });
        }
        let style = match &p.style {
            Some(s) => match pivot_style(s) {
                Some(st) => Some(st),
                None => {
                    self.err(
                        &format!("{path}/style"),
                        format!("\"{s}\" is not a look of a pivot table"),
                        Some("\"light1\" to \"light28\", \"medium1\" to \"medium28\", \"dark1\" to \"dark28\", or \"none\"".into()),
                    );
                    ok = false;
                    None
                }
            },
            None => None,
        };
        // Excel numbers pivot tables in the order they are written.
        let name = format!("PivotTable{number}");
        if !ok {
            return None;
        }

        // How much room the table can come to need. The labels of the
        // source say how many lines and columns there are at the most.
        let data_rows = u64::from(r.r2.min(self.sheets[source.sheet].used_rows.max(1) - 1))
            .saturating_sub(u64::from(r.r1));
        let keyed = (placed[0].len() + placed[1].len()) as u64;
        if !self.spend_rows(data_rows.saturating_mul(keyed.max(1)), &sp) {
            return None;
        }
        let last = r.r2.min(self.sheets[source.sheet].used_rows.max(1) - 1);
        let groups = |b: &Self, cols: &[usize]| -> u64 {
            // The different labels at every depth, counted together: a
            // line for each group and each group within it.
            let mut seen: HashSet<Vec<Option<pivot_fill::Label>>> = HashSet::new();
            for row in r.r1 + 1..=last {
                let mut key = Vec::with_capacity(cols.len());
                for &c in cols {
                    key.push(b.label(source.sheet, row, r.c1 + c as u32));
                    seen.insert(key.clone());
                }
            }
            // Rows of the source below its content count as one empty label.
            seen.len() as u64 + cols.len() as u64
        };
        let row_lines = groups(self, &placed[0]);
        let col_groups = groups(self, &placed[1]);
        let n_values = values.len() as u64;
        // Tabular and outline layouts repeat a line for totals of groups.
        let height = (p.filters.len() as u64 + u64::from(!p.filters.is_empty()))
            + 2
            + placed[1].len() as u64
            + row_lines.max(1)
                * if p.layout == PivotLayout::Compact {
                    1
                } else {
                    2
                }
            + 1;
        let label_cols = if p.layout == PivotLayout::Compact {
            1
        } else {
            placed[0].len().max(1) as u64
        };
        let width = (label_cols + (col_groups.max(1) + 1) * n_values.max(1)).max(2);
        let room = Range {
            r1: at.row,
            c1: at.col,
            r2: (u64::from(at.row) + height - 1).min(u64::from(MAX_ROWS - 1)) as u32,
            c2: (u64::from(at.col) + width - 1).min(u64::from(MAX_COLS - 1)) as u32,
        };
        Some(PlanPivot {
            name,
            at,
            source,
            fields: fields.clone(),
            rows: placed[0].iter().map(|&f| fields[f].clone()).collect(),
            columns: placed[1].iter().map(|&f| fields[f].clone()).collect(),
            filters: placed[2].iter().map(|&f| fields[f].clone()).collect(),
            values,
            style,
            layout: p.layout,
            row_totals: p.row_totals,
            column_totals: p.column_totals,
            room,
            body: None,
        })
    }
}

impl Builder<'_> {
    pub(super) fn sheet_pivots(&mut self, si: usize) {
        let wb = self.wb;
        for (i, p) in wb.sheets[si].pivots.iter().enumerate() {
            let path = format!("/sheets/{si}/pivots/{i}");
            self.pivots += 1;
            if self.pivots > self.limits.pivots {
                self.err(
                    &path,
                    format!("a workbook has up to {} pivot tables", self.limits.pivots),
                    None,
                );
                return;
            }
            let number = self.pivots;
            let Some(pivot) = self.pivot(si, p, &path, number) else {
                continue;
            };
            // Excel fills the table when it opens the file, and refuses if
            // anything is in the way. So the room has to be free.
            let room = pivot.room;
            let corner = format!("{}{}", col_name(room.c2), room.r2 + 1);
            let sheet = &self.sheets[si];
            let mut hit: Option<String> = None;
            if pivot.source.sheet == si && pivot.source.range.overlaps(&room) {
                hit = Some("its own source".into());
            }
            if hit.is_none() {
                hit = sheet
                    .tables
                    .iter()
                    .find(|t| t.range.overlaps(&room))
                    .map(|t| format!("the table \"{}\"", t.name));
            }
            if hit.is_none() {
                hit = sheet
                    .pivots
                    .iter()
                    .find(|o| o.room.overlaps(&room))
                    .map(|o| format!("the pivot table \"{}\"", o.name));
            }
            if hit.is_none() {
                hit = sheet
                    .merges
                    .iter()
                    .find(|m| m.overlaps(&room))
                    .map(|m| format!("the merged cells at {}{}", col_name(m.c1), m.r1 + 1));
            }
            if hit.is_none() {
                hit = sheet
                    .cells
                    .range((room.r1, 0)..=(room.r2, u32::MAX))
                    .find(|((_, c), cell)| {
                        (room.c1..=room.c2).contains(c) && !matches!(cell.content, Content::Blank)
                    })
                    .map(|((r, c), _)| format!("the cell {}{}", col_name(*c), r + 1));
            }
            if let Some(what) = hit {
                self.err(
                    &path,
                    format!(
                        "the pivot table may grow as far as {corner} and would run into {what}; Excel does not fill a pivot table over other content"
                    ),
                    Some("move it with \"at\", or give it a sheet of its own".into()),
                );
                continue;
            }
            if self.sheets[si].protect.is_some() {
                self.warn(
                    &path,
                    "Excel cannot fill a pivot table on a protected sheet; it keeps the numbers of this file",
                    Some("leave the sheet with the pivot table unprotected".into()),
                );
            }
            self.sheets[si].pivots.push(pivot);
        }
    }

    /// Puts the numbers of all pivot tables into their cells.
    pub(super) fn fill_pivots(&mut self) {
        if self.cx.count() > 0 {
            return;
        }
        self.forget_pivot_readers();
        for si in 0..self.sheets.len() {
            for i in 0..self.sheets[si].pivots.len() {
                let mut p = self.sheets[si].pivots[i].clone();
                if let Err(why) = self.fill_pivot(si, &mut p) {
                    self.warn(
                        &format!("/sheets/{si}/pivots/{i}"),
                        format!("the pivot table is empty until Excel opens the file: {why}"),
                        None,
                    );
                }
                self.sheets[si].pivots[i] = p;
            }
        }
    }
}
