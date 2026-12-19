//! The numbers of pivot tables, worked out and put into their cells.
//!
//! Excel works them out again when it opens the file. Until then, and in
//! programs that never do, the cells show what is put here.

use std::cmp::Ordering;

use super::pivot::{PivotLabel, PivotLine, PivotLineKind, PivotShape};
use super::*;
use crate::formula::value::text_cmp;
use crate::model::{PivotFunction, PivotLayout};
use crate::style::{Align, HAlign};

/// The words of a pivot table that are not in its source.
pub(super) struct Words {
    row_labels: &'static str,
    column_labels: &'static str,
    values: &'static str,
    grand_total: &'static str,
    blank: &'static str,
    all: &'static str,
    /// The total of a group: what stands before and after its label.
    total: (&'static str, &'static str),
    /// The grand total of one of several values.
    total_of: &'static str,
}

const ENGLISH: Words = Words {
    row_labels: "Row Labels",
    column_labels: "Column Labels",
    values: "Values",
    grand_total: "Grand Total",
    blank: "(blank)",
    all: "(All)",
    total: ("", " Total"),
    total_of: "Total ",
};

const GERMAN: Words = Words {
    row_labels: "Zeilenbeschriftungen",
    column_labels: "Spaltenbeschriftungen",
    values: "Werte",
    grand_total: "Gesamtergebnis",
    blank: "(Leer)",
    all: "(Alle)",
    total: ("", " Ergebnis"),
    total_of: "Gesamt: ",
};

pub(super) fn words(lang: &str) -> &'static Words {
    if lang == "de" { &GERMAN } else { &ENGLISH }
}

/// The heading of a field that is summed up, if it has none of its own.
pub(super) fn caption(lang: &str, f: PivotFunction, field: &str) -> String {
    use PivotFunction as F;
    let german = lang == "de";
    let word = match f {
        F::Sum if german => "Summe",
        F::Count if german => "Anzahl",
        F::Average if german => "Mittelwert",
        F::Max if german => "Maximum",
        F::Min if german => "Minimum",
        F::Product if german => "Produkt",
        F::CountNumbers if german => "Anzahl Zahlen",
        F::StdDev if german => "Standardabweichung (Stichprobe)",
        F::StdDevP if german => "Standardabweichung (Grundgesamtheit)",
        F::Var if german => "Varianz (Stichprobe)",
        F::VarP if german => "Varianz (Grundgesamtheit)",
        F::Sum => "Sum",
        F::Count => "Count",
        F::Average => "Average",
        F::Max => "Max",
        F::Min => "Min",
        F::Product => "Product",
        F::CountNumbers => "Count Numbers",
        F::StdDev => "StdDev",
        F::StdDevP => "StdDevp",
        F::Var => "Var",
        F::VarP => "Varp",
    };
    let of = if german { "von" } else { "of" };
    format!("{word} {of} {field}")
}

/// A label with what stands before and after it. A cell holds 32,767
/// characters, so a very long label is cut short.
fn around(before: &str, label: &str, after: &str) -> String {
    let mut room = 32_767 - utf16_len(before) - utf16_len(after);
    let label: String = label
        .chars()
        .take_while(|c| {
            let fits = c.len_utf16() <= room;
            room = room.saturating_sub(c.len_utf16());
            fits
        })
        .collect();
    format!("{before}{label}{after}")
}

/// A label, such that two cells with the same label have the same.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum Label {
    Number(u64),
    Text(String),
    Bool(bool),
    Error(ErrKind),
    Blank,
}

impl Label {
    fn rank(&self) -> u8 {
        match self {
            Self::Number(_) => 0,
            Self::Text(_) => 1,
            Self::Bool(_) => 2,
            Self::Error(_) => 3,
            Self::Blank => 4,
        }
    }

    fn cmp(&self, o: &Self) -> Ordering {
        match (self, o) {
            (Self::Number(a), Self::Number(b)) => f64::from_bits(*a).total_cmp(&f64::from_bits(*b)),
            (Self::Text(a), Self::Text(b)) => text_cmp(a, b),
            (Self::Bool(a), Self::Bool(b)) => a.cmp(b),
            (Self::Error(a), Self::Error(b)) => a.code().cmp(&b.code()),
            _ => self.rank().cmp(&o.rank()),
        }
    }
}

/// What has been counted so far of one field in one place.
#[derive(Debug, Clone, Copy)]
struct Tally {
    filled: u64,
    numbers: u64,
    sum: f64,
    product: f64,
    min: f64,
    max: f64,
    mean: f64,
    squares: f64,
    error: Option<ErrKind>,
}

impl Tally {
    const NEW: Self = Self {
        filled: 0,
        numbers: 0,
        sum: 0.0,
        product: 1.0,
        min: f64::INFINITY,
        max: f64::NEG_INFINITY,
        mean: 0.0,
        squares: 0.0,
        error: None,
    };

    fn add(&mut self, v: &Value) {
        match v {
            Value::Empty => return,
            Value::Num(n) => {
                self.numbers += 1;
                self.sum += n;
                self.product *= n;
                self.min = self.min.min(*n);
                self.max = self.max.max(*n);
                let off = n - self.mean;
                self.mean += off / self.numbers as f64;
                self.squares += off * (n - self.mean);
            }
            Value::Err(e) => {
                self.error.get_or_insert(*e);
            }
            _ => {}
        }
        self.filled += 1;
    }

    /// The result. `None` where nothing was counted.
    fn result(&self, f: PivotFunction) -> Option<Content> {
        use PivotFunction as F;
        if self.filled == 0 {
            return None;
        }
        let n = self.numbers as f64;
        let number = match (f, self.error) {
            (F::Count, _) => self.filled as f64,
            (F::CountNumbers, _) => n,
            (_, Some(e)) => return Some(Content::Error(e)),
            (F::Sum, _) => self.sum,
            (F::Max | F::Min | F::Product, _) if self.numbers == 0 => 0.0,
            (F::Max, _) => self.max,
            (F::Min, _) => self.min,
            (F::Product, _) => self.product,
            (F::Average | F::StdDevP | F::VarP, _) if self.numbers == 0 => {
                return Some(Content::Error(ErrKind::Div0));
            }
            (F::StdDev | F::Var, _) if self.numbers < 2 => {
                return Some(Content::Error(ErrKind::Div0));
            }
            (F::Average, _) => self.sum / n,
            (F::StdDev, _) => (self.squares / (n - 1.0)).max(0.0).sqrt(),
            (F::StdDevP, _) => (self.squares / n).max(0.0).sqrt(),
            (F::Var, _) => self.squares / (n - 1.0),
            (F::VarP, _) => self.squares / n,
        };
        Some(if number.is_finite() {
            Content::Number(number)
        } else {
            Content::Error(ErrKind::Num)
        })
    }
}

/// The labels of some fields, and the groups they make.
struct Axis {
    /// For each field its labels in order, each with the cell of the source
    /// that has it first.
    labels: Vec<Vec<(Label, Option<CellRef>)>>,
    /// The different rows of labels, in order, as indexes into `labels`,
    /// each with a record of the source that has it.
    leaves: Vec<(Vec<u32>, usize)>,
    /// For each record of the source its groups by number, from 0, which
    /// is everything, to the closest.
    paths: Vec<Vec<u32>>,
}

/// A line or a column of the table.
#[derive(Debug, Clone)]
struct Line {
    /// The first of its leaf's labels that it shows, and one after the last.
    shows: (usize, usize),
    /// An example of its leaf.
    leaf: usize,
    /// How many labels lead to its numbers.
    depth: usize,
    /// Whether it is the total of a group, after the group.
    total: bool,
    /// Whether it is the total of everything.
    grand: bool,
}

impl Axis {
    fn shape(&self, lines: &[Line]) -> Vec<PivotLine> {
        let line = |l: &Line| PivotLine {
            kind: match (l.grand, l.total) {
                (true, _) => PivotLineKind::Grand,
                (_, true) => PivotLineKind::Total,
                _ => PivotLineKind::Group,
            },
            repeats: l.shows.0 as u32,
            labels: match self.leaves.get(l.leaf) {
                Some((leaf, _)) if !l.grand => leaf[l.shows.0..l.shows.1].to_vec(),
                _ => Vec::new(),
            },
        };
        lines.iter().map(line).collect()
    }

    fn group(&self, l: &Line) -> u32 {
        let of = self.leaves.get(l.leaf).and_then(|l| self.paths.get(l.1));
        of.map_or(0, |groups| groups[l.depth])
    }

    /// The lines: each leaf, and the totals of the groups before them
    /// (`ahead`) or after them.
    fn lines(&self, ahead: bool, grand: bool) -> Vec<Line> {
        let n = self.labels.len();
        let mut out: Vec<Line> = Vec::new();
        let line = |shows, leaf, depth| Line {
            shows,
            leaf,
            depth,
            total: false,
            grand: false,
        };
        if n == 0 {
            return vec![line((0, 0), 0, 0)];
        }
        for (i, (leaf, _)) in self.leaves.iter().enumerate() {
            let same = |j: usize| {
                let (other, _) = self.leaves.get(j)?;
                Some(leaf.iter().zip(other).take_while(|(a, b)| a == b).count())
            };
            let new = i.checked_sub(1).and_then(same).unwrap_or(0);
            if ahead {
                for k in new..n {
                    out.push(line((k, k + 1), i, k + 1));
                }
            } else {
                out.push(line((new, n), i, n));
                let ends = same(i + 1).unwrap_or(0);
                for k in (ends + 1..n).rev() {
                    out.push(Line {
                        total: true,
                        ..line((k - 1, k), i, k)
                    });
                }
            }
        }
        if grand {
            out.push(Line {
                grand: true,
                ..line((0, 0), 0, 0)
            });
        }
        out
    }
}

/// The cells of a pivot table, while it is put together: row, column,
/// content, number format and how far it is moved in.
struct Cells {
    list: Vec<(u32, u32, Content, Option<String>, u8)>,
    /// How many bytes of text it may still have.
    left: u64,
    full: bool,
}

impl Cells {
    /// Counts a text. A label may be repeated many times.
    fn fits(&mut self, c: &Content) -> bool {
        if let Content::Text(t) = c {
            let left = self.left.checked_sub(t.len() as u64);
            self.full |= left.is_none() || utf16_len(t) > MAX_CELL_TEXT;
            self.left = left.unwrap_or(0);
        }
        !self.full
    }

    fn push(&mut self, cell: (u32, u32, Content, Option<String>, u8)) {
        if self.fits(&cell.2) {
            self.list.push(cell);
        }
    }
}

impl Builder<'_> {
    /// The value of a cell of the plan. `None` if it is not known.
    pub(super) fn plan_value(&self, sheet: usize, row: u32, col: u32) -> Option<Value> {
        // The results are put into the plan after the first look at it.
        let calculated = || self.eng.result(sheet as u32, row, col);
        let Some(cell) = self.sheets[sheet].cells.get(&(row, col)) else {
            return calculated();
        };
        Some(match &cell.content {
            Content::Blank => calculated()?,
            Content::Number(n) => Value::Num(*n),
            Content::Text(t) => Value::text(t),
            Content::Bool(b) => Value::Bool(*b),
            Content::Error(e) => Value::Err(*e),
            Content::Rich(runs) => {
                Value::text(runs.iter().map(|r| r.text.as_str()).collect::<String>())
            }
            Content::Formula(f) => match &f.result {
                Some(v) => v.clone(),
                None => calculated()?,
            },
            Content::Spilled(v) => v.clone(),
        })
    }

    /// The bytes of the texts in some columns of a source.
    pub(super) fn label_bytes(
        &self,
        source: &ChartRange,
        fields: impl Iterator<Item = usize>,
        last: u32,
    ) -> u64 {
        let r = source.range;
        let cells = fields.flat_map(|f| (r.r1 + 1..=last).map(move |row| (row, r.c1 + f as u32)));
        let text = |(row, col)| match self.plan_value(source.sheet, row, col) {
            Some(Value::Text(t)) => t.len() as u64,
            _ => 0,
        };
        cells.map(text).sum()
    }

    /// The label of a cell of a source.
    pub(super) fn label(&self, sheet: usize, row: u32, col: u32) -> Option<Label> {
        Some(match self.plan_value(sheet, row, col)? {
            Value::Num(n) => Label::Number(if n == 0.0 { 0 } else { n.to_bits() }),
            Value::Text(t) if t.is_empty() => Label::Blank,
            Value::Text(t) => Label::Text(t.to_lowercase()),
            Value::Bool(b) => Label::Bool(b),
            Value::Err(e) => Label::Error(e),
            _ => Label::Blank,
        })
    }

    fn axis(&self, p: &PlanPivot, fields: &[String], last: u32) -> Option<Axis> {
        let r = p.source.range;
        let cols: Vec<u32> = fields
            .iter()
            .filter_map(|f| p.fields.iter().position(|x| x == f))
            .map(|i| r.c1 + i as u32)
            .collect();
        let mut labels: Vec<Vec<(Label, Option<CellRef>)>> = Vec::new();
        // For each field, the index of the label of each record.
        let mut of: Vec<Vec<u32>> = Vec::new();
        for &col in &cols {
            let mut seen: HashMap<Label, u32> = HashMap::new();
            let mut list: Vec<(Label, Option<CellRef>)> = Vec::new();
            let mut mine: Vec<u32> = Vec::new();
            for row in r.r1 + 1..=last {
                let l = self.label(p.source.sheet, row, col)?;
                let i = *seen.entry(l.clone()).or_insert_with(|| {
                    list.push((l, Some(CellRef::new(row, col))));
                    list.len() as u32 - 1
                });
                mine.push(i);
            }
            if r.r2 > last {
                // The empty rows of the source are one record.
                let i = *seen.entry(Label::Blank).or_insert_with(|| {
                    list.push((Label::Blank, None));
                    list.len() as u32 - 1
                });
                mine.push(i);
            }
            let mut order: Vec<u32> = (0..list.len() as u32).collect();
            order.sort_by(|a, b| list[*a as usize].0.cmp(&list[*b as usize].0));
            let mut place = vec![0u32; list.len()];
            for (to, from) in order.iter().enumerate() {
                place[*from as usize] = to as u32;
            }
            labels.push(order.iter().map(|i| list[*i as usize].clone()).collect());
            of.push(mine.into_iter().map(|i| place[i as usize]).collect());
        }
        let records = (last - r.r1) as usize + usize::from(r.r2 > last);
        // A group is known by the one around it and its own label.
        let mut groups: HashMap<(u32, u32), u32> = HashMap::new();
        let mut paths: Vec<Vec<u32>> = Vec::with_capacity(records);
        let mut leaves: Vec<(Vec<u32>, usize)> = Vec::new();
        for i in 0..records {
            let mut path = Vec::with_capacity(of.len() + 1);
            let mut group = 0;
            path.push(group);
            let mut new = leaves.is_empty();
            for o in &of {
                let next = groups.len() as u32 + 1;
                group = *groups.entry((group, o[i])).or_insert(next);
                new |= group == next;
                path.push(group);
            }
            paths.push(path);
            if new {
                leaves.push((of.iter().map(|o| o[i]).collect(), i));
            }
        }
        leaves.sort_unstable();
        Some(Axis {
            labels,
            leaves,
            paths,
        })
    }

    /// The text and the look of a label of the source.
    fn label_cell(&self, p: &PlanPivot, l: &(Label, Option<CellRef>)) -> (Content, Option<String>) {
        let blank = || Content::Text(words(self.fmt.locale.lang).blank.into());
        let Some(at) = l.1.filter(|_| l.0 != Label::Blank) else {
            return (blank(), None);
        };
        let format = self.sheets[p.source.sheet]
            .cells
            .get(&(at.row, at.col))
            .and_then(|c| self.styles[c.style as usize].format.clone());
        match self.plan_value(p.source.sheet, at.row, at.col) {
            Some(Value::Num(n)) => (Content::Number(n), format),
            Some(Value::Text(t)) => (Content::Text(t.to_string()), None),
            Some(Value::Bool(b)) => (Content::Bool(b), None),
            Some(Value::Err(e)) => (Content::Error(e), None),
            _ => (blank(), None),
        }
    }

    /// Works out a pivot table and puts it into its cells. Says why if it
    /// cannot.
    pub(super) fn fill_pivot(&mut self, si: usize, p: &mut PlanPivot) -> Result<(), String> {
        let words = words(self.fmt.locale.lang);
        let r = p.source.range;
        let last = r.r2.min(self.filled_rows(p.source.sheet) - 1).max(r.r1);
        let unknown = || "its source holds formulas that are not calculated here".to_owned();
        let places =
            (p.rows.len() as u64 + 1) * (p.columns.len() as u64 + 1) + p.filters.len() as u64;
        let work = u64::from(last - r.r1 + 1) * places * p.values.len() as u64;
        // Long labels take their time to be put in order.
        let fields = p.rows.iter().chain(&p.columns).chain(&p.filters);
        let fields = fields.filter_map(|f| p.fields.iter().position(|x| x == f));
        let long = self.label_bytes(&p.source, fields, last) / 8;
        let work = work.saturating_add(long);
        self.pivot_work = self.pivot_work.saturating_add(work);
        if self.pivot_work > self.limits.cells.saturating_mul(4) {
            return Err("there is too much to add up".into());
        }
        let rows = self.axis(p, &p.rows, last).ok_or_else(unknown)?;
        let cols = self.axis(p, &p.columns, last).ok_or_else(unknown)?;
        let mut filters = Vec::new();
        for f in &p.filters {
            filters.push(
                self.axis(p, std::slice::from_ref(f), last)
                    .ok_or_else(unknown)?,
            );
        }
        let n = p.values.len();

        // ----- the shape of the table -----
        let compact = p.layout == PivotLayout::Compact;
        let (nr, nc) = (p.rows.len(), p.columns.len());
        let label_cols = match (nr, nc) {
            (0, 0) => 0,
            _ if compact => 1,
            _ => nr.max(1),
        } as u32;
        let heads = if nc == 0 {
            1
        } else {
            1 + nc as u32 + u32::from(n > 1)
        };
        let lines = rows.lines(p.layout != PivotLayout::Tabular, p.column_totals && nr > 0);
        let columns = cols.lines(false, p.row_totals && nc > 0);
        let column_groups: Vec<u32> = columns.iter().map(|l| cols.group(l)).collect();
        let top = p.at.row
            + if p.filters.is_empty() {
                0
            } else {
                p.filters.len() as u32 + 1
            };
        let left = p.at.col;
        let height = u64::from(heads) + lines.len() as u64;
        let width = u64::from(label_cols) + (columns.len() * n) as u64;
        let fits = u64::from(top) + height <= u64::from(p.room.r2) + 1
            && u64::from(left) + width <= u64::from(p.room.c2) + 1;
        if !fits || height * width > self.limits.cells.saturating_sub(self.cells) {
            return Err("it needs more cells than there are".into());
        }
        let body = Range {
            r1: top,
            c1: left,
            r2: top + height as u32 - 1,
            c2: left + width as u32 - 1,
        };

        // The numbers of every group of rows in every group of columns.
        let at: Vec<u32> = p
            .values
            .iter()
            .filter_map(|v| p.fields.iter().position(|f| *f == v.field))
            .map(|i| r.c1 + i as u32)
            .collect();
        let mut tallies: HashMap<(u32, u32), Vec<Tally>> = HashMap::new();
        for (i, (down, across)) in rows.paths.iter().zip(&cols.paths).enumerate() {
            let row = r.r1 + 1 + i as u32;
            if row > last {
                continue;
            }
            let values: Vec<Value> = at
                .iter()
                .map(|c| self.plan_value(p.source.sheet, row, *c))
                .collect::<Option<_>>()
                .ok_or_else(unknown)?;
            for &a in down {
                for &b in across {
                    let t = tallies.entry((a, b)).or_insert_with(|| vec![Tally::NEW; n]);
                    for (t, v) in t.iter_mut().zip(&values) {
                        t.add(v);
                    }
                }
            }
        }

        // ----- its cells -----
        let mut out = Cells {
            list: Vec::new(),
            left: self.limits.text_bytes.saturating_sub(self.text),
            full: false,
        };
        let text = |t: &str| Content::Text(t.to_owned());
        for (i, f) in p.filters.iter().enumerate() {
            let row = p.at.row + i as u32;
            out.push((row, left, text(f), None, 0));
            out.push((row, left + 1, text(words.all), None, 0));
        }
        let captions: Vec<String> = p
            .values
            .iter()
            .map(|v| v.name.clone().unwrap_or_default())
            .collect();
        let first = left + label_cols;
        let head = top + heads - 1;
        if compact && nr > 0 {
            out.push((head, left, text(words.row_labels), None, 0));
        } else {
            for (k, f) in p.rows.iter().enumerate() {
                out.push((head, left + k as u32, text(f), None, 0));
            }
        }
        if nc == 0 {
            for (k, c) in captions.iter().enumerate() {
                out.push((head, first + k as u32, text(c), None, 0));
            }
        } else {
            if n == 1 {
                // Without fields down the side it names the only line.
                let row = if nr == 0 { top + heads } else { top };
                out.push((row, left, text(&captions[0]), None, 0));
            }
            let names: Vec<&str> = if compact {
                vec![words.column_labels]
            } else {
                let more = (n > 1).then_some(words.values);
                p.columns.iter().map(String::as_str).chain(more).collect()
            };
            for (k, f) in names.into_iter().enumerate() {
                let col = first + k as u32;
                if col <= body.c2 {
                    out.push((top, col, text(f), None, 0));
                }
            }
            for (i, l) in columns.iter().enumerate() {
                let col = first + (i * n) as u32;
                if l.grand {
                    for (k, c) in captions.iter().enumerate() {
                        let t = if n == 1 {
                            words.grand_total.to_owned()
                        } else {
                            format!("{}{c}", words.total_of)
                        };
                        out.push((top + 1, col + k as u32, Content::Text(t), None, 0));
                    }
                    continue;
                }
                let leaf = &cols.leaves[l.leaf].0;
                for k in l.shows.0..l.shows.1 {
                    let label = &cols.labels[k][leaf[k] as usize];
                    let row = top + 1 + k as u32;
                    if l.total {
                        let shown = self.label_text(p, label);
                        for (j, c) in captions.iter().enumerate() {
                            let t = if n == 1 {
                                around(words.total.0, &shown, words.total.1)
                            } else {
                                around("", &shown, &format!(" {c}"))
                            };
                            out.push((row, col + j as u32, Content::Text(t), None, 0));
                        }
                    } else {
                        let (content, format) = self.label_cell(p, label);
                        out.push((row, col, content, format, 0));
                    }
                }
                if n > 1 && !l.total {
                    for (j, c) in captions.iter().enumerate() {
                        out.push((head, col + j as u32, text(c), None, 0));
                    }
                }
            }
        }
        for (i, l) in lines.iter().enumerate() {
            let row = top + heads + i as u32;
            if l.grand {
                out.push((row, left, text(words.grand_total), None, 0));
            } else if nr > 0 {
                let leaf = &rows.leaves[l.leaf].0;
                for k in l.shows.0..l.shows.1 {
                    let label = &rows.labels[k][leaf[k] as usize];
                    let col = if compact { left } else { left + k as u32 };
                    if l.total {
                        let shown = self.label_text(p, label);
                        let t = around(words.total.0, &shown, words.total.1);
                        out.push((row, col, Content::Text(t), None, 0));
                    } else {
                        let (content, format) = self.label_cell(p, label);
                        // Labels of every depth share a column and are
                        // moved in.
                        let indent = if compact { k.min(15) as u8 } else { 0 };
                        out.push((row, col, content, format, indent + 1));
                    }
                }
            }
            let a = rows.group(l);
            for (c, across) in column_groups.iter().enumerate() {
                let Some(t) = tallies.get(&(a, *across)) else {
                    continue;
                };
                for (j, v) in p.values.iter().enumerate() {
                    if let Some(content) = t[j].result(v.function) {
                        let col = first + (c * n + j) as u32;
                        out.push((row, col, content, v.format.clone(), 0));
                    }
                }
            }
        }
        let mut shape = PivotShape {
            labels: Vec::new(),
            rows: rows.shape(&lines),
            columns: cols.shape(&columns),
        };
        let names = p.rows.iter().chain(&p.columns).chain(&p.filters);
        let lists = [&rows, &cols].into_iter().chain(&filters);
        for (name, list) in names.zip(lists.flat_map(|a| &a.labels)) {
            if let Some(field) = p.fields.iter().position(|f| f == name) {
                let labels = self.pivot_labels(p, list);
                for l in &labels {
                    out.fits(&l.content);
                }
                shape.labels.push((field, labels));
            }
        }
        if out.full {
            return Err("its labels are too long".into());
        }
        self.text = self.limits.text_bytes - out.left;
        for (row, col, content, format, label) in out.list {
            if !self.count_cell("") {
                return Ok(());
            }
            let mut style = self.context(si, row, col);
            let props = StyleProps {
                format,
                // Numbers and dates among the labels stand on the left.
                align: (label > 0).then_some(Align {
                    h: Some(HAlign::Left),
                    v: None,
                }),
                indent: (label > 1).then(|| label - 1),
                ..StyleProps::default()
            };
            if props != StyleProps::default() {
                let own = self.intern(props, "");
                style = self.merge(style, own);
            }
            let cell = PlanCell {
                content,
                style,
                extra: None,
            };
            self.sheets[si].cells.insert((row, col), cell);
        }
        let end = (body.r2 + 1, (body.c2 + 1).max(left + 2));
        let s = &mut self.sheets[si];
        s.used_rows = s.used_rows.max(end.0);
        s.used_cols = s.used_cols.max(end.1);
        p.body = Some(body);
        p.shape = Some(Box::new(shape));
        Ok(())
    }

    /// The labels of a field as the file describes them.
    fn pivot_labels(&self, p: &PlanPivot, list: &[(Label, Option<CellRef>)]) -> Vec<PivotLabel> {
        let row = |i: &u32| list[*i as usize].1.map_or(u32::MAX, |c| c.row);
        let mut order: Vec<u32> = (0..list.len() as u32).collect();
        order.sort_by_key(row);
        let mut found = vec![0u32; list.len()];
        for (to, from) in order.iter().enumerate() {
            found[*from as usize] = to as u32;
        }
        let labels = list.iter().zip(found);
        labels
            .map(|(l, found)| {
                let (content, format) = match l.0 {
                    Label::Blank => (Content::Blank, None),
                    _ => self.label_cell(p, l),
                };
                let date = matches!(content, Content::Number(n) if n >= 61.0)
                    && format.as_deref().is_some_and(numfmt::is_date_format);
                PivotLabel {
                    content,
                    date,
                    found,
                }
            })
            .collect()
    }

    /// A label as text, for the total of its group.
    fn label_text(&self, p: &PlanPivot, l: &(Label, Option<CellRef>)) -> String {
        match l.1 {
            Some(at) if l.0 != Label::Blank => self.shown(p.source.sheet, at.row, at.col),
            _ => words(self.fmt.locale.lang).blank.to_owned(),
        }
    }

    /// The formulas that read cells of pivot tables. They were calculated
    /// while those cells were empty, so their results go.
    pub(super) fn forget_pivot_readers(&mut self, rooms: &[(u32, Range)]) {
        let mut readers = self.eng.forget_readers(rooms, "it reads a pivot table");
        // They may have been told already.
        readers.retain(|f| self.pivot_readers.insert(*f));
        if let Some(first) = readers.first() {
            let p = &self.pending[*first as usize];
            let path = Arc::clone(&p.path);
            let place = format!("{}!{}", quote_sheet(&self.sheets[p.sheet].name), p.cell);
            self.warn(
                &path,
                format!(
                    "{} formula(s) read cells of a pivot table, such as {place}; Excel calculates them when the file is opened",
                    readers.len()
                ),
                Some("to have the result in the file, read the source with SUMIFS and the like".into()),
            );
        }
    }
}
