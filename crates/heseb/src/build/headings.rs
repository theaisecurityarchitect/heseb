//! Headings stand over their numbers: Excel puts numbers to the right and
//! texts to the left, so that a heading and its column drift apart.

use std::collections::HashSet;

use super::{Builder, Content};
use crate::formula::Value;
use crate::style::{Align, HAlign, StyleProps};

/// How far a heading keeps from the edge where a filter button stands.
const BESIDE_BUTTON: u8 = 2;
/// How many cells of a column are looked at to find its first content.
const MOST_CELLS: usize = 1000;
/// How many headings outside of tables are looked at in a sheet.
const MOST_HEADINGS: usize = 100_000;

impl Builder<'_> {
    /// Aligns the headings of a sheet like the columns under them, where
    /// nothing is said of it: those of tables, and rows of nothing but texts
    /// that are bold or stay in place while the sheet scrolls.
    pub(super) fn headings(&mut self, si: usize) {
        // Each with whether a filter button stands in it.
        let mut found: Vec<((u32, u32), HAlign, bool)> = Vec::new();
        for t in self.sheets[si].tables.iter().filter(|t| t.header) {
            let last = t.range.r2 - u32::from(t.totals);
            for c in t.range.c1..=t.range.c2 {
                let below = (t.range.r1 + 1..=last)
                    .take(MOST_CELLS)
                    .find_map(|r| self.stands(si, r, c));
                if let Some(Some(h)) = below {
                    found.push(((t.range.r1, c), h, t.filter));
                }
            }
        }
        let sheet = &self.sheets[si];
        let frozen = sheet.freeze.rows;
        let mut row = None;
        let mut texts: Vec<u32> = Vec::new();
        let mut rows: Vec<(u32, Vec<u32>)> = Vec::new();
        let mut plain = true;
        let mut seen = 0;
        let mut end = |row: Option<u32>, texts: &mut Vec<u32>, plain: bool| {
            seen += texts.len();
            if let Some(r) = row.filter(|_| plain && texts.len() > 1 && seen <= MOST_HEADINGS) {
                rows.push((r, std::mem::take(texts)));
            }
            texts.clear();
        };
        for (&(r, c), cell) in &sheet.cells {
            if row != Some(r) {
                end(row, &mut texts, plain);
                (row, plain) = (Some(r), true);
            }
            match &cell.content {
                Content::Blank => {}
                Content::Text(_)
                    if plain && (frozen == r + 1 || self.styles[cell.style as usize].is_bold()) =>
                {
                    texts.push(c);
                }
                _ => plain = false,
            }
        }
        end(row, &mut texts, plain);
        let sheet = &self.sheets[si];
        // Of merged cells only the first holds something.
        let merged: HashSet<(u32, u32)> = sheet.merges.iter().map(|m| (m.r1, m.c1)).collect();
        for (r, columns) in rows {
            let tables: Vec<_> = (sheet.tables.iter())
                .map(|t| t.range)
                .filter(|t| (t.r1..=t.r2).contains(&r))
                .collect();
            let button = (sheet.filter.as_ref())
                .map(|f| f.range)
                .filter(|f| f.r1 == r);
            for c in columns {
                let taken =
                    merged.contains(&(r, c)) || tables.iter().any(|t| (t.c1..=t.c2).contains(&c));
                if let Some(Some(h)) = self.stands(si, r + 1, c)
                    && !taken
                {
                    let button = button.is_some_and(|f| (f.c1..=f.c2).contains(&c));
                    found.push(((r, c), h, button));
                }
            }
        }
        for (at, h, button) in found {
            // The look of a heading is not worth an error for too many looks.
            if self.styles.len() + 2 > self.limits.styles {
                return;
            }
            let Some(style) = self.sheets[si].cells.get(&at).map(|c| c.style) else {
                continue;
            };
            // An indent counts from the side the author had in mind.
            let own = &self.styles[style as usize];
            if own.align.is_some_and(|a| a.h.is_some()) || own.indent.is_some_and(|i| i > 0) {
                continue;
            }
            let over = StyleProps {
                align: Some(Align {
                    h: Some(h),
                    v: None,
                }),
                indent: (button && h == HAlign::Right).then_some(BESIDE_BUTTON),
                ..StyleProps::default()
            };
            let over = self.intern(over, "");
            let style = self.merge(style, over);
            if let Some(cell) = self.sheets[si].cells.get_mut(&at) {
                cell.style = style;
            }
        }
    }

    /// Where the content of a cell stands: `None` if it has none, and
    /// `Some(None)` where a heading would stand anyway.
    fn stands(&self, si: usize, row: u32, col: u32) -> Option<Option<HAlign>> {
        let cell = self.sheets[si].cells.get(&(row, col))?;
        let number = match &cell.content {
            Content::Blank => return None,
            Content::Number(_) => true,
            Content::Formula(f) => match &f.result {
                Some(v) => matches!(v, Value::Num(_)),
                // Left to Excel: a format of numbers tells it.
                None => (self.styles[cell.style as usize].format.as_deref())
                    .is_some_and(|f| !matches!(f, "General" | "@")),
            },
            Content::Spilled(v) => matches!(v, Value::Num(_)),
            _ => false,
        };
        Some(
            match self.styles[cell.style as usize].align.and_then(|a| a.h) {
                Some(h @ (HAlign::Right | HAlign::Center)) => Some(h),
                None | Some(HAlign::General) if number => Some(HAlign::Right),
                _ => None,
            },
        )
    }
}
