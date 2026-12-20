//! Pivot tables that Heseb fills itself: how their numbers are added up, and
//! `GETPIVOTDATA`, which asks for one of them.

use std::cmp::Ordering;
use std::collections::HashSet;

use super::{ALL, FuncDef, MANY, func, open_question};
use crate::addr::CellRef;
use crate::formula::ast::ErrKind;
use crate::formula::engine::{R, Stop};
use crate::formula::eval::Cx;
use crate::formula::value::{AreaRef, Value, length, num_eq, parse_number, text_cmp};
use crate::model::PivotFunction;

/// The lists by which Excel orders names of months and weekdays, in lower
/// case; a name may be written in several ways.
const CALENDARS: [&[&str]; 8] = [
    &[
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep/sept", "oct", "nov", "dec",
    ],
    &[
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ],
    &[
        "jan/jän", "feb", "mrz/mär", "apr", "mai", "jun", "jul", "aug", "sep/sept", "okt", "nov",
        "dez",
    ],
    &[
        "januar/jänner",
        "februar",
        "märz",
        "april",
        "mai",
        "juni",
        "juli",
        "august",
        "september",
        "oktober",
        "november",
        "dezember",
    ],
    &["sun", "mon", "tue", "wed", "thu", "fri", "sat"],
    &[
        "sunday",
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
    ],
    &["mo", "di", "mi", "do", "fr", "sa", "so"],
    &[
        "montag",
        "dienstag",
        "mittwoch",
        "donnerstag",
        "freitag",
        "samstag/sonnabend",
        "sonntag",
    ],
];

/// A pivot table of the workbook, as far as `GETPIVOTDATA` minds.
#[derive(Debug, Clone)]
pub struct PivotInfo {
    /// The cells it may come to fill.
    pub room: AreaRef,
    /// The top left corner without the fields that filter the table.
    pub corner: CellRef,
    /// The cells it sums up, with the header row.
    pub source: AreaRef,
    /// The headers of the source in lower case.
    pub fields: Vec<String>,
    /// Those whose values are put together, as places in `fields`.
    pub grouped: Vec<usize>,
    /// The calculated fields.
    pub calcs: Vec<std::sync::Arc<crate::build::PlanCalc>>,
    /// The fields down the side, as places in `fields`.
    pub rows: Vec<usize>,
    /// The fields across the top.
    pub columns: Vec<usize>,
    /// The fields above the table that filter it.
    pub above: Vec<usize>,
    /// What is summed up: the place of the field, the heading in lower case
    /// and how, and whether something else than the number is shown.
    pub values: Vec<(usize, String, PivotFunction, bool)>,
    /// The fields by which the table is filtered, and the labels that count.
    pub chosen: Vec<(usize, HashSet<Label>)>,
    /// Whether the total of all rows is shown, at the end of each column.
    pub all_rows: bool,
    /// Whether the total of all columns is shown, at the end of each row.
    pub all_columns: bool,
    /// Whether what it sums up is not known yet.
    pub waits: bool,
}

/// A label, such that two cells with the same label have the same.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Label {
    /// A number by its bits.
    Number(u64),
    /// A text in lower case.
    Text(String),
    /// A truth value.
    Bool(bool),
    /// An error.
    Error(ErrKind),
    /// An empty cell.
    Blank,
    /// Values put together, by the number of the group.
    Group(u32),
}

impl Label {
    /// The label of a value.
    pub fn of(v: &Value) -> Self {
        match v {
            Value::Num(n) => Self::Number(if *n == 0.0 { 0 } else { n.to_bits() }),
            Value::Text(t) if t.is_empty() => Self::Blank,
            Value::Text(t) => Self::Text(t.to_lowercase()),
            Value::Bool(b) => Self::Bool(*b),
            Value::Err(e) => Self::Error(*e),
            _ => Self::Blank,
        }
    }

    fn rank(&self) -> u8 {
        match self {
            Self::Number(_) => 0,
            Self::Text(_) => 1,
            Self::Bool(_) => 2,
            Self::Error(_) => 3,
            Self::Blank => 4,
            Self::Group(_) => 5,
        }
    }

    /// Puts labels in their order: names of months or of weekdays in that
    /// of the calendar, if there are no other texts.
    pub fn arrange<'l>(list: &'l [Self]) -> impl Fn(&Self, &Self) -> Ordering + use<'l> {
        let texts = || {
            list.iter().filter_map(|l| match l {
                Self::Text(t) => Some(t.as_str()),
                _ => None,
            })
        };
        let place =
            |names: &[&str], t: &str| names.iter().position(|n| n.split('/').any(|n| n == t));
        let calendar = CALENDARS
            .iter()
            .find(|names| texts().take(100).all(|t| place(names, t).is_some()))
            .filter(|names| texts().all(|t| place(names, t).is_some()));
        move |a, b| match (a, b, calendar) {
            (Self::Text(x), Self::Text(y), Some(names)) => place(names, x)
                .cmp(&place(names, y))
                .then_with(|| a.order(b)),
            _ => a.order(b),
        }
    }

    /// The order in a pivot table.
    pub fn order(&self, o: &Self) -> Ordering {
        match (self, o) {
            (Self::Number(a), Self::Number(b)) => f64::from_bits(*a).total_cmp(&f64::from_bits(*b)),
            (Self::Text(a), Self::Text(b)) => text_cmp(a, b),
            (Self::Bool(a), Self::Bool(b)) => a.cmp(b),
            (Self::Error(a), Self::Error(b)) => a.code().cmp(&b.code()),
            (Self::Group(a), Self::Group(b)) => a.cmp(b),
            _ => self.rank().cmp(&o.rank()),
        }
    }
}

/// What has been counted so far of one field in one place.
#[derive(Debug, Clone, Copy)]
pub struct Tally {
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
    /// Nothing yet.
    pub const NEW: Self = Self {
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

    /// Adds a value.
    pub fn add(&mut self, v: &Value) {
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
    pub fn result(&self, f: PivotFunction) -> Option<Value> {
        use PivotFunction as F;
        if self.filled == 0 {
            return None;
        }
        let n = self.numbers as f64;
        let number = match (f, self.error) {
            (F::Count, _) => self.filled as f64,
            (F::CountNumbers, _) => n,
            (_, Some(e)) => return Some(Value::Err(e)),
            (F::Sum, _) => self.sum,
            (F::Max | F::Min | F::Product, _) if self.numbers == 0 => 0.0,
            (F::Max, _) => self.max,
            (F::Min, _) => self.min,
            (F::Product, _) => self.product,
            (F::Average | F::StdDevP | F::VarP, _) if self.numbers == 0 => {
                return Some(Value::Err(ErrKind::Div0));
            }
            (F::StdDev | F::Var, _) if self.numbers < 2 => {
                return Some(Value::Err(ErrKind::Div0));
            }
            (F::Average, _) => self.sum / n,
            (F::StdDev, _) => (self.squares / (n - 1.0)).max(0.0).sqrt(),
            (F::StdDevP, _) => (self.squares / n).max(0.0).sqrt(),
            (F::Var, _) => self.squares / (n - 1.0),
            (F::VarP, _) => self.squares / n,
        };
        Some(if number.is_finite() {
            Value::Num(number)
        } else {
            Value::Err(ErrKind::Num)
        })
    }
}

fn get(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let Some(pivots) = &cx.eng.pivots else {
        return Err(Stop::Unknown(
            "Heseb cannot calculate the function GETPIVOTDATA here".into(),
        ));
    };
    let Value::Ref(place) = a[1] else {
        return Err(ErrKind::Ref.into());
    };
    let Some(p) = pivots
        .iter()
        .find(|p| p.room.sheet == place.sheet && p.room.range.overlaps(&place.range))
    else {
        return Err(ErrKind::Ref.into());
    };
    if p.waits {
        return Err(Stop::Unknown(
            "the pivot table it asks is not calculated here".into(),
        ));
    }
    if place.range.area() != 1 || (place.range.r1, place.range.c1) != (p.corner.row, p.corner.col) {
        return Err(Stop::Unknown(
            "GETPIVOTDATA is calculated here if its second argument is the top left corner of the pivot table, below its filters".into(),
        ));
    }
    if a.len() % 2 == 1 {
        return Err(ErrKind::Ref.into());
    }
    // ----- what is asked for -----
    let name = cx.text(&a[0])?.trim().to_lowercase();
    let by_heading = p.values.iter().find(|v| v.1 == name);
    let mut by_field = p.values.iter().filter(|v| p.fields[v.0] == name);
    let (field, _, function, shown) = match (by_heading, by_field.next(), by_field.next()) {
        (Some(v), ..) | (None, Some(v), None) => v,
        (None, None, _) => return Err(ErrKind::Ref.into()),
        _ => {
            return Err(open_question(
                "for a field that is summed up in several ways",
            ));
        }
    };
    if *shown {
        return Err(open_question(
            "for a value that is shown as something else than its number",
        ));
    }
    let calc = p.calcs.iter().find(|c| c.field == *field);
    let grouped = |f: usize| p.grouped.contains(&f);
    if p.chosen.iter().any(|c| grouped(c.0)) {
        return Err(open_question(
            "for a pivot table that is filtered by groups",
        ));
    }
    let mut asked: Vec<(usize, Label)> = Vec::new();
    for pair in a[2..].as_chunks::<2>().0 {
        let name = cx.text(&pair[0])?.trim().to_lowercase();
        let Some(f) = p.fields.iter().position(|x| *x == name) else {
            return Err(ErrKind::Ref.into());
        };
        if grouped(f) {
            return Err(open_question("for a group of values"));
        }
        let item = match cx.scalar(&pair[1])? {
            Value::Err(e) => return Err(e.into()),
            v => Label::of(&v),
        };
        if asked.iter().any(|x| x.0 == f) || matches!(item, Label::Blank) {
            return Err(open_question("for these fields of a pivot table"));
        }
        if p.above.contains(&f) && p.chosen.iter().any(|c| c.0 == f) {
            return Err(open_question("for a field that filters a pivot table"));
        }
        if !p.rows.contains(&f) && !p.columns.contains(&f) {
            return Err(ErrKind::Ref.into());
        }
        asked.push((f, item));
    }
    // A number is shown for a group with all the groups around it, and for
    // everything where the total is shown.
    for (list, total) in [(&p.rows, p.all_rows), (&p.columns, p.all_columns)] {
        let has = |f: &usize| asked.iter().any(|x| x.0 == *f);
        let depth = list.iter().take_while(|f| has(f)).count();
        if list.iter().filter(|f| has(f)).count() != depth {
            return Err(ErrKind::Ref.into());
        }
        if depth == 0 && !list.is_empty() && !total {
            return Err(ErrKind::Ref.into());
        }
    }
    // ----- the number -----
    let source = cx.long(&Value::Ref(p.source))?;
    cx.eng
        .tick(source.rows as u64 * (asked.len() + p.chosen.len() + 1) as u64 * 4)?;
    let mut tally = Tally::NEW;
    // A calculated field adds up the columns it reads.
    let mut sums = vec![Tally::NEW; calc.map_or(0, |c| c.reads.len())];
    cx.eng.tick(source.rows as u64 * sums.len() as u64)?;
    // Whether the groups down the side and across the top are there.
    let (mut down, mut across, mut both) = (false, false, false);
    let mut alike = false;
    for r in 1..source.rows {
        let mut long = 0;
        let counts = p.chosen.iter().all(|(f, labels)| {
            let v = source.get(r, *f);
            long += length(v);
            labels.contains(&Label::of(v))
        });
        if !counts {
            cx.eng.tick(long)?;
            continue;
        }
        let mut fits = |list: &[usize], alike: &mut bool| {
            asked
                .iter()
                .filter(|x| list.contains(&x.0))
                .all(|(f, want)| {
                    let v = source.get(r, *f);
                    long += length(v);
                    let label = Label::of(v);
                    *alike |= label != *want && nearly(&label, want);
                    label == *want
                })
        };
        if calc.is_none()
            && let Value::Text(t) = source.get(r, *field)
        {
            cx.eng.tick(t.len() as u64 / 8)?;
        }
        let (d, c) = (fits(&p.rows, &mut alike), fits(&p.columns, &mut alike));
        cx.eng.tick(long)?;
        down |= d;
        across |= c;
        if d && c {
            both = true;
            match calc {
                Some(c) => {
                    for (t, (_, col)) in sums.iter_mut().zip(&c.reads) {
                        tally_text(cx, source.get(r, *col))?;
                        t.add(source.get(r, *col));
                    }
                }
                None => tally.add(source.get(r, *field)),
            }
        }
    }
    if alike {
        return Err(open_question(
            "for a label of a pivot table that is written another way",
        ));
    }
    if !(down && across) {
        return Err(ErrKind::Ref.into());
    }
    if let Some(c) = calc
        && both
    {
        return c
            .value(cx.eng, &sums)
            .ok_or_else(|| open_question("for this calculated field"));
    }
    match tally.result(*function) {
        Some(v) if both => Ok(v),
        _ => Err(open_question("for an empty place in a pivot table")),
    }
}

/// Counts the work of adding up a text.
fn tally_text(cx: &mut Cx, v: &Value) -> R<()> {
    if let Value::Text(t) = v {
        cx.eng.tick(t.len() as u64 / 8)?;
    }
    Ok(())
}

/// Whether a label and what is asked for are a number and its text.
fn nearly(a: &Label, b: &Label) -> bool {
    match (a, b) {
        (Label::Number(_), Label::Text(t)) | (Label::Text(t), Label::Number(_)) => {
            parse_number(t).is_some()
        }
        (Label::Number(a), Label::Number(b)) => num_eq(f64::from_bits(*a), f64::from_bits(*b)),
        // What an empty label is called depends on the language.
        (Label::Blank, Label::Text(t)) => t.starts_with('(') && t.ends_with(')'),
        (Label::Bool(_), Label::Text(_)) | (Label::Text(_), Label::Bool(_)) => true,
        (Label::Text(a), Label::Text(b)) => a.trim() == b.trim(),
        _ => false,
    }
}

/// The function.
pub const FUNCS: &[FuncDef] = &[func("GETPIVOTDATA", 2, MANY, ALL & !2, get)];
