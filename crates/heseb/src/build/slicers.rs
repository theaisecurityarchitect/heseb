//! Slicers: buttons that filter a table or pivot tables by a column.

use super::drawings::MAX_SIDE;
use super::*;
use crate::edit::patch::coded;
use crate::model::{Paint, Slicer, SlicerTitle, TextBox};

/// What a slicer filters.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SlicerOf {
    /// A table of its sheet.
    Table {
        /// The table, as an index into those of the sheet.
        table: usize,
        /// The column of the table, from 0.
        column: usize,
    },
    /// Pivot tables, all with the same source.
    Pivots {
        /// Each as its sheet and its index into those of the sheet, in
        /// rising order.
        pivots: Vec<(usize, usize)>,
        /// The field, as a place in those of the source.
        field: usize,
    },
    /// Pivot tables filtered by a timeline, all with the same source.
    Timeline {
        /// Each as its sheet and its index into those of the sheet, in
        /// rising order.
        pivots: Vec<(usize, usize)>,
        /// Pivot tables an existing workbook has instead, as for `Old`: the
        /// number of the sheet and the name of each, and the number by which
        /// timelines know the source.
        old: Option<(Vec<(u32, String)>, u32)>,
        /// The field and the days chosen.
        timed: super::PlanTimed,
        /// What it shows.
        level: crate::model::TimelineLevel,
    },
    /// Pivot tables an existing workbook has, as its file counts them.
    Old {
        /// The number of the sheet and the name of each.
        pivots: Vec<(u32, String)>,
        /// The number by which slicers know the source.
        source: u32,
        /// The header of the column.
        field: String,
        /// The labels by their number, whether each is chosen, and whether
        /// the source still holds it.
        items: Vec<(u32, bool, bool)>,
    },
}

/// A checked slicer.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanSlicer {
    /// The name, which no other slicer has.
    pub name: String,
    /// The name of what it remembers, which is a defined name as well.
    /// Slicers that filter the same by the same remember it together.
    pub cache: String,
    /// What it filters.
    pub of: SlicerOf,
    /// The header of the column.
    pub column: String,
    /// The title, if one is shown.
    pub title: Option<String>,
    /// How many buttons stand side by side.
    pub buttons: u32,
    /// The height of a button in pixels.
    pub button_height: u32,
    /// The look as Excel names it.
    pub style: String,
    /// Its place and size, and what programs show that know no slicers.
    pub body: PlanTextBox,
}

/// The most buttons side by side.
const MAX_BUTTONS: u32 = 20_000;

/// Whether a character may stand in the name of a cache beyond doubt: a
/// letter or a digit, but not one such as "½" or "Ⓐ".
fn plain_sign(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || !c.is_ascii() && c.is_alphabetic() && !('\u{2000}'..='\u{2bff}').contains(&c)
}

impl Builder<'_> {
    pub(super) fn sheet_slicers(&mut self, si: usize) {
        let wb = self.wb;
        for (i, s) in wb.sheets[si].slicers.iter().enumerate() {
            let path = format!("/sheets/{si}/slicers/{i}");
            if !self.count_drawing(&path) {
                return;
            }
            if s.table.is_some() != s.pivot.0.is_empty() {
                self.err(
                    &path,
                    "a slicer has \"table\" or \"pivot\", one of the two",
                    Some("the name of a table of this sheet, or of a pivot table".into()),
                );
                continue;
            }
            let Some(table) = &s.table else {
                // Its turn comes when all the pivot tables are there.
                continue;
            };
            if let Some((of, column)) = self.slicer_table(si, table, &s.column, &path)
                && let Some(p) = self.slicer(si, s, of, column, &path)
            {
                self.sheets[si].slicers.push(p);
            }
        }
    }

    /// The slicers of pivot tables, after all the pivot tables.
    pub(super) fn pivot_slicers(&mut self) {
        // A pivot table with a problem would be missed here.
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
        let mut refused = 0;
        // What is filtered by which field, and together with what.
        let mut taken: HashMap<(usize, usize, usize), Arc<SlicerOf>> = HashMap::new();
        for (si, sheet) in wb.sheets.iter().enumerate() {
            for (i, s) in sheet.slicers.iter().enumerate() {
                if s.table.is_some() {
                    continue;
                }
                let path = format!("/sheets/{si}/slicers/{i}");
                if let Some((of, column)) = self.ready.remove(&(si, i)) {
                    if let Some(p) = self.slicer(si, s, of, column, &path) {
                        self.sheets[si].slicers.push(p);
                    }
                    continue;
                }
                let Some((pivots, field)) =
                    self.slicer_pivots(&s.pivot.0, &s.column, &places, "a slicer", &path)
                else {
                    continue;
                };
                let (a, b) = pivots[0];
                let column = self.sheets[a].pivots[b].fields[field].clone();
                let of = Arc::new(SlicerOf::Pivots {
                    pivots: pivots.clone(),
                    field,
                });
                let other = pivots
                    .iter()
                    .find(|(a, b)| taken.get(&(*a, *b, field)).is_some_and(|o| *o != of));
                if let Some((a, b)) = other {
                    let name = &self.sheets[*a].pivots[*b].name;
                    let message = format!(
                        "the pivot table \"{name}\" has another slicer for \"{column}\" that filters other pivot tables with it"
                    );
                    self.err(
                        &format!("{path}/pivot"),
                        message,
                        Some("let both name the same pivot tables".into()),
                    );
                    continue;
                }
                // Those that filter the same have been compared already.
                if !taken.contains_key(&(a, b, field)) && !self.alike(&pivots, field, &path) {
                    // It takes its time to compare them.
                    refused += 1;
                    if refused == 10 {
                        return;
                    }
                    continue;
                }
                for (a, b) in pivots {
                    taken.insert((a, b, field), Arc::clone(&of));
                }
                if let Some(p) = self.slicer(si, s, (*of).clone(), column, &path) {
                    self.sheets[si].slicers.push(p);
                }
            }
        }
    }

    /// The pivot tables a slicer or a timeline filters and the field it
    /// does it by.
    pub(super) fn slicer_pivots(
        &mut self,
        names: &[String],
        column: &str,
        places: &HashMap<String, (usize, usize)>,
        what: &str,
        path: &str,
    ) -> Option<(Vec<(usize, usize)>, usize)> {
        if names.len() > self.limits.pivots {
            self.err(
                &format!("{path}/pivot"),
                format!("{what} names up to {} pivot tables", self.limits.pivots),
                None,
            );
            return None;
        }
        let mut pivots: BTreeSet<(usize, usize)> = BTreeSet::new();
        for want in names {
            let Some(at) = places.get(&super::pivot::name_key(want)) else {
                let names = self.sheets.iter().flat_map(|s| &s.pivots);
                let mut names: Vec<&str> = names.map(|p| p.name.as_str()).collect();
                names.extend(self.host_pivots.values().map(String::as_str));
                let hint = suggest(want, &names)
                    .or_else(|| Some("the \"name\" of a pivot table of this workbook".into()));
                self.err(
                    &format!("{path}/pivot"),
                    format!("there is no pivot table named \"{want}\""),
                    hint,
                );
                return None;
            };
            pivots.insert(*at);
        }
        let pivots: Vec<(usize, usize)> = pivots.into_iter().collect();
        let (a, b) = *pivots.first()?;
        let first = &self.sheets[a].pivots[b];
        let want = column.trim().to_lowercase();
        let Some(&field) = first.names.get(&want) else {
            let names: Vec<&str> = first.fields.iter().map(String::as_str).collect();
            let hint = suggest(column, &names);
            let message = format!(
                "the source of the pivot table \"{}\" has no column \"{column}\"",
                first.name
            );
            self.err(&format!("{path}/column"), message, hint);
            return None;
        };
        Some((pivots, field))
    }

    /// Whether one slicer can filter these pivot tables. Says why if not.
    pub(super) fn alike(&mut self, pivots: &[(usize, usize)], field: usize, path: &str) -> bool {
        let all = || pivots.iter().map(|(a, b)| &self.sheets[*a].pivots[*b]);
        let choice = |p: &PlanPivot| p.chosen.iter().position(|c| c.0 == field);
        let Some(first) = all().next() else {
            return false;
        };
        let wanted = choice(first).map(|i| &first.chosen[i].1);
        let problem = all().find_map(|p| {
            if p.source != first.source || p.groups != first.groups || p.calcs != first.calcs {
                return Some((
                    format!(
                        "the pivot tables \"{}\" and \"{}\" do not sum up the same cells in the same groups with the same calculated fields",
                        first.name, p.name
                    ),
                    "one slicer filters only pivot tables with the same source, the same groups and the same calculated fields",
                ));
            }
            (choice(p).map(|i| &p.chosen[i].1) != wanted).then(|| {
                (
                    format!(
                        "the pivot tables \"{}\" and \"{}\" filter \"{}\" in different ways",
                        first.name, p.name, first.fields[field]
                    ),
                    "give all the pivot tables of a slicer the same \"filter\" for its column",
                )
            })
        });
        if let Some((what, hint)) = problem {
            self.err(&format!("{path}/pivot"), what, Some(hint.into()));
            return false;
        }
        true
    }

    /// The table and the column a slicer filters.
    fn slicer_table(
        &mut self,
        si: usize,
        table: &str,
        column: &str,
        path: &str,
    ) -> Option<(SlicerOf, String)> {
        let tables = &self.sheets[si].tables;
        let found = tables
            .iter()
            .position(|t| crate::formula::value::same_name(&t.name, table.trim()));
        let Some(ti) = found else {
            let names: Vec<&str> = tables.iter().map(|t| t.name.as_str()).collect();
            let hint =
                suggest(table, &names).or_else(|| Some("name a table of the same sheet".into()));
            self.err(
                &format!("{path}/table"),
                format!("this sheet has no table named \"{table}\""),
                hint,
            );
            return None;
        };
        let t = &tables[ti];
        let want = column.trim().to_lowercase();
        let Some(at) = t.columns.iter().position(|c| c.name.to_lowercase() == want) else {
            let names: Vec<&str> = t.columns.iter().map(|c| c.name.as_str()).collect();
            let hint = suggest(column, &names);
            let message = format!("the table {} has no column \"{column}\"", t.name);
            self.err(&format!("{path}/column"), message, hint);
            return None;
        };
        if !t.header || !t.filter {
            let hint = match self.joins {
                true => "turn the header row and the filter buttons of the table on in Excel",
                false => "leave out \"header\": false and \"filter\": false at the table",
            };
            self.err(
                path,
                "a slicer needs a table with a header row and filter buttons",
                Some(hint.into()),
            );
            return None;
        }
        let label = t.columns[at].name.clone();
        let of = SlicerOf::Table {
            table: ti,
            column: at,
        };
        Some((of, label))
    }

    fn slicer(
        &mut self,
        si: usize,
        s: &Slicer,
        of: SlicerOf,
        label: String,
        path: &str,
    ) -> Option<PlanSlicer> {
        let whole = |x: f64, from: f64, to: f64| x.fract() == 0.0 && (from..=to).contains(&x);
        if !whole(s.buttons, 1.0, f64::from(MAX_BUTTONS)) {
            self.err(
                &format!("{path}/buttons"),
                format!("1 to {MAX_BUTTONS} buttons stand side by side"),
                None,
            );
            return None;
        }
        if !whole(s.button_height, 10.0, 500.0) {
            self.err(
                &format!("{path}/button_height"),
                "a button is 10 to 500 whole pixels high",
                None,
            );
            return None;
        }
        let style = self.slicer_style(s.style.as_deref(), "SlicerStyle", "slicers", path)?;
        let title = self.slicer_title(&s.title, &label, path)?;
        for (key, side) in [("width", s.width), ("height", s.height)] {
            if !(8.0..=MAX_SIDE).contains(&side) {
                self.err(
                    &format!("{path}/{key}"),
                    format!("a slicer is from 8 to {MAX_SIDE} pixels wide and high"),
                    None,
                );
                return None;
            }
        }
        let body = self.text_box(
            &TextBox {
                text: format!("Slicer: {label}\nThis program does not show slicers."),
                at: s.at.clone(),
                width: s.width,
                height: s.height,
                fill: Some(Paint::Color(Color::Rgb(255, 255, 255))),
                alt: s.alt.clone(),
                ..TextBox::default()
            },
            path,
        )?;
        // A table is known by its place on its sheet.
        let key = match of {
            SlicerOf::Table { .. } => (si, of.clone()),
            _ => (0, of.clone()),
        };
        let together = self.slicer_caches.get(&key).cloned();
        let (name, cache) = self.slicer_names(&label, "Slicer_", together);
        self.slicer_caches.insert(key, cache.clone());
        Some(PlanSlicer {
            name,
            cache,
            of,
            column: label,
            title,
            buttons: s.buttons as u32,
            button_height: s.button_height as u32,
            style,
            body,
        })
    }

    /// The look of a slicer or a timeline as Excel names it, such as
    /// `SlicerStyleLight1`.
    pub(super) fn slicer_style(
        &mut self,
        style: Option<&str>,
        prefix: &str,
        what: &str,
        path: &str,
    ) -> Option<String> {
        let Some(w) = style.map(str::trim) else {
            return Some(format!("{prefix}Light1"));
        };
        let lower = w.to_ascii_lowercase();
        let tone = [("light", "Light"), ("dark", "Dark")]
            .into_iter()
            .find_map(|(p, tone)| Some((tone, lower.strip_prefix(p)?)));
        match tone {
            Some((tone, n)) if matches!(n, "1" | "2" | "3" | "4" | "5" | "6") => {
                Some(format!("{prefix}{tone}{n}"))
            }
            _ => {
                self.err(
                    &format!("{path}/style"),
                    format!("\"{w}\" is not a look of {what}"),
                    Some("write \"light1\" to \"light6\" or \"dark1\" to \"dark6\"".into()),
                );
                None
            }
        }
    }

    /// The title of a slicer or a timeline, if one is shown.
    pub(super) fn slicer_title(
        &mut self,
        title: &SlicerTitle,
        label: &str,
        path: &str,
    ) -> Option<Option<String>> {
        match title {
            SlicerTitle::Column => Some(Some(label.to_owned())),
            SlicerTitle::None => Some(None),
            SlicerTitle::Text(t) if t.trim().is_empty() => {
                self.err(
                    &format!("{path}/title"),
                    "the title is empty",
                    Some("write \"title\": false for none".into()),
                );
                None
            }
            SlicerTitle::Text(t) => {
                if utf16_len(t) > 255
                    || !t.chars().all(|c| allowed_char(c) && c != '\n' && c != '\t')
                {
                    self.err(
                        &format!("{path}/title"),
                        "a title has up to 255 characters on one line",
                        None,
                    );
                    return None;
                }
                Some(Some(t.clone()))
            }
        }
    }

    /// A name for a slicer or a timeline that no other has, and the name of
    /// what it remembers, which is a defined name as well: `together` if it
    /// remembers it with others.
    pub(super) fn slicer_names(
        &mut self,
        label: &str,
        prefix: &str,
        together: Option<String>,
    ) -> (String, String) {
        // The name of a column may hold what a name of the workbook may not.
        let plain: String = label
            .chars()
            .map(|c| if plain_sign(c) { c } else { '_' })
            .take(100)
            .collect();
        let mut n = 0;
        let (name, cache) = loop {
            let (name, cache) = if n == 0 {
                (label.to_owned(), format!("{prefix}{plain}"))
            } else {
                (format!("{label} {n}"), format!("{prefix}{plain}{n}"))
            };
            // Nor should one read like a code for a character.
            let clear = |s: String| match coded(&s) == s {
                true => s,
                false => s.replace("_x", "_X"),
            };
            let (name, cache) = (clear(name), clear(cache));
            n += 1;
            if !self.taken_slicers.contains(&name.to_lowercase())
                && (together.is_some() || !self.taken_names.contains(&cache.to_lowercase()))
            {
                break (name, together.clone().unwrap_or(cache));
            }
        };
        self.taken_slicers.insert(name.to_lowercase());
        self.taken_names.insert(cache.to_lowercase());
        (name, cache)
    }
}
