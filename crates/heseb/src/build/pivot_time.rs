//! Timelines: bars of dates that filter pivot tables by a column of dates,
//! from one day to another.

use super::pivot::{Choice, Missing};
use super::*;
use crate::build::filter::FilterValue;
use crate::formula::functions::pivot::Label;
use crate::model::{FilterColumn, TextBox, Timeline, TimelineLevel};

/// A field of a pivot table that a timeline filters.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PlanTimed {
    /// The field, as a place in those of the source.
    pub field: usize,
    /// The first and the last day chosen, as whole days of the workbook.
    /// `None` if all are.
    pub days: Option<(i64, i64)>,
    /// The first day of the year of the first date, and the first day of
    /// the year after the last.
    pub bounds: (i64, i64),
    /// Whether the file counts days from 1904. Heseb counts them from 1900
    /// throughout.
    pub from_1904: bool,
}

impl PlanTimed {
    /// A day as a timeline writes it: as the calendar has it. (Excel
    /// writes the number the cells have as a day counted from 1900, also
    /// where they count from 1904, but reads the calendar.)
    pub fn moment(&self, day: i64) -> String {
        let (y, m, d) = crate::date::ymd_from_serial(day as f64).unwrap_or((1900, 1, 1));
        format!("{y:04}-{m:02}-{d:02}T00:00:00")
    }

    /// A day as the cells of the file count it.
    pub fn stored(&self, day: i64) -> i64 {
        if self.from_1904 {
            day - crate::date::FROM_1904 as i64
        } else {
            day
        }
    }
}

/// The first day of the year of a day, or of a year later.
pub(crate) fn year_start(day: f64, later: i64) -> Option<i64> {
    let (y, _, _) = crate::date::ymd_from_serial(day)?;
    Some(crate::date::serial_from_ymd(y + later, 1, 1)? as i64)
}

impl Builder<'_> {
    /// Checks a field that a timeline filters, and reads the days its
    /// `filter` lets through, which have to be `between` two dates. What
    /// may come right once formulas are calculated goes to `missing`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn pivot_timed(
        &mut self,
        source: &ChartRange,
        (field, name): (usize, &str),
        sources: usize,
        rule: Option<&FilterColumn>,
        last: u32,
        missing: &mut Vec<Missing>,
        path: &str,
    ) -> Option<(PlanTimed, Option<Choice>)> {
        if field >= sources {
            self.err(
                path,
                format!("a timeline filters by a column of the source, and \"{name}\" is none"),
                Some("name the column of dates itself".into()),
            );
            return None;
        }
        let rows = u64::from(last).saturating_sub(u64::from(source.range.r1));
        if !self.spend_rows(rows.saturating_mul(2), path) {
            return None;
        }
        let bounds = match self.date_span(source, (field, name), last) {
            Ok((least, most)) => {
                let first = year_start(least.floor(), 0);
                let after = year_start(most.floor(), 1);
                match first.zip(after) {
                    Some(b) => b,
                    None => {
                        self.err(
                            path,
                            format!("the dates of \"{name}\" are out of reach"),
                            None,
                        );
                        return None;
                    }
                }
            }
            Err(problem) => {
                missing.push((
                    path.to_owned(),
                    format!("a timeline needs dates: {problem}"),
                    "give the column dates with a date format, and empty cells".to_owned(),
                ));
                (0, 0)
            }
        };
        let Some(rule) = rule else {
            let from_1904 = self.eng.from_1904;
            return Some((
                PlanTimed {
                    field,
                    days: None,
                    bounds,
                    from_1904,
                },
                None,
            ));
        };
        let when = rule.when.as_deref().map(|w| w.trim().to_ascii_lowercase());
        if when.as_deref() != Some("between")
            || rule.only.is_some()
            || rule.by.is_some()
            || rule.value.is_some()
        {
            self.err(
                path,
                format!("\"{name}\" has a timeline, which chooses the days between two dates"),
                Some(
                    "such as { \"when\": \"between\", \"min\": { \"date\": \"2026-01-01\" }, \"max\": { \"date\": \"2026-03-31\" } }"
                        .into(),
                ),
            );
            return None;
        }
        // Days before 1 March 1900 are not in the calendar as Excel counts
        // them, nor those before 1904 in a workbook that counts from there.
        let (lowest, first) = match self.eng.from_1904 {
            true => (crate::date::FROM_1904, "1 January 1904"),
            false => (61.0, "1 March 1900"),
        };
        let mut day = |v: Option<&serde_json::Value>, key: &str| -> Option<f64> {
            let kp = format!("{path}/{key}");
            let Some(v) = v else {
                self.err(&kp, "\"between\" needs \"min\" and \"max\"", None);
                return None;
            };
            match self.filter_value(v, &kp)? {
                FilterValue::Number(n) if (lowest..2_958_466.0).contains(&n) => Some(n.floor()),
                FilterValue::Number(n) if n >= 0.0 && n < lowest => {
                    self.err(
                        &kp,
                        format!("a timeline chooses days from {first} on"),
                        None,
                    );
                    None
                }
                _ => {
                    self.err(
                        &kp,
                        "this is no date",
                        Some("such as { \"date\": \"2026-01-01\" }".into()),
                    );
                    None
                }
            }
        };
        let (from, to) = (
            day(rule.min.as_ref(), "min")?,
            day(rule.max.as_ref(), "max")?,
        );
        if from > to {
            self.err(
                &format!("{path}/max"),
                "the last day comes before the first",
                None,
            );
            return None;
        }
        let col = source.range.c1 + field as u32;
        let mut labels = HashSet::new();
        for row in source.range.r1 + 1..=last {
            if let Some(Value::Num(n)) = self.plan_value(source.sheet, row, col)
                && (from..=to).contains(&n.floor())
            {
                labels.insert(Label::of(&Value::Num(n)));
            }
        }
        let timed = PlanTimed {
            field,
            days: Some((from as i64, to as i64)),
            bounds,
            from_1904: self.eng.from_1904,
        };
        Some((timed, Some(Choice::of(labels, name, path))))
    }

    /// The timelines, after all the pivot tables and their slicers.
    pub(super) fn pivot_timelines(&mut self) {
        if self.cx.count() > 0 {
            return;
        }
        let wb = self.wb;
        let mut places: HashMap<String, (usize, usize)> = HashMap::new();
        for (a, s) in self.sheets.iter().enumerate() {
            for (b, p) in s.pivots.iter().enumerate() {
                places.insert(super::pivot::name_key(&p.name), (a, b));
            }
        }
        // The fields that have a timeline already.
        let mut taken: HashSet<(usize, usize, usize)> = HashSet::new();
        for (si, sheet) in wb.sheets.iter().enumerate() {
            for (i, t) in sheet.timelines.iter().enumerate() {
                let path = format!("/sheets/{si}/timelines/{i}");
                if !self.count_drawing(&path) {
                    return;
                }
                if let Some((of, column)) = self.ready_timed.remove(&(si, i)) {
                    if let Some(p) = self.timeline(t, of, column, &path) {
                        self.sheets[si].slicers.push(p);
                    }
                    continue;
                }
                let Some((pivots, field)) =
                    self.slicer_pivots(&t.pivot.0, &t.column, &places, "a timeline", &path)
                else {
                    continue;
                };
                if let Some((a, b)) = pivots
                    .iter()
                    .find(|(a, b)| taken.contains(&(*a, *b, field)))
                {
                    let name = &self.sheets[*a].pivots[*b].name;
                    self.err(
                        &format!("{path}/column"),
                        format!("the pivot table \"{name}\" has another timeline for this column"),
                        None,
                    );
                    continue;
                }
                if let Some((a, b)) = pivots
                    .iter()
                    .find(|(a, b)| self.sheets[*a].pivots[*b].slicers.contains(&field))
                {
                    let name = &self.sheets[*a].pivots[*b].name;
                    self.err(
                        &format!("{path}/column"),
                        format!("the pivot table \"{name}\" has a slicer for this column"),
                        Some("a column has a slicer or a timeline".into()),
                    );
                    continue;
                }
                if !self.alike(&pivots, field, &path) {
                    continue;
                }
                let days = |(a, b): &(usize, usize)| {
                    let p = &self.sheets[*a].pivots[*b];
                    p.timed.iter().find(|x| x.field == field).map(|x| x.days)
                };
                if let Some(other) = pivots.iter().find(|p| days(p) != days(&pivots[0])) {
                    let message = format!(
                        "the pivot tables \"{}\" and \"{}\" choose other days for this column",
                        self.sheets[pivots[0].0].pivots[pivots[0].1].name,
                        self.sheets[other.0].pivots[other.1].name
                    );
                    let hint = "give them the same filter for it";
                    self.err(&format!("{path}/pivot"), message, Some(hint.into()));
                    continue;
                }
                let (a, b) = pivots[0];
                let p = &self.sheets[a].pivots[b];
                let Some(timed) = p.timed.iter().find(|x| x.field == field).cloned() else {
                    continue;
                };
                let column = p.fields[field].clone();
                taken.extend(pivots.iter().map(|(a, b)| (*a, *b, field)));
                let of = SlicerOf::Timeline {
                    pivots,
                    old: None,
                    timed,
                    level: t.level.unwrap_or(TimelineLevel::Months),
                };
                if let Some(p) = self.timeline(t, of, column, &path) {
                    self.sheets[si].slicers.push(p);
                }
            }
        }
    }

    fn timeline(
        &mut self,
        t: &Timeline,
        of: SlicerOf,
        label: String,
        path: &str,
    ) -> Option<PlanSlicer> {
        let style = self.slicer_style(t.style.as_deref(), "TimeSlicerStyle", "timelines", path)?;
        let title = self.slicer_title(&t.title, &label, path)?;
        for (key, side) in [("width", t.width), ("height", t.height)] {
            if !(8.0..=super::drawings::MAX_SIDE).contains(&side) {
                self.err(
                    &format!("{path}/{key}"),
                    format!(
                        "a timeline is from 8 to {} pixels wide and high",
                        super::drawings::MAX_SIDE
                    ),
                    None,
                );
                return None;
            }
        }
        let body = self.text_box(
            &TextBox {
                text: format!("Timeline: {label}\nThis program does not show timelines."),
                at: t.at.clone(),
                width: t.width,
                height: t.height,
                fill: Some(crate::model::Paint::Color(Color::Rgb(255, 255, 255))),
                alt: t.alt.clone(),
                ..TextBox::default()
            },
            path,
        )?;
        // One for pivot tables of a workbook may share what one there
        // remembers.
        let key = (0, of.clone());
        let together = self.slicer_caches.get(&key).cloned();
        let (name, cache) = self.slicer_names(&label, "NativeTimeline_", together);
        self.slicer_caches.insert(key, cache.clone());
        Some(PlanSlicer {
            name,
            cache,
            of,
            column: label,
            title,
            buttons: 1,
            button_height: 25,
            style,
            body,
        })
    }
}
