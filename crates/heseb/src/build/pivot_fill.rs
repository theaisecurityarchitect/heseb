//! The numbers of pivot tables, worked out and put into their cells.
//!
//! Excel works them out again when it opens the file. Until then, and in
//! programs that never do, the cells show what is put here.

use super::pivot::{Against, PlanShow};
use super::pivot::{PivotLabel, PivotLine, PivotLineKind, PivotShape};
use super::pivot_group::FieldOf;
use super::pivot_settle::Fill;
use super::*;
pub(super) use crate::formula::functions::pivot::Label;
use crate::formula::functions::pivot::Tally;
use crate::model::{PivotFunction, PivotLayout, PivotShow};
use crate::style::{Align, HAlign};

/// The words of a pivot table that are not in its source.
pub(super) struct Words {
    row_labels: &'static str,
    column_labels: &'static str,
    grand_total: &'static str,
    pub(super) blank: &'static str,
    all: &'static str,
    several: &'static str,
    /// The total of a group: what stands before and after its label.
    total: (&'static str, &'static str),
    /// The grand total of one of several values.
    total_of: &'static str,
}

const ENGLISH: Words = Words {
    row_labels: "Row Labels",
    column_labels: "Column Labels",
    grand_total: "Grand Total",
    blank: "(blank)",
    all: "(All)",
    several: "(Multiple Items)",
    total: ("", " Total"),
    total_of: "Total ",
};

const GERMAN: Words = Words {
    row_labels: "Zeilenbeschriftungen",
    column_labels: "Spaltenbeschriftungen",
    grand_total: "Gesamtergebnis",
    blank: "(Leer)",
    all: "(Alle)",
    several: "(Mehrere Elemente)",
    total: ("", " Ergebnis"),
    total_of: "Gesamt: ",
};

/// The caption of the values, as the writer names it in the file.
const VALUES: &str = "Values";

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

/// Where the text of a label comes from.
#[derive(Clone, Copy)]
enum From {
    /// The empty rows below the source.
    Nowhere,
    /// The cell of the source that has it first.
    Cell(CellRef),
    /// The values put together in a field, by its place among them.
    Group(usize),
}

/// The labels of some fields, and the groups they make.
struct Axis {
    /// For each field its labels in order, and where each comes from.
    labels: Vec<Vec<(Label, From)>>,
    /// The different rows of labels, in order, as indexes into `labels`,
    /// each with a record of the source that has it.
    leaves: Vec<(Vec<u32>, usize)>,
    /// For each record of the source its groups by number, from 0, which
    /// is everything, to the closest.
    paths: Vec<Vec<u32>>,
    /// The groups by the one around them and their own label.
    groups: HashMap<(u32, u32), u32>,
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

/// The numbers of groups of rows in groups of columns.
type Tallies = HashMap<(u32, u32), Vec<Option<Value>>>;

/// A value that is shown as something else than its number.
struct ShownAs<'a> {
    kind: PivotShow,
    /// Its place among the values.
    value: usize,
    /// Down the side, and across the top.
    axes: [&'a Axis; 2],
    tallies: &'a Tallies,
    /// The axis and the place in it of the field it goes along, and how many
    /// labels that has.
    along: Option<(usize, usize, u32)>,
    against: &'a Against,
    /// The label it is compared with.
    base: Option<u32>,
}

impl<'a> ShownAs<'a> {
    fn new(
        p: &PlanPivot,
        show: &'a PlanShow,
        value: usize,
        axes: [&'a Axis; 2],
        tallies: &'a Tallies,
    ) -> Self {
        let along = show.along.and_then(|f| {
            let name = &p.fields[f];
            let place = |list: &[String]| list.iter().position(|x| x == name);
            let found = place(&p.rows).map(|k| (0, k));
            let (axis, k) = found.or_else(|| place(&p.columns).map(|k| (1, k)))?;
            Some((axis, k, axes[axis].labels.get(k)?.len() as u32))
        });
        let base = match (&show.against, along) {
            (Against::Labels(all), Some((axis, k, _))) => {
                let labels = &axes[axis].labels[k];
                labels
                    .iter()
                    .position(|l| all.contains(&l.0))
                    .map(|i| i as u32)
            }
            _ => None,
        };
        Self {
            kind: show.kind,
            value,
            axes,
            tallies,
            along,
            against: &show.against,
            base,
        }
    }

    /// How many labels each number looks at.
    fn steps(&self) -> u64 {
        use PivotShow as S;
        match (self.kind, self.along) {
            (
                S::RunningTotal
                | S::RunningPercent
                | S::RankSmallest
                | S::RankLargest
                | S::Difference
                | S::PercentDifference
                | S::PercentOf,
                Some((_, _, n)),
            ) => u64::from(n),
            _ => 2,
        }
    }

    /// A group by its labels.
    fn group(&self, axis: usize, labels: &[u32]) -> Option<u32> {
        let mut at = 0;
        for l in labels {
            at = *self.axes[axis].groups.get(&(at, *l))?;
        }
        Some(at)
    }

    /// The number of a group down and one across.
    fn number(&self, labels: [&[u32]; 2]) -> Option<Value> {
        let at = (self.group(0, labels[0])?, self.group(1, labels[1])?);
        let t = self.tallies.get(&at)?;
        t[self.value].clone()
    }

    /// What a place in the table shows.
    fn shown(&self, lines: [&Line; 2]) -> Option<Value> {
        use PivotShow as S;
        let mut own: [&[u32]; 2] = [&[], &[]];
        for (i, l) in lines.into_iter().enumerate() {
            if let Some((leaf, _)) = self.axes[i].leaves.get(l.leaf).filter(|_| !l.grand) {
                own[i] = &leaf[..l.depth.min(leaf.len())];
            }
        }
        let [r, c] = own;
        let here = self.number(own);
        if let Some(Value::Err(_)) = here {
            return here;
        }
        let value = |v: &Option<Value>| match v {
            Some(Value::Num(n)) => Ok(*n),
            Some(Value::Err(e)) => Err(Value::Err(*e)),
            _ => Ok(0.0),
        };
        let part = |whole: Option<Value>| match value(&Some(whole?)) {
            Err(e) => Some(e),
            Ok(0.0) => Some(Value::Err(ErrKind::Div0)),
            Ok(w) => Some(Value::Num(value(&here).unwrap_or(0.0) / w)),
        };
        // The same place with another label of the field it goes along.
        let other = |label: u32| {
            let (axis, k, _) = self.along?;
            let mut path = own[axis].to_vec();
            path[k] = label;
            let mut at = own;
            at[axis] = &path;
            self.number(at)
        };
        match self.kind {
            S::PercentOfTotal => return part(self.number([&[], &[]])),
            S::PercentOfRow => return part(self.number([r, &[]])),
            S::PercentOfColumn => return part(self.number([&[], c])),
            S::PercentOfParentRow => {
                return part(self.number([&r[..r.len().saturating_sub(1)], c]));
            }
            S::PercentOfParentColumn => {
                return part(self.number([r, &c[..c.len().saturating_sub(1)]]));
            }
            S::Index => {
                let all = [[&[][..], &[]], [r, &[]], [&[], c]].map(|a| value(&self.number(a)));
                let [Ok(all), Ok(row), Ok(column)] = all else {
                    return Some(Value::Err(ErrKind::Value));
                };
                let v = value(&here).unwrap_or(0.0) * all / (row * column);
                return Some(if v.is_finite() {
                    Value::Num(v)
                } else {
                    Value::Err(ErrKind::Div0)
                });
            }
            _ => {}
        }
        let (axis, k, n) = self.along?;
        // Totals of groups around the field show nothing.
        let label = *own[axis].get(k)?;
        match self.kind {
            S::PercentOfParent => {
                let mut at = own;
                at[axis] = &own[axis][..=k];
                part(self.number(at))
            }
            S::RunningTotal | S::RunningPercent => {
                let mut sum = 0.0;
                for l in 0..=label {
                    match value(&other(l)) {
                        Ok(v) => sum += v,
                        Err(e) => return Some(e),
                    }
                }
                if self.kind == S::RunningTotal {
                    return Some(Value::Num(sum));
                }
                // The total of them if the table has one: it has none where
                // labels of further fields stand below.
                let all = if own[axis].len() == k + 1 {
                    let mut at = own;
                    at[axis] = &own[axis][..k];
                    value(&Some(self.number(at)?))
                } else {
                    let all: Vec<Option<Value>> =
                        (0..n).map(other).filter(Option::is_some).collect();
                    if all.is_empty() {
                        return None;
                    }
                    all.iter().try_fold(0.0, |sum, v| value(v).map(|v| sum + v))
                };
                match all {
                    Err(e) => Some(e),
                    Ok(0.0) => Some(Value::Err(ErrKind::Div0)),
                    Ok(all) => Some(Value::Num(sum / all)),
                }
            }
            S::RankSmallest | S::RankLargest => {
                let Ok(mine) = value(&Some(here?)) else {
                    return None;
                };
                let mut seen: HashSet<u64> = HashSet::new();
                for l in 0..n {
                    if let Some(Value::Num(v)) = other(l)
                        && (self.kind == S::RankSmallest && v < mine
                            || self.kind == S::RankLargest && v > mine)
                    {
                        seen.insert(v.to_bits());
                    }
                }
                Some(Value::Num(seen.len() as f64 + 1.0))
            }
            _ => {
                // Labels that stand nowhere beside these are passed over.
                let there = |l: &u32| {
                    let mut path = own[axis].to_vec();
                    path[k] = *l;
                    self.group(axis, &path).is_some()
                };
                let to = match self.against {
                    Against::Previous => (0..label).rev().find(there),
                    Against::Next => (label + 1..n).find(there),
                    Against::Labels(_) => match self.base.filter(there) {
                        Some(l) => Some(l),
                        None => return Some(Value::Err(ErrKind::NA)),
                    },
                };
                let percent = self.kind != S::Difference;
                let Some(to) = to else {
                    return (self.kind == S::PercentOf).then_some(Value::Num(1.0));
                };
                if to == label && self.kind != S::PercentOf {
                    return None;
                }
                let base = other(to);
                match (value(&here), value(&base)) {
                    (Err(e), _) | (_, Err(e)) => Some(e),
                    (Ok(a), Ok(b)) if !percent => Some(Value::Num(a - b)),
                    _ if base.is_none() => None,
                    _ if here.is_none() => Some(Value::Err(ErrKind::Null)),
                    (_, Ok(0.0)) => Some(Value::Err(ErrKind::Div0)),
                    (Ok(a), Ok(b)) if self.kind == S::PercentOf => Some(Value::Num(a / b)),
                    (Ok(a), Ok(b)) => Some(Value::Num((a - b) / b)),
                }
            }
        }
    }
}

impl Builder<'_> {
    /// Counts the work of adding up: that of one round, and that of all
    /// rounds together.
    fn add_up(&mut self, work: u64) -> Result<(), String> {
        self.pivot_work = self.pivot_work.saturating_add(work);
        self.sorting.pivot_work = self.sorting.pivot_work.saturating_add(work);
        let most = self.limits.cells.saturating_mul(4);
        if self.pivot_work > most || self.sorting.pivot_work > most.saturating_mul(4) {
            return Err("there is too much to add up".into());
        }
        Ok(())
    }

    /// The value of a cell of the plan. `None` if it is not known.
    pub(super) fn plan_value(&self, sheet: usize, row: u32, col: u32) -> Option<Value> {
        if !self.unknown.is_empty() && self.unknown.contains(&(sheet, row, col)) {
            return None;
        }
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
        Some(Label::of(&self.plan_value(sheet, row, col)?))
    }

    /// Which records of the source count: those the filters let through.
    fn counted(&self, p: &PlanPivot, last: u32) -> Option<Vec<bool>> {
        let r = p.source.range;
        let records = (last - r.r1) as usize + usize::from(r.r2 > last);
        let mut counted = vec![true; records];
        for (f, labels) in &p.chosen {
            let f = FieldOf::new(&p.source, &p.groups, *f);
            for (i, counts) in counted.iter_mut().enumerate() {
                let row = r.r1 + 1 + i as u32;
                let label = if row > last {
                    f.blank()
                } else {
                    self.field_label(p.source.sheet, row, &f)?
                };
                *counts &= labels.contains(&label);
            }
        }
        Some(counted)
    }

    fn axis(&self, p: &PlanPivot, fields: &[String], last: u32, counted: &[bool]) -> Option<Axis> {
        let r = p.source.range;
        let cols: Vec<FieldOf> = fields
            .iter()
            .filter_map(|f| p.fields.iter().position(|x| x == f))
            .map(|i| FieldOf::new(&p.source, &p.groups, i))
            .collect();
        let mut labels: Vec<Vec<(Label, From)>> = Vec::new();
        // For each field, the index of the label of each record.
        let mut of: Vec<Vec<u32>> = Vec::new();
        for c in &cols {
            if let Some(g) = c.group {
                // All of them are there, with or without values.
                let mut mine: Vec<u32> = Vec::new();
                for row in r.r1 + 1..=last {
                    let Label::Group(i) = self.field_label(p.source.sheet, row, c)? else {
                        return None;
                    };
                    mine.push(i);
                }
                if r.r2 > last {
                    mine.push(0);
                }
                let at = p.groups.iter().position(|o| o.field == g.field)?;
                let all = 0..g.labels.len() as u32;
                labels.push(all.map(|i| (Label::Group(i), From::Group(at))).collect());
                of.push(mine);
                continue;
            }
            let col = c.col;
            let mut seen: HashMap<Label, u32> = HashMap::new();
            let mut list: Vec<(Label, From)> = Vec::new();
            let mut mine: Vec<u32> = Vec::new();
            for row in r.r1 + 1..=last {
                let l = self.label(p.source.sheet, row, col)?;
                let i = *seen.entry(l.clone()).or_insert_with(|| {
                    list.push((l, From::Cell(CellRef::new(row, col))));
                    list.len() as u32 - 1
                });
                mine.push(i);
            }
            if r.r2 > last {
                // The empty rows of the source are one record.
                let i = *seen.entry(Label::Blank).or_insert_with(|| {
                    list.push((Label::Blank, From::Nowhere));
                    list.len() as u32 - 1
                });
                mine.push(i);
            }
            let mut order: Vec<u32> = (0..list.len() as u32).collect();
            let names: Vec<Label> = list.iter().map(|l| l.0.clone()).collect();
            let arranged = Label::arrange(&names);
            order.sort_by(|a, b| arranged(&names[*a as usize], &names[*b as usize]));
            let mut place = vec![0u32; list.len()];
            for (to, from) in order.iter().enumerate() {
                place[*from as usize] = to as u32;
            }
            labels.push(order.iter().map(|i| list[*i as usize].clone()).collect());
            of.push(mine.into_iter().map(|i| place[i as usize]).collect());
        }
        // A group is known by the one around it and its own label.
        let mut groups: HashMap<(u32, u32), u32> = HashMap::new();
        let mut paths: Vec<Vec<u32>> = Vec::with_capacity(counted.len());
        let mut leaves: Vec<(Vec<u32>, usize)> = Vec::new();
        for (i, counts) in counted.iter().enumerate() {
            if !counts {
                paths.push(Vec::new());
                continue;
            }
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
            groups,
        })
    }

    /// The text and the look of a label of the source.
    fn label_cell(&self, p: &PlanPivot, l: &(Label, From)) -> (Content, Option<String>) {
        if let (Label::Group(i), From::Group(at)) = l {
            return (
                Content::Text(p.groups[*at].labels[*i as usize].clone()),
                None,
            );
        }
        let blank = || Content::Text(words(self.fmt.locale.lang).blank.into());
        let From::Cell(at) = l.1 else {
            return (blank(), None);
        };
        if l.0 == Label::Blank {
            return (blank(), None);
        }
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

    /// Works out a pivot table. Says why if it cannot.
    pub(super) fn fill_pivot(&mut self, si: usize, p: &PlanPivot) -> Result<Fill, String> {
        let words = words(self.fmt.locale.lang);
        let r = p.source.range;
        let last = r.r2.min(self.filled_rows(p.source.sheet) - 1).max(r.r1);
        let unknown = || "its source holds formulas that are not calculated here".to_owned();
        let places =
            (p.rows.len() as u64 + 1) * (p.columns.len() as u64 + 1) + p.filters.len() as u64;
        // Fields that stand nowhere in the table and have a slicer.
        let aside: Vec<String> = p
            .slicers
            .iter()
            .map(|f| &p.fields[*f])
            .filter(|f| !p.rows.contains(f) && !p.columns.contains(f) && !p.filters.contains(f))
            .cloned()
            .collect();
        let places = places + (aside.len() + p.chosen.len()) as u64;
        let work = u64::from(last - r.r1 + 1) * places * p.values.len() as u64;
        // Long labels take their time to be put in order.
        let fields = p.rows.iter().chain(&p.columns).chain(&p.filters);
        let fields = fields.chain(&aside);
        let fields = fields.filter_map(|f| p.fields.iter().position(|x| x == f));
        let fields = fields.map(|f| p.column(f));
        let long = self.label_bytes(&p.source, fields, last) / 8;
        let labels: usize = p.groups.iter().map(|g| g.labels.len()).sum();
        let work = work.saturating_add(long).saturating_add(labels as u64);
        self.add_up(work)?;
        let counted = self.counted(p, last).ok_or_else(unknown)?;
        let axis = |fields: &[String]| self.axis(p, fields, last, &counted).ok_or_else(unknown);
        let rows = axis(&p.rows)?;
        let cols = axis(&p.columns)?;
        let mut filters = Vec::new();
        for f in p.filters.iter().chain(&aside) {
            filters.push(axis(std::slice::from_ref(f))?);
        }
        let n = p.values.len();

        // ----- the shape of the table -----
        let compact = p.layout == PivotLayout::Compact;
        let (nr, nc) = (p.rows.len(), p.columns.len());
        let label_cols = match (nr, nc) {
            (0, 0) => 0,
            // Without fields down the side the column names the only value.
            (0, _) if n > 1 => 0,
            _ if compact => 1,
            _ => nr.max(1),
        } as u32;
        // Several values have a line of their own above, with or without
        // fields across the top.
        let heads = 1 + nc as u32 + u32::from(n > 1);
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
        // A calculated field adds up the fields it reads.
        let mut at: Vec<u32> = Vec::new();
        let mut slots: Vec<std::ops::Range<usize>> = Vec::new();
        for v in &p.values {
            let start = at.len();
            match &v.calc {
                Some(c) => at.extend(c.reads.iter().map(|r| p.source.range.c1 + r.1 as u32)),
                None => {
                    let f = p.fields.iter().position(|f| *f == v.field);
                    at.extend(f.map(|f| r.c1 + f as u32));
                }
            }
            slots.push(start..at.len());
        }
        let n_sums = at.len();
        // The sums calculated fields read come on top of those counted.
        let places = (p.rows.len() as u64 + 1) * (p.columns.len() as u64 + 1);
        let more = n_sums.saturating_sub(n) as u64;
        self.add_up(u64::from(last - r.r1 + 1) * places * more)?;
        let mut tallies: HashMap<(u32, u32), Vec<Tally>> = HashMap::new();
        for (i, (down, across)) in rows.paths.iter().zip(&cols.paths).enumerate() {
            let row = r.r1 + 1 + i as u32;
            if row > last || !counted[i] {
                continue;
            }
            let values: Vec<Value> = at
                .iter()
                .map(|c| self.plan_value(p.source.sheet, row, *c))
                .collect::<Option<_>>()
                .ok_or_else(unknown)?;
            for &a in down {
                for &b in across {
                    let t = tallies
                        .entry((a, b))
                        .or_insert_with(|| vec![Tally::NEW; n_sums]);
                    for (t, v) in t.iter_mut().zip(&values) {
                        t.add(v);
                    }
                }
            }
        }
        let calcs: u64 = p
            .values
            .iter()
            .filter_map(|v| v.calc.as_ref())
            .map(Self::calc_steps)
            .sum();
        self.add_up((tallies.len() as u64).saturating_mul(calcs * 16))?;
        let mut done: Tallies = HashMap::with_capacity(tallies.len());
        for (key, t) in tallies {
            let results = (p.values.iter().zip(&slots))
                .map(|(v, slot)| match &v.calc {
                    Some(c) => self.calc_value(c, &t[slot.clone()]).map(Some).ok_or(()),
                    None => Ok(t.get(slot.start).and_then(|t| t.result(v.function))),
                })
                .collect::<Result<Vec<_>, ()>>()
                .map_err(|()| "a calculated field gives what Heseb cannot tell".to_owned())?;
            done.insert(key, results);
        }
        let tallies = done;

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
            let labels = filters[i].labels.first().map_or(&[][..], Vec::as_slice);
            let chosen = p.chosen.iter().find(|c| p.fields[c.0] == *f);
            let mut shown = labels
                .iter()
                .filter(|l| chosen.is_none_or(|c| c.1.contains(&l.0)));
            let (content, format, indent) = match (shown.next(), shown.count() + 1) {
                (None, _) => (text(words.all), None, 0),
                (_, n) if n == labels.len() => (text(words.all), None, 0),
                (Some(l), 1) => {
                    let (content, format) = self.label_cell(p, l);
                    (content, format, 1)
                }
                _ => (text(words.several), None, 0),
            };
            out.push((row, left + 1, content, format, indent));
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
            if n > 1 {
                // The caption of the values, which the file names.
                out.push((top, first, text(VALUES), None, 0));
            }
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
                let more = (n > 1).then_some(VALUES);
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
        let shows: Vec<Option<ShownAs>> = (p.values.iter().enumerate())
            .map(|(j, v)| {
                let show = v.show.as_ref()?;
                Some(ShownAs::new(p, show, j, [&rows, &cols], &tallies))
            })
            .collect();
        // Those that go along a field look at all its labels.
        let along: u64 = shows.iter().flatten().map(ShownAs::steps).sum();
        self.add_up(along.saturating_mul((lines.len() * columns.len()) as u64))?;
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
                let t = tallies.get(&(a, *across));
                for (j, v) in p.values.iter().enumerate() {
                    let number = match &shows[j] {
                        Some(s) => s.shown([l, &columns[c]]),
                        None => t.and_then(|t| t[j].clone()),
                    };
                    if let Some(number) = number {
                        let content = match number {
                            Value::Num(n) => Content::Number(n),
                            Value::Err(e) => Content::Error(e),
                            _ => Content::Blank,
                        };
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
            raws: Vec::new(),
        };
        let names = p.rows.iter().chain(&p.columns).chain(&p.filters);
        let names = names.chain(&aside);
        let lists = [&rows, &cols].into_iter().chain(&filters);
        for (name, list) in names.zip(lists.flat_map(|a| &a.labels)) {
            if let Some(field) = p.fields.iter().position(|f| f == name) {
                let labels = self.pivot_labels(p, field, list);
                for l in &labels {
                    out.fits(&l.content);
                }
                shape.labels.push((field, labels));
            }
        }
        // What was put together is in the file as well.
        let mut bases: Vec<usize> = p.groups.iter().map(|g| g.base).collect();
        bases.sort_unstable();
        bases.dedup();
        for base in bases {
            let numbers = p.groups.iter().any(|g| g.field == base);
            if !numbers && shape.labels.iter().any(|l| l.0 == base) {
                continue;
            }
            self.add_up(u64::from(last - r.r1 + 1))?;
            let plain = PlanPivot {
                groups: Vec::new(),
                ..p.clone()
            };
            let name = &p.fields[base..=base];
            let list = self.axis(&plain, name, last, &counted);
            let list = list.ok_or_else(unknown)?;
            let labels = self.pivot_labels(&plain, base, &list.labels[0]);
            for l in &labels {
                out.fits(&l.content);
            }
            match numbers {
                true => shape.raws.push((base, labels)),
                false => shape.labels.push((base, labels)),
            }
        }
        if out.full {
            return Err("its labels are too long".into());
        }
        let text = (self.limits.text_bytes - out.left) - self.text;
        let mut cells = Vec::with_capacity(out.list.len());
        for (row, col, content, format, label) in out.list {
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
            cells.push(((row, col), cell));
        }
        Ok(Fill {
            cells,
            text,
            body,
            shape: Box::new(shape),
        })
    }

    /// The labels of a field as the file describes them.
    fn pivot_labels(&self, p: &PlanPivot, field: usize, list: &[(Label, From)]) -> Vec<PivotLabel> {
        let chosen = p.chosen.iter().find(|c| c.0 == field);
        let row = |i: &u32| match list[*i as usize].1 {
            From::Cell(c) => c.row,
            From::Group(_) => *i,
            From::Nowhere => u32::MAX,
        };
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
                    hidden: chosen.is_some_and(|c| !c.1.contains(&l.0)),
                }
            })
            .collect()
    }

    /// A label as text, for the total of its group.
    fn label_text(&self, p: &PlanPivot, l: &(Label, From)) -> String {
        match l.1 {
            From::Group(_) => match self.label_cell(p, l).0 {
                Content::Text(t) => t,
                _ => String::new(),
            },
            From::Cell(at) if l.0 != Label::Blank => self.shown(p.source.sheet, at.row, at.col),
            _ => words(self.fmt.locale.lang).blank.to_owned(),
        }
    }
}
