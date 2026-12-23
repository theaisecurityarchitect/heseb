//! The format `percent`: as many decimals as the values need.

use super::*;
use crate::style::{percent_code, percent_places};

impl Builder<'_> {
    /// Gives cells with the format `percent` the decimals their values need,
    /// so that 0.036 is not shown as 4%. Those of a column get the same.
    ///
    /// Done before anything goes by what cells show, and again when filters
    /// have had their say and when pivot tables are filled.
    pub(super) fn settle_percents(&mut self) {
        if !self.percents_set {
            self.percents_set = true;
            for (i, s) in self.styles.iter_mut().enumerate() {
                if s.format.as_deref() == Some("percent") {
                    s.format = Some(percent_code(0).into());
                    self.percents.insert(i as u32);
                }
            }
            // A look with a code of its own never becomes one of these.
            let percents = &self.percents;
            self.style_ids.retain(|_, id| !percents.contains(id));
        }
        if self.percents.is_empty() {
            return;
        }
        let mut places: HashMap<(usize, u32), usize> = HashMap::new();
        for (si, s) in self.sheets.iter().enumerate() {
            for (&(row, col), cell) in s.cells.iter() {
                if !self.percents.contains(&cell.style) {
                    continue;
                }
                let n = match &cell.content {
                    Content::Number(n) => percent_places(*n, false),
                    Content::Spilled(Value::Num(n)) => percent_places(*n, true),
                    Content::Formula(_) => match self.eng.result(si as u32, row, col) {
                        Some(Value::Num(n)) => percent_places(n, true),
                        _ => 0,
                    },
                    _ => 0,
                };
                let most = places.entry((si, col)).or_default();
                *most = n.max(*most);
            }
        }
        // How many decimals each look is used with.
        let mut wanted: BTreeMap<u32, BTreeSet<usize>> = BTreeMap::new();
        let need = |si: usize, col: u32| places.get(&(si, col)).copied().unwrap_or(0);
        for (si, s) in self.sheets.iter().enumerate() {
            let cells = s.cells.iter().map(|(at, c)| (at.1, c.style));
            let own = self.col_style[si].iter().map(|(c, s)| (*c, *s));
            let whole = s.columns.iter().map(|(c, p)| (*c, p.style));
            for (col, style) in cells.chain(own).chain(whole) {
                if self.percents.contains(&style) {
                    wanted.entry(style).or_default().insert(need(si, col));
                }
            }
        }
        // The look itself takes one of them; more are made for the others, as
        // far as there is room.
        let mut made: HashMap<(u32, usize), u32> = HashMap::new();
        for (style, all) in wanted {
            let mut all = all.into_iter().rev();
            if let Some(most) = all.next() {
                self.styles[style as usize].format = Some(percent_code(most).into());
            }
            for n in all {
                if self.styles.len() >= self.limits.styles {
                    break;
                }
                let mut props = self.styles[style as usize].clone();
                props.format = Some(percent_code(n).into());
                let id = self.styles.len() as u32;
                self.styles.push(props);
                self.percents.insert(id);
                made.insert((style, n), id);
            }
        }
        if made.is_empty() {
            return;
        }
        let new = |si: usize, col: u32, style: &mut u32| {
            if let Some(&id) = made.get(&(*style, need(si, col))) {
                *style = id;
            }
        };
        for (si, s) in self.sheets.iter_mut().enumerate() {
            for ((_, col), cell) in s.cells.iter_mut() {
                new(si, *col, &mut cell.style);
            }
            for (col, style) in &mut self.col_style[si] {
                new(si, *col, style);
            }
            for (col, c) in &mut s.columns {
                new(si, *col, &mut c.style);
            }
        }
    }
}
