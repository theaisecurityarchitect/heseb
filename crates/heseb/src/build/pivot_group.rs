//! Fields of pivot tables whose values are put together: days by month or by
//! year, numbers by steps.
//!
//! Excel works the groups out again when it opens the file, so they have to
//! be the same ones: where they begin, how many there are, and what stands
//! in which.

use super::pivot::Missing;
use super::pivot_fill::Label;
use super::*;
use crate::model::{Pivot, PivotBy, PivotField, PivotUnit};

/// The most groups of one field.
const MAX_GROUPS: f64 = 10_000.0;

/// A field whose values are put together.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanGroup {
    /// The field, as a place in the fields of the pivot table: for numbers
    /// the column itself, for parts of a date a field of its own behind the
    /// columns of the source.
    pub field: usize,
    /// The column of the source it comes from.
    pub base: usize,
    /// How the values are put together.
    pub by: GroupBy,
    /// Where the groups begin.
    pub start: f64,
    /// Where they end.
    pub end: f64,
    /// Whether the two come from the values.
    pub auto: [bool; 2],
    /// The labels: what lies before the start and the empty cells, the
    /// groups, and what lies behind the end.
    pub labels: Vec<String>,
    /// Other names of the labels.
    pub(super) also: HashMap<String, u32>,
}

/// How values are put together.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GroupBy {
    /// Numbers, by steps.
    Steps(f64),
    /// Dates, by so many days.
    Days(f64),
    /// Dates and times by a part of them.
    Unit(PivotUnit),
}

/// What a column holds that is put together.
#[derive(Debug, Clone, Copy)]
struct Seen {
    least: f64,
    most: f64,
    whole: bool,
    blank: bool,
}

impl PivotUnit {
    /// From the finest to the coarsest, as Excel puts them.
    pub(crate) const ALL: [Self; 7] = [
        Self::Seconds,
        Self::Minutes,
        Self::Hours,
        Self::Days,
        Self::Months,
        Self::Quarters,
        Self::Years,
    ];

    fn rank(self) -> usize {
        Self::ALL.iter().position(|u| *u == self).unwrap_or(0)
    }

    /// The name of the field, in front of that of the column.
    const fn heading(self, german: bool) -> &'static str {
        match (self, german) {
            (Self::Seconds, false) => "Seconds",
            (Self::Minutes, false) => "Minutes",
            (Self::Hours, false) => "Hours",
            (Self::Days, false) => "Days",
            (Self::Months, false) => "Months",
            (Self::Quarters, false) => "Quarters",
            (Self::Years, false) => "Years",
            (Self::Seconds, true) => "Sekunden",
            (Self::Minutes, true) => "Minuten",
            (Self::Hours, true) => "Stunden",
            (Self::Days, true) => "Tage",
            (Self::Months, true) => "Monate",
            (Self::Quarters, true) => "Quartale",
            (Self::Years, true) => "Jahre",
        }
    }
}

impl PlanGroup {
    /// Whether it is the one asked for by these words.
    pub(super) fn is(&self, by: PivotBy) -> bool {
        match (self.by, by) {
            (GroupBy::Unit(a), PivotBy::Unit(b)) => a == b,
            (GroupBy::Days(_) | GroupBy::Steps(_), PivotBy::Steps(_)) => true,
            _ => false,
        }
    }

    /// The group a value stands in.
    pub(super) fn place(&self, v: &Value) -> u32 {
        let Value::Num(v) = *v else { return 0 };
        let last = self.labels.len() as u32 - 1;
        if v < self.start {
            return 0;
        }
        let within = |step: f64| {
            let k = ((v - self.start) / step).floor();
            if k + 1.0 < f64::from(last) {
                k as u32 + 1
            } else {
                last
            }
        };
        match self.by {
            GroupBy::Steps(step) => {
                let groups = f64::from(last - 1);
                // The last group takes in the end if that is where it stops.
                if self.start + groups * step == self.end {
                    match v > self.end {
                        true => last,
                        false => within(step).min(last - 1),
                    }
                } else {
                    within(step)
                }
            }
            GroupBy::Days(step) => within(step),
            GroupBy::Unit(unit) => {
                let Some((y, m, d, h, min, s)) = date::moment(v) else {
                    return last;
                };
                if v > self.end {
                    return last;
                }
                match unit {
                    PivotUnit::Seconds => s + 1,
                    PivotUnit::Minutes => min + 1,
                    PivotUnit::Hours => h + 1,
                    PivotUnit::Days => day_of_leap_year(m, d),
                    PivotUnit::Months => m,
                    PivotUnit::Quarters => (m - 1) / 3 + 1,
                    PivotUnit::Years => {
                        let first = date::moment(self.start).map_or(y, |m| m.0);
                        ((y - first).max(0) as u32 + 1).min(last)
                    }
                }
            }
        }
    }

    /// The group with this label.
    pub(super) fn find(&self, label: &str) -> Option<u32> {
        let label = label.trim().to_lowercase();
        let own = self.labels.iter().position(|l| l.to_lowercase() == label);
        own.map(|i| i as u32)
            .or_else(|| self.also.get(&label).copied())
    }
}

/// The days of the months of a leap year.
const DAYS: [u32; 12] = [31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

/// The number of a day in a leap year, from 1.
fn day_of_leap_year(month: u32, day: u32) -> u32 {
    let before: u32 = DAYS.iter().take(month as usize - 1).sum();
    before + day
}

/// A day as the labels of groups write it.
fn day(serial: f64, german: bool) -> String {
    let (y, m, d, ..) = date::moment(serial).unwrap_or((1900, 1, 1, 0, 0, 0));
    match german {
        true => format!("{d:02}.{m:02}.{:02}", y % 100),
        false => format!("{m}/{d}/{y}"),
    }
}

/// The labels of the groups of a part of a date, without the first and the
/// last.
fn unit_labels(unit: PivotUnit, start: f64, end: f64, german: bool) -> Vec<String> {
    let months: [&str; 12] = match german {
        true => [
            "Jan", "Feb", "Mär", "Apr", "Mai", "Jun", "Jul", "Aug", "Sep", "Okt", "Nov", "Dez",
        ],
        false => [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ],
    };
    let year = |n| date::moment(n).map_or(1900, |m| m.0);
    match unit {
        PivotUnit::Seconds | PivotUnit::Minutes => (0..60).map(|n| format!(":{n:02}")).collect(),
        PivotUnit::Hours if german => (0..24).map(|n| format!("{n:02}")).collect(),
        PivotUnit::Hours => (0..24)
            .map(|n| {
                let half = if n < 12 { "AM" } else { "PM" };
                format!("{} {half}", (n + 11) % 12 + 1)
            })
            .collect(),
        PivotUnit::Days => (months.iter().zip(DAYS))
            .flat_map(|(m, days)| {
                (1..=days).map(move |d| match german {
                    true => format!("{d:02}. {m}"),
                    false => format!("{d}-{m}"),
                })
            })
            .collect(),
        PivotUnit::Months => months.iter().map(|m| (*m).to_owned()).collect(),
        PivotUnit::Quarters => {
            let word = if german { "Qrtl" } else { "Qtr" };
            (1..=4).map(|n| format!("{word}{n}")).collect()
        }
        PivotUnit::Years => (year(start)..=year(end)).map(|y| y.to_string()).collect(),
    }
}

impl Builder<'_> {
    /// A number in a label of a group.
    fn group_number(&self, n: f64) -> String {
        // As Excel writes numbers that are part of a text: 15 digits.
        let text = display_text(&Content::Number(n), &StyleProps::default(), &self.fmt);
        text.trim().to_owned()
    }

    /// The first and the last date of a column, or what else it holds.
    pub(super) fn date_span(
        &self,
        source: &ChartRange,
        (f, name): (usize, &str),
        last: u32,
    ) -> Result<(f64, f64), String> {
        let (seen, kind) = self.group_values(source, f, last);
        match (seen, kind) {
            (_, GroupKind::Other(row)) => Err(format!(
                "\"{name}\" holds something else than a date in {}{}",
                col_name(source.range.c1 + f as u32),
                row + 1
            )),
            (_, GroupKind::Mixed) => Err(format!("\"{name}\" holds dates and other numbers")),
            (Some(s), GroupKind::Dates) => Ok((s.least, s.most)),
            _ => Err(format!("\"{name}\" holds no dates")),
        }
    }

    /// Reads a column that is put together. Says what is in the way.
    fn group_values(&self, source: &ChartRange, f: usize, last: u32) -> (Option<Seen>, GroupKind) {
        let col = source.range.c1 + f as u32;
        let mut seen: Option<Seen> = None;
        let mut blank = source.range.r2 > last;
        let (mut dates, mut plain, mut other) = (false, false, None);
        // Whether the cells of a style show dates.
        let mut styles: HashMap<u32, bool> = HashMap::new();
        for row in source.range.r1 + 1..=last {
            let n = match self.plan_value(source.sheet, row, col) {
                Some(Value::Num(n)) => n,
                Some(Value::Empty) => {
                    blank = true;
                    continue;
                }
                Some(Value::Text(t)) if t.is_empty() => {
                    blank = true;
                    continue;
                }
                // It is asked again when it is known.
                None => continue,
                Some(_) => {
                    other.get_or_insert(row);
                    continue;
                }
            };
            let style = (self.sheets[source.sheet].cells.get(&(row, col))).map_or(0, |c| c.style);
            let date = *styles.entry(style).or_insert_with(|| {
                let format = self.styles[style as usize].format.as_deref();
                format.is_some_and(numfmt::is_date_format)
            });
            dates |= date;
            plain |= !date;
            let s = seen.get_or_insert(Seen {
                least: n,
                most: n,
                whole: true,
                blank: false,
            });
            s.least = s.least.min(n);
            s.most = s.most.max(n);
            s.whole &= n.fract() == 0.0;
        }
        if let Some(s) = &mut seen {
            s.blank = blank;
        }
        let kind = match (other, dates, plain) {
            (Some(row), ..) => GroupKind::Other(row),
            (None, true, true) => GroupKind::Mixed,
            (None, true, false) => GroupKind::Dates,
            _ => GroupKind::Numbers,
        };
        (seen, kind)
    }

    /// The fields of a pivot table that are put together. The places of the
    /// new fields are added to `fields`, and all the names they go by to
    /// `names`.
    pub(super) fn pivot_groups(
        &mut self,
        p: &Pivot,
        source: &ChartRange,
        last: u32,
        fields: &mut Vec<String>,
        names: &mut HashMap<String, usize>,
        path: &str,
    ) -> Option<(Vec<PlanGroup>, Vec<Missing>)> {
        let mut asked: Vec<(usize, Vec<(&PivotField, PivotBy, String)>)> = Vec::new();
        for (key, list) in [
            ("rows", &p.rows),
            ("columns", &p.columns),
            ("filters", &p.filters),
        ] {
            for (i, spec) in list.iter().enumerate() {
                let spec = &spec.0;
                let fp = format!("{path}/{key}/{i}");
                let Some(by) = spec.by else {
                    if spec.from.is_some() || spec.to.is_some() {
                        self.err(
                            &fp,
                            "\"from\" and \"to\" belong to \"by\"",
                            Some("such as { \"field\": \"Age\", \"by\": 10, \"from\": 0 }".into()),
                        );
                        return None;
                    }
                    continue;
                };
                // One that is not there is told later.
                let Some(&f) = names.get(&spec.field.trim().to_lowercase()) else {
                    continue;
                };
                match asked.iter_mut().find(|a| a.0 == f) {
                    Some(a) => a.1.push((spec, by, fp)),
                    None => asked.push((f, vec![(spec, by, fp)])),
                }
            }
        }
        let mut groups = Vec::new();
        let mut missing = Vec::new();
        let german = self.fmt.locale.lang == "de";
        for (base, mut all) in asked {
            let first = all[0].2.clone();
            let rows = u64::from(last).saturating_sub(u64::from(source.range.r1));
            if !self.spend_rows(rows, &first) {
                return None;
            }
            let (seen, kind) = self.group_values(source, base, last);
            let name = fields[base].clone();
            let problem = match kind {
                GroupKind::Other(row) => Some((
                    format!(
                        "\"{name}\" cannot be grouped: {}{} holds something else than a number or a date",
                        col_name(source.range.c1 + base as u32),
                        row + 1
                    ),
                    "Excel groups only columns of numbers or dates, and empty cells",
                )),
                GroupKind::Mixed => Some((
                    format!("\"{name}\" cannot be grouped: it holds dates and other numbers"),
                    "give all its cells a date format, or none",
                )),
                GroupKind::Numbers
                    if seen.is_some() && all.iter().any(|a| matches!(a.1, PivotBy::Unit(_))) =>
                {
                    Some((
                        format!("\"{name}\" holds numbers, which are grouped by steps"),
                        "such as \"by\": 10; dates need a date format",
                    ))
                }
                _ => None,
            };
            if let Some((message, hint)) = problem {
                missing.push((first.clone(), message, hint.to_owned()));
                continue;
            }
            let steps = all.iter().filter_map(|a| match a.1 {
                PivotBy::Steps(n) => Some(n),
                PivotBy::Unit(_) => None,
            });
            let step = steps.fold(None, |_, n| Some(n));
            if step.is_some() && all.len() > 1 {
                self.err(
                    &all[1].2,
                    format!("\"{name}\" is grouped by steps, which go with no other groups of it"),
                    Some(
                        "group a date by \"years\", \"months\" and so on, or by a number of days"
                            .into(),
                    ),
                );
                return None;
            }
            let dates = !matches!(kind, GroupKind::Numbers) || step.is_none();
            if let Some(n) = step
                && (!(n > 0.0 && n.is_finite()) || dates && !(n.fract() == 0.0 && n <= 32_767.0))
            {
                let what = match dates {
                    true => "dates are grouped by 1 to 32767 whole days",
                    false => "the steps of groups are above 0",
                };
                self.err(&format!("{first}/by"), what, None);
                return None;
            }
            // ----- where the groups begin and end -----
            let mut own: [Option<f64>; 2] = [None, None];
            for (i, key) in ["from", "to"].into_iter().enumerate() {
                for (spec, _, fp) in &all {
                    let Some(v) = (if i == 0 { &spec.from } else { &spec.to }) else {
                        continue;
                    };
                    let kp = format!("{fp}/{key}");
                    let n = match v {
                        Json::String(_) => None,
                        v => match self.filter_value(v, &kp)? {
                            FilterValue::Number(n) => Some(n),
                            FilterValue::Text(_) => None,
                        },
                    };
                    let Some(n) = n else {
                        self.err(
                            &kp,
                            "groups begin and end at a number or a date",
                            Some("such as 0 or { \"date\": \"2026-01-01\" }".into()),
                        );
                        return None;
                    };
                    if own[i].is_some_and(|o| o != n) {
                        self.err(
                            &kp,
                            format!("all the groups of \"{name}\" begin and end at the same place"),
                            None,
                        );
                        return None;
                    }
                    own[i] = Some(n);
                }
            }
            let seen = seen.unwrap_or(Seen {
                least: 0.0,
                most: 1.0,
                whole: true,
                blank: false,
            });
            let start = own[0].unwrap_or(seen.least);
            let end = own[1].unwrap_or(match (dates, seen.whole) {
                (true, true) => seen.most + 1.0,
                (false, _) if seen.most == start => start + 1.0,
                _ => seen.most,
            });
            let day_range = date::first_day()..=date::last_day();
            let place = match own {
                [None, Some(_)] => format!("{first}/to"),
                [Some(_), _] => format!("{first}/from"),
                _ => first.clone(),
            };
            if dates && !(day_range.contains(&start) && day_range.contains(&end)) {
                self.err(&place, "this is not a date Excel knows", None);
                return None;
            }
            if end < start || end == start && !dates {
                self.err(
                    &place,
                    format!(
                        "the groups of \"{name}\" would end at {} before they begin at {}",
                        self.group_number(end),
                        self.group_number(start)
                    ),
                    None,
                );
                return None;
            }
            let auto = [own[0].is_none(), own[1].is_none()];
            if let Some(n) = step {
                let count = ((end - start) / n).ceil().max(1.0);
                if count.is_nan() || count > MAX_GROUPS {
                    self.err(
                        &format!("{first}/by"),
                        format!("\"{name}\" would have more than {MAX_GROUPS} groups"),
                        Some("take larger steps".into()),
                    );
                    return None;
                }
                if !self.spend_rows(count as u64, &first) {
                    return None;
                }
            }
            // ----- the groups -----
            all.sort_by_key(|a| match a.1 {
                PivotBy::Unit(u) => u.rank(),
                PivotBy::Steps(_) => 0,
            });
            for (_, by, fp) in all {
                let (by, unit) = match by {
                    PivotBy::Steps(n) if dates => (GroupBy::Days(n), Some(PivotUnit::Days)),
                    PivotBy::Steps(n) => (GroupBy::Steps(n), None),
                    PivotBy::Unit(u) => (GroupBy::Unit(u), Some(u)),
                };
                let field = match unit {
                    None => base,
                    Some(unit) => {
                        let plain = format!("{} ({name})", unit.heading(german));
                        let other = format!("{} ({name})", unit.heading(!german));
                        let mut found = plain.clone();
                        let mut n = 2;
                        while names.contains_key(&found.to_lowercase()) {
                            found = format!("{plain}{n}");
                            n += 1;
                        }
                        if utf16_len(&found) > 255 {
                            self.err(
                                &fp,
                                format!("the name \"{found}\" is longer than 255 characters"),
                                None,
                            );
                            return None;
                        }
                        let field = fields.len();
                        names.insert(found.to_lowercase(), field);
                        names.entry(other.to_lowercase()).or_insert(field);
                        fields.push(found);
                        field
                    }
                };
                let (labels, also) = self.group_labels(by, start, end, auto, &seen);
                groups.push(PlanGroup {
                    field,
                    base,
                    by,
                    start,
                    end,
                    auto,
                    labels,
                    also,
                });
            }
        }
        Some((groups, missing))
    }

    /// The labels of groups, and other names they go by.
    fn group_labels(
        &self,
        by: GroupBy,
        start: f64,
        end: f64,
        auto: [bool; 2],
        seen: &Seen,
    ) -> (Vec<String>, HashMap<String, u32>) {
        let german = self.fmt.locale.lang == "de";
        let mut labels = Vec::new();
        let mut also = HashMap::new();
        match by {
            GroupBy::Unit(unit) => {
                labels.push(format!("<{}", day(start, german)));
                labels.extend(unit_labels(unit, start, end, german));
                labels.push(format!(">{}", day(end, german)));
                let others = unit_labels(unit, start, end, !german);
                for (i, l) in others.into_iter().enumerate() {
                    also.insert(l.to_lowercase(), i as u32 + 1);
                }
                if unit == PivotUnit::Quarters {
                    also.extend((1..=4).map(|n| (format!("q{n}"), n)));
                }
                if unit == PivotUnit::Months {
                    for months in [&numfmt::Locale::EN.months, &self.fmt.locale.months] {
                        let all = months.iter().zip(1..);
                        also.extend(all.map(|(m, i)| (m.to_lowercase(), i)));
                    }
                }
            }
            GroupBy::Days(step) => {
                labels.push(format!("<{}", day(start, german)));
                let count = ((end - start) / step).ceil().max(1.0);
                for i in 0..count as u64 {
                    let from = start + i as f64 * step;
                    let to = (from + step - 1.0).min(end);
                    labels.push(format!("{} - {}", day(from, german), day(to, german)));
                }
                labels.push(format!(">{}", day(end, german)));
            }
            GroupBy::Steps(step) => {
                let count = ((end - start) / step).ceil().max(1.0);
                let exact = start + count * step == end;
                let top = if exact { end } else { start + count * step };
                let whole =
                    seen.whole && start.fract() == 0.0 && end.fract() == 0.0 && step.fract() == 0.0;
                let blank = pivot_fill::words(self.fmt.locale.lang).blank;
                let before = format!("<{}", self.group_number(start));
                labels.push(match (seen.blank, auto[0]) {
                    (false, _) => before,
                    (true, true) => blank.to_owned(),
                    (true, false) => {
                        format!("{before} {} {blank}", if german { "oder" } else { "or" })
                    }
                });
                for i in 0..count as u64 {
                    let from = start + i as f64 * step;
                    let to = start + (i + 1) as f64 * step;
                    let to = match whole && !(exact && i + 1 == count as u64) {
                        true => to - 1.0,
                        false => to,
                    };
                    labels.push(format!(
                        "{}-{}",
                        self.group_number(from),
                        self.group_number(to)
                    ));
                }
                labels.push(format!(">{}", self.group_number(top)));
            }
        }
        (labels, also)
    }

    /// The label of a record of a source in a field.
    pub(super) fn field_label(&self, sheet: usize, row: u32, f: &FieldOf<'_>) -> Option<Label> {
        let v = self.plan_value(sheet, row, f.col)?;
        Some(match f.group {
            None => Label::of(&v),
            Some(g) => Label::Group(g.place(&v)),
        })
    }
}

/// What the cells of a column that is put together are.
enum GroupKind {
    Numbers,
    Dates,
    /// Dates and numbers that are none.
    Mixed,
    /// Something else in this row.
    Other(u32),
}

/// Where the labels of a field come from.
#[derive(Clone, Copy)]
pub(super) struct FieldOf<'a> {
    /// The column of the source, counted from that of the sheet.
    pub col: u32,
    /// How its values are put together.
    pub group: Option<&'a PlanGroup>,
}

impl<'a> FieldOf<'a> {
    pub(super) fn new(source: &ChartRange, groups: &'a [PlanGroup], f: usize) -> Self {
        let group = groups.iter().find(|g| g.field == f);
        Self {
            col: source.range.c1 + group.map_or(f, |g| g.base) as u32,
            group,
        }
    }

    /// The label of an empty cell.
    pub(super) const fn blank(&self) -> Label {
        match self.group {
            None => Label::Blank,
            Some(_) => Label::Group(0),
        }
    }
}
