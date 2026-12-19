//! Slicers: buttons that filter a table by one of its columns.

use super::drawings::MAX_SIDE;
use super::*;
use crate::edit::patch::coded;
use crate::model::{Paint, Slicer, SlicerTitle, TextBox};

/// A checked slicer.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanSlicer {
    /// The name, which no other slicer has.
    pub name: String,
    /// The name of what it remembers, which is a defined name as well.
    pub cache: String,
    /// The table, as an index into those of the sheet.
    pub table: usize,
    /// The column of the table, from 0.
    pub column: usize,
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
            if let Some(p) = self.slicer(si, s, &path) {
                self.sheets[si].slicers.push(p);
            }
        }
    }

    fn slicer(&mut self, si: usize, s: &Slicer, path: &str) -> Option<PlanSlicer> {
        let tables = &self.sheets[si].tables;
        let found = tables
            .iter()
            .position(|t| t.name.eq_ignore_ascii_case(s.table.trim()));
        let Some(ti) = found else {
            let names: Vec<&str> = tables.iter().map(|t| t.name.as_str()).collect();
            let hint =
                suggest(&s.table, &names).or_else(|| Some("name a table of the same sheet".into()));
            self.err(
                &format!("{path}/table"),
                format!("this sheet has no table named \"{}\"", s.table),
                hint,
            );
            return None;
        };
        let t = &tables[ti];
        let want = s.column.trim().to_lowercase();
        let Some(column) = t.columns.iter().position(|c| c.name.to_lowercase() == want) else {
            let names: Vec<&str> = t.columns.iter().map(|c| c.name.as_str()).collect();
            let hint = suggest(&s.column, &names);
            let message = format!("the table {} has no column \"{}\"", t.name, s.column);
            self.err(&format!("{path}/column"), message, hint);
            return None;
        };
        if !t.header || !t.filter {
            self.err(
                path,
                "a slicer needs a table with a header row and filter buttons",
                Some("leave out \"header\": false and \"filter\": false at the table".into()),
            );
            return None;
        }
        let label = t.columns[column].name.clone();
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
        let style = match s.style.as_deref().map(str::trim) {
            None => "SlicerStyleLight1".to_owned(),
            Some(w) => {
                let lower = w.to_ascii_lowercase();
                let tone = [("light", "Light"), ("dark", "Dark")]
                    .into_iter()
                    .find_map(|(p, tone)| Some((tone, lower.strip_prefix(p)?)));
                match tone {
                    Some((tone, n)) if matches!(n, "1" | "2" | "3" | "4" | "5" | "6") => {
                        format!("SlicerStyle{tone}{n}")
                    }
                    _ => {
                        self.err(
                            &format!("{path}/style"),
                            format!("\"{w}\" is not a look of slicers"),
                            Some("write \"light1\" to \"light6\" or \"dark1\" to \"dark6\"".into()),
                        );
                        return None;
                    }
                }
            }
        };
        let title = match &s.title {
            SlicerTitle::Column => Some(label.clone()),
            SlicerTitle::None => None,
            SlicerTitle::Text(t) if t.trim().is_empty() => {
                self.err(
                    &format!("{path}/title"),
                    "the title is empty",
                    Some("write \"title\": false for a slicer without one".into()),
                );
                return None;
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
                Some(t.clone())
            }
        };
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
        // The name of a column may hold what a name of the workbook may not.
        let plain: String = label
            .chars()
            .map(|c| if plain_sign(c) { c } else { '_' })
            .take(100)
            .collect();
        let mut n = 0;
        let (name, cache) = loop {
            let (name, cache) = if n == 0 {
                (label.clone(), format!("Slicer_{plain}"))
            } else {
                (format!("{label} {n}"), format!("Slicer_{plain}{n}"))
            };
            // Nor should one read like a code for a character.
            let clear = |s: String| match coded(&s) == s {
                true => s,
                false => s.replace("_x", "_X"),
            };
            let (name, cache) = (clear(name), clear(cache));
            n += 1;
            if !self.taken_slicers.contains(&name.to_lowercase())
                && !self.taken_names.contains(&cache.to_lowercase())
            {
                break (name, cache);
            }
        };
        self.taken_slicers.insert(name.to_lowercase());
        self.taken_names.insert(cache.to_lowercase());
        Some(PlanSlicer {
            name,
            cache,
            table: ti,
            column,
            title,
            buttons: s.buttons as u32,
            button_height: s.button_height as u32,
            style,
            body,
        })
    }
}
