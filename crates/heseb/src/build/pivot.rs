//! Pivot tables: what they sum up and where they stand.
//!
//! The file says what a pivot table is made of, and holds its numbers. Excel
//! works out its content again when it opens the file, so Heseb checks all
//! it can before: the fields exist, and the place the table will need is
//! free.

use super::pivot_calc::PlanCalc;
use super::pivot_fill::Label;
use super::pivot_group::{FieldOf, PlanGroup};
use super::*;
use crate::formula::functions::pivot::{PivotInfo, Tally};
use crate::formula::value::AreaRef;
use crate::model::{FilterColumn, Pivot, PivotFunction, PivotLayout, PivotShow, PivotValue};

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
    /// What is shown instead of the number itself.
    pub show: Option<PlanShow>,
    /// The formula, if it is a calculated field.
    pub calc: Option<PlanCalc>,
}

/// What a value of a pivot table is shown as.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanShow {
    /// How.
    pub kind: PivotShow,
    /// The field along which it is counted, as a place in
    /// [`PlanPivot::fields`].
    pub along: Option<usize>,
    /// What it is compared with.
    pub against: Against,
}

/// The label of a field that others are compared with.
#[derive(Debug, Clone, PartialEq)]
pub enum Against {
    /// The one before.
    Previous,
    /// The one behind.
    Next,
    /// This one; a number may be there in several ways.
    Labels(HashSet<Label>),
}

/// A checked pivot table.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanPivot {
    /// The name: its own, or PivotTable1, PivotTable2 and so on.
    pub name: String,
    /// The cell of its top left corner.
    pub at: CellRef,
    /// The cells it sums up, with the header row.
    pub source: ChartRange,
    /// The headers of the source, in the order of its columns, and behind
    /// them the fields made from dates.
    pub fields: Vec<String>,
    /// The fields whose values are put together.
    pub groups: Vec<PlanGroup>,
    /// The fields worked out from others.
    pub calcs: Vec<PlanCalc>,
    /// The fields by all the names they go by, in lower case: the headers,
    /// and the names of fields made from dates in English and in the
    /// language of the workbook.
    pub names: BTreeMap<String, usize>,
    /// The fields down the side.
    pub rows: Vec<String>,
    /// The fields across the top.
    pub columns: Vec<String>,
    /// The fields that filter the whole table.
    pub filters: Vec<String>,
    /// The fields, as places in `fields`, by which it is filtered, and the
    /// labels that count.
    pub chosen: Vec<(usize, HashSet<Label>)>,
    /// The fields, as places in `fields`, that slicers filter it by.
    pub slicers: Vec<usize>,
    /// The fields that timelines filter it by, and the days chosen.
    pub timed: Vec<PlanTimed>,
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
    /// Its labels and lines, if its numbers were worked out here.
    pub shape: Option<Box<PivotShape>>,
}

/// The labels of a pivot table and what each of its lines is.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PivotShape {
    /// The fields with labels, as places in [`PlanPivot::fields`], and
    /// their labels in the order shown.
    pub labels: Vec<(usize, Vec<PivotLabel>)>,
    /// The lines down the side.
    pub rows: Vec<PivotLine>,
    /// The columns, each for all the values summed up.
    pub columns: Vec<PivotLine>,
    /// The values of the columns that are put together, as `labels`.
    pub raws: Vec<(usize, Vec<PivotLabel>)>,
}

/// A label of a field.
#[derive(Debug, Clone, PartialEq)]
pub struct PivotLabel {
    /// What it is; blank for empty cells.
    pub content: Content,
    /// Whether it is a date.
    pub date: bool,
    /// Its place among the labels in the order of the source.
    pub found: u32,
    /// Whether the filter of the field leaves it out.
    pub hidden: bool,
}

/// What a line of a pivot table is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PivotLineKind {
    /// A group, or the numbers of one.
    Group,
    /// The total of a group, after the group.
    Total,
    /// The total of everything.
    Grand,
}

/// A line or a column of a pivot table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PivotLine {
    /// What it is.
    pub kind: PivotLineKind,
    /// How many labels it has in common with the line before.
    pub repeats: u32,
    /// The labels it shows, as places in the labels of their fields.
    pub labels: Vec<u32>,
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

impl PlanPivot {
    /// Whether it has fields that are not columns of its source: groups or
    /// calculated fields. The file then gives it a source of its own.
    pub(crate) fn own_fields(&self) -> bool {
        !self.groups.is_empty() || !self.calcs.is_empty()
    }

    /// The column of the source a field comes from.
    pub(super) fn column(&self, field: usize) -> usize {
        let group = self.groups.iter().find(|g| g.field == field);
        group.map_or(field, |g| g.base)
    }

    /// The first cell that holds a number summed up.
    pub(crate) fn first_number(&self) -> Option<CellRef> {
        let body = self.body?;
        let across = self.columns.len() as u32;
        let down = match (self.rows.len() as u32, across) {
            (0, 0) => 0,
            (0, _) if self.values.len() > 1 => 0,
            _ if self.layout == PivotLayout::Compact => 1,
            (n, _) => n.max(1),
        };
        let heads = 1 + across + u32::from(self.values.len() > 1);
        Some(CellRef::new(body.r1 + heads, body.c1 + down))
    }
}

impl Builder<'_> {
    /// The text a cell shows, for a header or a label.
    pub(super) fn shown(&self, sheet: usize, row: u32, col: u32) -> String {
        let cell = self.sheets[sheet].cells.get(&(row, col));
        let style = &self.styles[cell.map_or(0, |c| c.style) as usize];
        match cell.map(|c| &c.content) {
            // The results are put into the plan later.
            None | Some(Content::Blank | Content::Formula(_)) => {
                match self.plan_value(sheet, row, col) {
                    Some(Value::Empty) | None => String::new(),
                    Some(v) => display_text(&Content::Spilled(v), style, &self.fmt),
                }
            }
            Some(content) => display_text(content, style, &self.fmt),
        }
    }

    /// How many rows of a sheet hold something, at least 1.
    pub(super) fn filled_rows(&self, sheet: usize) -> u32 {
        let used = self.sheets[sheet].used_rows;
        used.max(self.eng.sheets[sheet].used_rows).max(1)
    }

    fn pivot_field(
        &mut self,
        name: &str,
        fields: &[String],
        headers: &HashMap<String, usize>,
        path: &str,
    ) -> Option<usize> {
        let found = headers.get(&name.trim().to_lowercase()).copied();
        if found.is_none() {
            let names: Vec<&str> = fields.iter().map(String::as_str).collect();
            let hint = suggest(name, &names)
                .or_else(|| Some(format!("the source has the columns {}", names.join(", "))));
            self.err(path, format!("the source has no column \"{name}\""), hint);
        }
        found
    }

    pub(super) fn pivot(
        &mut self,
        si: usize,
        p: &Pivot,
        path: &str,
        number: usize,
        asked: &Asked,
    ) -> Option<(PlanPivot, Vec<Missing>)> {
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
        if r.cols() > 16_384 || r.r2 >= self.filled_rows(source.sheet) + 1_000_000 {
            return None;
        }
        // The headers: every column needs one, and no two the same.
        let mut fields: Vec<String> = Vec::with_capacity(r.cols() as usize);
        let mut headers: HashMap<String, usize> = HashMap::with_capacity(fields.capacity());
        for col in r.c1..=r.c2 {
            let text = self.shown(source.sheet, r.r1, col);
            let place = format!(
                "{}!{}{}",
                self.sheets[source.sheet].name,
                col_name(col),
                r.r1 + 1
            );
            if text.trim().is_empty() {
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
            if headers
                .insert(text.trim().to_lowercase(), fields.len())
                .is_some()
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
        // Those whose values are put together.
        let sources = fields.len();
        let last = r.r2.min(self.filled_rows(source.sheet) - 1);
        let mut names = headers.clone();
        let (groups, unfit) = self.pivot_groups(p, &source, last, &mut fields, &mut names, path)?;
        let calcs = self.pivot_calcs(p, sources, &mut fields, &mut names, path)?;
        let is_calc = |f: usize| calcs.iter().any(|c| c.field == f);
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
            for (i, spec) in list.iter().enumerate() {
                let fp = format!("{path}/{key}/{i}");
                let spec = &spec.0;
                let Some(f) = self.pivot_field(&spec.field, &fields, &names, &fp) else {
                    ok = false;
                    continue;
                };
                if is_calc(f) {
                    let message = format!(
                        "\"{}\" is a calculated field, which is only summed up",
                        fields[f]
                    );
                    self.err(&fp, message, Some("name it in \"values\"".into()));
                    ok = false;
                    continue;
                }
                let made = |g: &&PlanGroup| g.base == f && spec.by.is_some_and(|by| g.is(by));
                let f = groups.iter().find(made).map_or(f, |g| g.field);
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
        let mut lacking: Vec<Missing> = unfit;
        let mut captions: HashSet<String> = HashSet::new();
        let lang = self.fmt.locale.lang;
        for (i, v) in p.values.iter().enumerate() {
            let v = &v.0;
            let vp = format!("{path}/values/{i}");
            let vf = format!("{vp}/field");
            let mut summed = headers.clone();
            summed.extend(
                calcs
                    .iter()
                    .map(|c| (fields[c.field].to_lowercase(), c.field)),
            );
            let Some(f) = self.pivot_field(&v.field, &fields, &summed, &vf) else {
                ok = false;
                continue;
            };
            let calc = calcs.iter().find(|c| c.field == f).cloned();
            if calc.is_some() && v.function != PivotFunction::Sum {
                self.err(
                    &format!("{vp}/function"),
                    "a calculated field is summed up with \"sum\"",
                    Some("Excel works it out from the sums of the fields it reads".into()),
                );
                ok = false;
                continue;
            }
            let name = match &v.name {
                Some(n) => {
                    let np = format!("{vp}/name");
                    let n = self.clean(n, &np)?;
                    if n.trim().is_empty() || utf16_len(&n) > 255 {
                        self.err(&np, "the heading has 1 to 255 characters", None);
                        ok = false;
                        continue;
                    }
                    if names.contains_key(&n.trim().to_lowercase()) {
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
            let caption = match &name {
                Some(n) => n.clone(),
                None => {
                    // A heading cannot be that of a column of the source:
                    // then it is numbered.
                    let plain = pivot_fill::caption(lang, v.function, &fields[f]);
                    let taken = |c: &str| names.contains_key(&c.to_lowercase());
                    let mut caption = plain.clone();
                    let mut n = 2;
                    while taken(&caption) {
                        caption = format!("{plain}{n}");
                        n += 1;
                    }
                    if utf16_len(&caption) > 255 {
                        self.err(
                            &vp,
                            format!("the heading \"{caption}\" is longer than 255 characters"),
                            Some("give it a shorter one with \"name\"".into()),
                        );
                        ok = false;
                        continue;
                    }
                    caption
                }
            };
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
            let Some((show, lacks)) =
                self.pivot_show(v, &source, (&fields, &groups), &names, &placed, &vp)
            else {
                ok = false;
                continue;
            };
            lacking.extend(lacks);
            let format = format.or_else(|| {
                let parts = show.as_ref().is_some_and(|s| in_percent(s.kind));
                parts.then(|| "0.00%".to_owned())
            });
            values.push(PlanPivotValue {
                field: fields[f].clone(),
                function: v.function,
                name: Some(caption),
                format,
                show,
                calc,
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
        let name = match &p.name {
            None => {
                // Not as one the workbook has already.
                let names = self.host_pivots.keys();
                let taken = names.filter_map(|n| n.strip_prefix("pivottable")?.parse::<u32>().ok());
                let n = u64::from(taken.max().unwrap_or(0)) + number as u64;
                format!("PivotTable{n}")
            }
            Some(n) => {
                let np = format!("{path}/name");
                let n = self.clean(n, &np)?.trim().to_owned();
                if n.is_empty() || utf16_len(&n) > 255 || n.contains(['\n', '\t']) {
                    self.err(&np, "a name has 1 to 255 characters on one line", None);
                    ok = false;
                }
                if self.host_pivots.contains_key(&name_key(&n)) {
                    let message = format!("the workbook has a pivot table named \"{n}\" already");
                    self.err(&np, message, None);
                    ok = false;
                }
                n
            }
        };
        let asked = || asked.get(&name_key(&name)).into_iter().flatten();
        let slicers: BTreeSet<usize> = asked()
            .filter(|c| !c.1)
            .filter_map(|c| names.get(&c.0).copied())
            .filter(|f| !is_calc(*f))
            .collect();
        let timed: BTreeSet<usize> = asked()
            .filter(|c| c.1)
            .filter_map(|c| names.get(&c.0).copied())
            .collect();
        let mut filtered: Vec<(usize, &FilterColumn, String)> = Vec::new();
        for (name, rule) in &p.filter {
            let fp = format!("{path}/filter/{}", crate::decode::segment(name));
            let Some(f) = self.pivot_field(name, &fields, &names, &fp) else {
                ok = false;
                continue;
            };
            let problem = if filtered.iter().any(|x| x.0 == f) {
                "this field is filtered already"
            } else if !used.contains_key(&f) && !slicers.contains(&f) && !timed.contains(&f) {
                "only a field in \"rows\", \"columns\" or \"filters\", or one with a slicer or a timeline, can be filtered"
            } else {
                filtered.push((f, rule, fp));
                continue;
            };
            self.err(&fp, problem, None);
            ok = false;
        }
        if !ok {
            return None;
        }

        // How much room the table can come to need. The labels of the
        // source say how many lines and columns there are at the most.
        let data_rows = u64::from(last).saturating_sub(u64::from(r.r1));
        let keyed = (placed[0].len() + placed[1].len() + filtered.len()) as u64;
        if !self.spend_rows(data_rows.saturating_mul(keyed.max(1)), &sp) {
            return None;
        }
        // Many pivot tables may read the same long texts.
        let read = placed[0].iter().chain(&placed[1]).copied();
        let read = read.chain(filtered.iter().map(|x| x.0));
        let read = read.map(|f| groups.iter().find(|g| g.field == f).map_or(f, |g| g.base));
        let read = self.label_bytes(&source, read, last);
        self.pivot_text = self.pivot_text.saturating_add(read);
        if self.pivot_text > self.limits.text_bytes {
            self.err(
                &sp,
                format!(
                    "the labels of all pivot tables come to more than {} MB",
                    self.limits.text_bytes >> 20
                ),
                None,
            );
            return None;
        }
        let mut chosen = Vec::new();
        let mut missing = lacking;
        // The days timelines choose count first, as in Excel.
        let mut timelines = Vec::new();
        for &f in &timed {
            let at = filtered.iter().position(|x| x.0 == f);
            let rule = at.map(|i| filtered[i].1);
            let tp = match at {
                Some(i) => filtered[i].2.clone(),
                None => format!("{path}/timeline"),
            };
            let field = (f, fields[f].as_str());
            let (t, choice) =
                self.pivot_timed(&source, field, sources, rule, last, &mut missing, &tp)?;
            if let Some(choice) = choice {
                chosen.push((f, choice.labels));
                missing.extend(choice.missing);
            }
            if let Some(i) = at {
                filtered.remove(i);
            }
            timelines.push(t);
        }
        // What is decided by the numbers comes last.
        filtered.sort_by_key(|(_, rule, _)| rule.by.is_some() || ranks(rule));
        for (f, rule, fp) in filtered {
            let field = (f, fields[f].as_str());
            let choice = match (&rule.only, rule.by.is_some() || ranks(rule)) {
                (_, true) => {
                    let values = values
                        .iter()
                        .filter_map(|v| match &v.calc {
                            // Compared as a number, like the column it reads first.
                            Some(c) => Some((v, c.reads.first().map_or(0, |r| r.1))),
                            None => Some((v, *headers.get(&v.field.trim().to_lowercase())?)),
                        })
                        .collect::<Vec<_>>();
                    self.pivot_by_number(
                        &source, &groups, field, rule, &values, &chosen, last, &fp,
                    )?
                }
                (Some(_), false) => self.pivot_choice(&source, &groups, field, rule, last, &fp)?,
                (None, false) if groups.iter().any(|g| g.field == f) => {
                    self.err(
                        &fp,
                        "groups are filtered by \"only\", by the number of a value (\"by\"), or by \"top\" and \"bottom\"",
                        Some("\"from\" and \"to\" at the field say which values are put together".into()),
                    );
                    return None;
                }
                (None, false) => self.pivot_condition(&source, field, rule, last, &fp)?,
            };
            chosen.push((f, choice.labels));
            missing.extend(choice.missing);
        }
        chosen.sort_by_key(|c| c.0);
        let mut pivot = PlanPivot {
            name,
            at,
            source,
            fields: fields.clone(),
            groups,
            calcs,
            names: names.into_iter().collect(),
            rows: placed[0].iter().map(|&f| fields[f].clone()).collect(),
            columns: placed[1].iter().map(|&f| fields[f].clone()).collect(),
            filters: placed[2].iter().map(|&f| fields[f].clone()).collect(),
            chosen,
            slicers: slicers.into_iter().collect(),
            timed: timelines,
            values,
            style,
            layout: p.layout,
            row_totals: p.row_totals,
            column_totals: p.column_totals,
            room: Range {
                r1: at.row,
                c1: at.col,
                r2: at.row,
                c2: at.col,
            },
            body: None,
            shape: None,
        };
        pivot.room = self.pivot_room(&pivot, [&placed[0], &placed[1]], last);
        Some((pivot, missing))
    }

    /// What a value is shown as, instead of the number itself.
    fn pivot_show(
        &mut self,
        v: &PivotValue,
        source: &ChartRange,
        (fields, groups): (&[String], &[PlanGroup]),
        headers: &HashMap<String, usize>,
        placed: &[Vec<usize>; 3],
        path: &str,
    ) -> Option<(Option<PlanShow>, Option<Missing>)> {
        use PivotShow as S;
        let Some(kind) = v.show_as else {
            for (key, given) in [("along", v.along.is_some()), ("from", v.from.is_some())] {
                if given {
                    let message = format!("\"{key}\" belongs to \"show_as\"");
                    self.err(&format!("{path}/{key}"), message, None);
                    return None;
                }
            }
            return Some((None, None));
        };
        let compares = matches!(kind, S::PercentOf | S::Difference | S::PercentDifference);
        let goes_along = compares
            || matches!(
                kind,
                S::PercentOfParent
                    | S::RunningTotal
                    | S::RunningPercent
                    | S::RankSmallest
                    | S::RankLargest
            );
        for (key, given, fits) in [
            ("along", v.along.is_some(), goes_along),
            ("from", v.from.is_some(), compares),
        ] {
            if given && !fits {
                let message = format!("\"{}\" takes no \"{key}\"", kind.as_str());
                self.err(&format!("{path}/{key}"), message, None);
                return None;
            }
        }
        let mut show = PlanShow {
            kind,
            along: None,
            against: Against::Previous,
        };
        if !goes_along {
            return Some((Some(show), None));
        }
        let there: Vec<usize> = placed[0].iter().chain(&placed[1]).copied().collect();
        let along = match &v.along {
            Some(name) => {
                let ap = format!("{path}/along");
                let f = self.pivot_field(name, fields, headers, &ap)?;
                if !there.contains(&f) {
                    let message = format!(
                        "the field \"{}\" is not in \"rows\" or \"columns\"",
                        fields[f]
                    );
                    self.err(&ap, message, None);
                    return None;
                }
                f
            }
            None => match there[..] {
                [one] => one,
                _ => {
                    let message = format!(
                        "\"{}\" needs the field along which it is counted",
                        kind.as_str()
                    );
                    let hint = there
                        .first()
                        .map(|f| format!("such as \"along\": \"{}\"", fields[*f]));
                    self.err(path, message, hint);
                    return None;
                }
            },
        };
        show.along = Some(along);
        let mut missing = None;
        match &v.from {
            None => {}
            Some(Json::String(s)) if s == "previous" => {}
            Some(Json::String(s)) if s == "next" => show.against = Against::Next,
            Some(from) => {
                let rule = FilterColumn {
                    only: Some(vec![from.clone()]),
                    ..FilterColumn::default()
                };
                let last = source.range.r2.min(self.filled_rows(source.sheet) - 1);
                let field = (along, fields[along].as_str());
                let fp = format!("{path}/from");
                let choice = self.pivot_choice(source, groups, field, &rule, last, &fp)?;
                missing = choice.missing.map(|(_, message, hint)| (fp, message, hint));
                show.against = Against::Labels(choice.labels);
            }
        }
        Some((Some(show), missing))
    }

    /// The labels of a field for which a condition holds.
    fn pivot_condition(
        &mut self,
        source: &ChartRange,
        (field, name): (usize, &str),
        rule: &FilterColumn,
        last: u32,
        path: &str,
    ) -> Option<Choice> {
        let col = source.range.c1 + field as u32;
        let rule = self.filter_rule(source.sheet, source.range, col, rule, path)?;
        let list = filter::list_set(&rule);
        let mut labels = HashSet::new();
        // The empty rows below count as one.
        let end = last + u32::from(source.range.r2 > last);
        for row in source.range.r1 + 1..=end {
            let seen = self.seen(source.sheet, row, col);
            if seen.unknown || filter::passes(&rule, &list, &seen) {
                labels.extend(self.label(source.sheet, row, col));
            }
        }
        Some(Choice::of(labels, name, path))
    }

    /// The labels of a field whose numbers meet a condition, or are the
    /// highest or the lowest.
    #[allow(clippy::too_many_arguments)]
    fn pivot_by_number(
        &mut self,
        source: &ChartRange,
        groups: &[PlanGroup],
        (field, name): (usize, &str),
        rule: &FilterColumn,
        values: &[(&PlanPivotValue, usize)],
        chosen: &[(usize, HashSet<Label>)],
        last: u32,
        path: &str,
    ) -> Option<Choice> {
        let r = source.range;
        let by = match &rule.by {
            None => values.first(),
            Some(by) => {
                let key = name_key(by);
                let heading = |v: &PlanPivotValue| name_key(v.name.as_deref().unwrap_or(""));
                let found = (values.iter().find(|v| heading(v.0) == key))
                    .or_else(|| values.iter().find(|v| name_key(&v.0.field) == key));
                if found.is_none() {
                    let names: Vec<&str> = (values.iter())
                        .filter_map(|v| v.0.name.as_deref())
                        .collect();
                    self.err(
                        &format!("{path}/by"),
                        format!("the pivot table has no value \"{by}\""),
                        suggest(by, &names)
                            .or_else(|| Some(format!("it has {}", names.join(", ")))),
                    );
                }
                found
            }
        };
        let &(value, at) = by?;
        // ----- the condition -----
        let rank = match ranks(rule) {
            false => None,
            true => {
                let many = rule.value.as_ref().and_then(Json::as_f64);
                let many = many.filter(|n| n.fract() == 0.0 && (1.0..=10_000.0).contains(n));
                if many.is_none() || rule.min.is_some() || rule.max.is_some() || rule.only.is_some()
                {
                    self.err(
                        path,
                        "\"top\" and \"bottom\" take how many labels to show as \"value\", from 1 to 10000",
                        Some("such as { \"when\": \"top\", \"value\": 5 }".into()),
                    );
                }
                Some(many? as usize)
            }
        };
        let condition = match rank {
            Some(_) => None,
            None => {
                let plain = FilterColumn {
                    by: None,
                    ..rule.clone()
                };
                let found = self.filter_rule(source.sheet, r, r.c1 + at as u32, &plain, path)?;
                let number = |v: &(_, FilterValue)| matches!(v.1, FilterValue::Number(_));
                let fits = matches!(&found, FilterRule::Custom { first, second, .. }
                    if number(first) && second.as_ref().is_none_or(number));
                if !fits {
                    self.err(
                        path,
                        "with \"by\" a condition compares with numbers",
                        Some(
                            "such as { \"when\": \">=\", \"value\": 100, \"by\": \"Total\" }"
                                .into(),
                        ),
                    );
                    return None;
                }
                Some(found)
            }
        };
        // ----- the numbers -----
        let work = u64::from(last - r.r1 + 1) * (chosen.len() as u64 + 2);
        if !self.spend_rows(work, path) {
            return None;
        }
        let mut all: HashMap<Label, Vec<Tally>> = HashMap::new();
        let columns: Vec<u32> = match &value.calc {
            Some(c) => c.reads.iter().map(|x| r.c1 + x.1 as u32).collect(),
            None => vec![r.c1 + at as u32],
        };
        let work = u64::from(last - r.r1 + 1) * columns.len() as u64;
        if !self.spend_rows(work, path) {
            return None;
        }
        let of = |f| FieldOf::new(source, groups, f);
        let chosen: Vec<_> = chosen.iter().map(|c| (of(c.0), &c.1)).collect();
        let own = of(field);
        let mut known = true;
        for row in r.r1 + 1..=last {
            let label = |f: &FieldOf| self.field_label(source.sheet, row, f);
            let counts =
                (chosen.iter()).all(|(f, labels)| label(f).is_none_or(|l| labels.contains(&l)));
            let values: Option<Vec<Value>> = (columns.iter())
                .map(|c| self.plan_value(source.sheet, row, *c))
                .collect();
            let (Some(l), Some(values)) = (label(&own), values) else {
                known = false;
                continue;
            };
            let tally = all
                .entry(l)
                .or_insert_with(|| vec![Tally::NEW; columns.len()]);
            if counts {
                for (t, v) in tally.iter_mut().zip(&values) {
                    t.add(v);
                }
            }
        }
        if !known {
            // It is asked again when the source is known.
            return Some(Choice {
                labels: all.into_keys().collect(),
                missing: None,
            });
        }
        let mut found: Vec<(f64, Label)> = (all.into_iter())
            .filter_map(|(l, t)| {
                let result = match &value.calc {
                    Some(c) => self.calc_value(c, &t),
                    None => t.first()?.result(value.function),
                };
                Some((l, result?))
            })
            .filter_map(|(l, result)| match result {
                Value::Num(n) => Some((n, l)),
                _ => None,
            })
            .collect();
        match (rank, condition) {
            (Some(many), _) => {
                let top = is_top(rule);
                found.sort_by(|a, b| match top {
                    true => b.0.total_cmp(&a.0),
                    false => a.0.total_cmp(&b.0),
                });
                // Those equal to the last one count as well.
                if let Some(edge) = found.get(many - 1).map(|f| f.0) {
                    found.retain(|f| if top { f.0 >= edge } else { f.0 <= edge });
                }
            }
            (None, Some(rule)) => {
                let list = filter::list_set(&rule);
                found.retain(|f| filter::passes(&rule, &list, &filter::Seen::number(f.0)));
            }
            (None, None) => {}
        }
        let labels = found.into_iter().map(|f| f.1).collect();
        Some(Choice::of(labels, name, path))
    }

    /// The labels of a field that a filter lets through.
    fn pivot_choice(
        &mut self,
        source: &ChartRange,
        groups: &[PlanGroup],
        (field, name): (usize, &str),
        rule: &FilterColumn,
        last: u32,
        path: &str,
    ) -> Option<Choice> {
        let others = rule.when.is_some() || rule.value.is_some();
        let Some(only) = rule
            .only
            .as_ref()
            .filter(|_| !others && rule.min.is_none() && rule.max.is_none())
        else {
            self.err(
                path,
                "a field of a pivot table is filtered by \"only\" or by \"when\", one of the two",
                Some("such as { \"only\": [\"East\", \"West\"] } or { \"when\": \"top\", \"value\": 5 }".into()),
            );
            return None;
        };
        if only.is_empty() || only.len() > filter::MAX_LIST {
            self.err(
                &format!("{path}/only"),
                format!("\"only\" lists from 1 to {} values", filter::MAX_LIST),
                None,
            );
            return None;
        }
        if let Some(g) = groups.iter().find(|g| g.field == field) {
            return self.group_choice(source, g, name, only, last, path);
        }
        // The labels there are, and what their cells show.
        let col = source.range.c1 + field as u32;
        let mut labels: HashSet<Label> = HashSet::new();
        let mut shown: BTreeMap<String, Vec<Label>> = BTreeMap::new();
        // The numbers as far as Excel shows them: 0.1+0.2 is 0.3.
        let digits = |n: f64| format!("{n:.14e}");
        let mut numbers: HashMap<String, Vec<Label>> = HashMap::new();
        for row in source.range.r1 + 1..=last {
            let Some(label) = self.label(source.sheet, row, col) else {
                continue;
            };
            let text = self.shown(source.sheet, row, col).trim().to_lowercase();
            if label == Label::Blank {
                labels.insert(label);
                continue;
            }
            let new = labels.insert(label.clone());
            if let (true, Label::Number(n)) = (new, &label) {
                let all = numbers.entry(digits(f64::from_bits(*n))).or_default();
                all.push(label.clone());
            }
            // One number may be shown in several ways. A few are enough to
            // find it by.
            let all = shown.entry(text).or_default();
            if new || (all.len() < 10 && !all.contains(&label)) {
                all.push(label);
            }
        }
        if source.range.r2 > last {
            labels.insert(Label::Blank);
        }
        let mut choice = Choice::default();
        let mut done: HashSet<String> = HashSet::new();
        for (i, v) in only.iter().enumerate() {
            if !done.insert(v.to_string()) {
                continue;
            }
            let vp = format!("{path}/only/{i}");
            let mut found: Vec<Label> = match v {
                Json::Null => vec![Label::Blank],
                Json::String(s) if s.is_empty() => vec![Label::Blank],
                Json::String(s) => {
                    let s = self.clean(s, &vp)?;
                    let exact = Label::of(&Value::text(&s));
                    let there = labels.contains(&exact);
                    let key = s.trim().to_lowercase();
                    match shown.get(&key) {
                        // Where the very text is a label, one with other
                        // spaces around it is another.
                        Some(all) if done.insert(format!("{there} {key}")) => {
                            let mut all = all.clone();
                            all.retain(|l| !there || !matches!(l, Label::Text(_)));
                            all.push(exact);
                            all
                        }
                        _ if key.is_empty() && !there => vec![Label::Blank],
                        _ => vec![exact],
                    }
                }
                Json::Bool(b) => vec![Label::Bool(*b)],
                _ => match self.filter_value(v, &vp)? {
                    FilterValue::Number(n) => {
                        let exact = Label::of(&Value::Num(n));
                        match numbers.get(&digits(n)) {
                            Some(all) if !labels.contains(&exact) => all.clone(),
                            _ => vec![exact],
                        }
                    }
                    FilterValue::Text(_) => return None,
                },
            };
            let known = found.iter().any(|l| labels.contains(l))
                || v.as_str()
                    .is_some_and(|s| shown.contains_key(&s.trim().to_lowercase()));
            if !known && choice.missing.is_none() {
                let names: Vec<&str> = shown.keys().map(String::as_str).take(1000).collect();
                let hint = v.as_str().and_then(|s| suggest(s, &names));
                let list = names.iter().take(10).copied().collect::<Vec<_>>();
                let hint = hint.unwrap_or_else(|| format!("it holds {}", list.join(", ")));
                let what = if found == [Label::Blank] {
                    "no empty cell".to_owned()
                } else {
                    format!("nothing like {v}")
                };
                let message = format!("the column \"{name}\" holds {what}");
                choice.missing = Some((vp, message, hint));
            }
            // What is missing now may be there once everything is
            // calculated.
            choice.labels.extend(found.drain(..));
        }
        Some(choice)
    }
}

impl Builder<'_> {
    /// The groups a filter lets through.
    fn group_choice(
        &mut self,
        source: &ChartRange,
        g: &PlanGroup,
        name: &str,
        only: &[Json],
        last: u32,
        path: &str,
    ) -> Option<Choice> {
        let of = FieldOf {
            col: source.range.c1 + g.base as u32,
            group: Some(g),
        };
        let rows = source.range.r1 + 1..=last;
        let mut there: BTreeSet<u32> = rows
            .filter_map(|row| match self.field_label(source.sheet, row, &of) {
                Some(Label::Group(i)) => Some(i),
                _ => None,
            })
            .collect();
        if source.range.r2 > last {
            there.insert(0);
        }
        let mut choice = Choice::default();
        for (i, v) in only.iter().enumerate() {
            let vp = format!("{path}/only/{i}");
            let found = match v {
                Json::Null => Some(0),
                Json::String(s) if s.is_empty() => Some(0),
                Json::String(s) => g.find(s),
                // Such as a year, or a number on its own.
                Json::Number(n) => g.find(&n.to_string()),
                _ => None,
            };
            if !found.is_some_and(|i| there.contains(&i)) && choice.missing.is_none() {
                let list = there
                    .iter()
                    .take(12)
                    .map(|i| g.labels[*i as usize].as_str());
                let hint = format!("it has {}", list.collect::<Vec<_>>().join(", "));
                let message = format!("no value of \"{name}\" is in a group {v}");
                choice.missing = Some((vp, message, hint));
            }
            choice.labels.extend(found.map(Label::Group));
        }
        Some(choice)
    }
}

/// Whether what is shown is a part of a whole.
const fn in_percent(kind: PivotShow) -> bool {
    use PivotShow as S;
    !matches!(
        kind,
        S::Difference | S::RunningTotal | S::RankSmallest | S::RankLargest | S::Index
    )
}

/// What a filter of a field of a pivot table lets through.
#[derive(Default)]
pub(super) struct Choice {
    pub(super) labels: HashSet<Label>,
    /// The first label that is not there: its path, what is wrong and a
    /// hint.
    pub(super) missing: Option<Missing>,
}

impl Choice {
    /// A pivot table shows at least one label of each field.
    pub(super) fn of(labels: HashSet<Label>, name: &str, path: &str) -> Self {
        let missing = labels.is_empty().then(|| {
            (
                path.to_owned(),
                format!("no label of \"{name}\" meets the condition"),
                "a pivot table shows at least one label of each field".to_owned(),
            )
        });
        Self { labels, missing }
    }
}

/// Whether a filter takes the highest.
fn is_top(rule: &FilterColumn) -> bool {
    (rule.when.as_ref()).is_some_and(|w| w.trim().eq_ignore_ascii_case("top"))
}

/// Whether a filter takes the highest or the lowest.
fn ranks(rule: &FilterColumn) -> bool {
    is_top(rule) || (rule.when.as_ref()).is_some_and(|w| w.trim().eq_ignore_ascii_case("bottom"))
}

pub(super) type Missing = (String, String, String);

/// A name of a pivot table, alike for all that mean the same.
pub(super) fn name_key(name: &str) -> String {
    name.trim().to_lowercase()
}

/// The columns slicers and timelines ask for, by the names of the pivot
/// tables, and whether a timeline does.
pub(super) type Asked = HashMap<String, BTreeSet<(String, bool)>>;

/// What the function `GETPIVOTDATA` has to know of a pivot table.
pub(super) fn pivot_info(si: usize, p: &PlanPivot, waits: bool) -> PivotInfo {
    let place = |name: &String| p.fields.iter().position(|f| f == name);
    let places = |names: &[String]| names.iter().filter_map(place).collect();
    let filters = p.filters.len() as u32;
    PivotInfo {
        room: AreaRef {
            sheet: si as u32,
            range: p.room,
        },
        corner: CellRef::new(p.at.row + filters + u32::from(filters > 0), p.at.col),
        source: AreaRef {
            sheet: p.source.sheet as u32,
            range: p.source.range,
        },
        fields: p.fields.iter().map(|f| f.trim().to_lowercase()).collect(),
        grouped: p.groups.iter().map(|g| g.field).collect(),
        calcs: p.calcs.iter().map(|c| Arc::new(c.clone())).collect(),
        above: places(&p.filters),
        rows: places(&p.rows),
        columns: places(&p.columns),
        values: p
            .values
            .iter()
            .filter_map(|v| {
                let name = v.name.as_deref().unwrap_or_default();
                let name = name.trim().to_lowercase();
                Some((place(&v.field)?, name, v.function, v.show.is_some()))
            })
            .collect(),
        chosen: p.chosen.clone(),
        all_rows: p.column_totals,
        all_columns: p.row_totals,
        waits,
    }
}

impl Builder<'_> {
    /// The cells a pivot table may come to fill, at the most.
    fn pivot_room(&self, p: &PlanPivot, fields: [&[usize]; 2], last: u32) -> Range {
        let groups = |b: &Self, cols: &[usize]| -> u64 {
            // The different labels at every depth, counted together: a
            // line for each group and each group within it. A group is
            // known by the one around it and its own label.
            let mut labels: HashMap<Option<pivot_fill::Label>, u32> = HashMap::new();
            let mut seen: HashMap<(u32, u32), u32> = HashMap::new();
            let cols: Vec<FieldOf> = (cols.iter())
                .map(|f| FieldOf::new(&p.source, &p.groups, *f))
                .collect();
            for row in p.source.range.r1 + 1..=last {
                let mut group = 0;
                for c in &cols {
                    let n = labels.len() as u32;
                    let label = b.field_label(p.source.sheet, row, c);
                    let label = *labels.entry(label).or_insert(n);
                    let n = seen.len() as u32 + 1;
                    group = *seen.entry((group, label)).or_insert(n);
                }
            }
            // Rows of the source below its content count as one empty label.
            seen.len() as u64 + cols.len() as u64
        };
        let row_lines = groups(self, fields[0]);
        let col_groups = groups(self, fields[1]);
        let n_values = p.values.len() as u64;
        // Tabular and outline layouts repeat a line for totals of groups.
        let height = (p.filters.len() as u64 + u64::from(!p.filters.is_empty()))
            + 2
            + p.columns.len() as u64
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
            p.rows.len().max(1) as u64
        };
        let width = (label_cols + (col_groups.max(1) + 1) * n_values.max(1)).max(2);
        Range {
            r1: p.at.row,
            c1: p.at.col,
            r2: (u64::from(p.at.row) + height - 1).min(u64::from(MAX_ROWS - 1)) as u32,
            c2: (u64::from(p.at.col) + width - 1).min(u64::from(MAX_COLS - 1)) as u32,
        }
    }

    pub(super) fn sheet_pivots(&mut self, si: usize) {
        if self.planned.is_none() {
            self.plan_pivots();
        }
        for (path, what, hint) in std::mem::take(&mut self.pivot_lacks) {
            self.err(&path, what, Some(hint));
        }
        let here = self
            .planned
            .as_mut()
            .map(|all| std::mem::take(&mut all[si]));
        for (i, pivot) in here.into_iter().flatten() {
            let path = format!("/sheets/{si}/pivots/{i}");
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
}
