//! Warnings of formulas and names that point to cells in which nothing stands.

use super::*;
use crate::formula::empty::{Empties, looked_at};
use crate::formula::value::AreaRef;

impl Builder<'_> {
    /// Whether somebody may type into a cell of a protected sheet.
    fn is_unlocked(&self, si: usize, at: CellRef) -> bool {
        let own = self.sheets[si]
            .cells
            .get(&(at.row, at.col))
            .map(|c| c.style);
        let row = self.row_style[si].get(&at.row).copied();
        let col = self.col_style[si].get(&at.col).copied();
        let looks = [own, row, col, Some(self.sheet_style[si])];
        let mut said = (looks.iter().flatten()).filter_map(|s| self.styles[*s as usize].locked);
        said.next() == Some(false)
    }

    /// Tells which formulas and names point to empty cells. Cells with a rule
    /// for what may be typed, and those that a protected sheet leaves open,
    /// wait for somebody to fill them in.
    pub(super) fn empty_reads(&mut self) {
        // In a workbook that is there already not every cell is known.
        if self.joins || self.cx.count() > 0 {
            return;
        }
        let mut open = |a: AreaRef| {
            let si = a.sheet as usize;
            let cells = looked_at(a);
            let mut work = cells.len() as u64;
            if cells.into_iter().any(|at| self.is_unlocked(si, at)) {
                return (true, work);
            }
            let mut ruled = self.sheets[si].validations.iter().flat_map(|v| &v.ranges);
            let found = ruled.any(|r| {
                work += 1;
                r.overlaps(&a.range)
            });
            (found, work)
        };
        let mut found = Empties::new(&self.eng, &mut open, false);
        for (name, def) in &self.wb.names {
            let scope = def.sheet.as_deref().and_then(|s| self.eng.sheet_by_name(s));
            if let Some(d) = self.eng.name(name, scope.unwrap_or(0)) {
                let path = format!("/names/{}", esc(name));
                found.name(name, &d.expr, scope.unwrap_or(0), &path);
            }
        }
        for f in &self.eng.formulas {
            found.learn(&f.expr, f.sheet, f.cell);
        }
        for (p, f) in self.pending.iter().zip(&self.eng.formulas) {
            found.formula(&f.expr, f.sheet, f.cell, &p.path);
        }
        for w in found.warnings() {
            self.warn(&w.path, w.message, w.hint);
        }
    }
}
