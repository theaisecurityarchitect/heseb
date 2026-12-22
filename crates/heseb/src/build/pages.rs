//! How the pages of a printed sheet fall: no chart and no picture is cut in
//! two where that can be helped. Excel measures with the printer, so all of
//! this is an estimate with a little room.

use super::{Builder, CellRef, Hidden, MAX_COLS, MAX_ROWS, PlanPrint, PlanSheet};
use crate::addr::col_name;
use crate::write::column_pixels;

/// Sheets on which something is drawn further down are not looked at.
const MOST_ROWS: usize = 200_000;
/// How many rows are measured in all sheets together.
pub(super) const ALL_ROWS: usize = 1_000_000;
/// The room for the numbers of the rows and the letters of the columns.
const NAMES: (f64, f64) = (50.0, 20.0);
/// The smallest print that is chosen without being asked for, in per cent.
const SMALLEST: f64 = 50.0;
/// The part of a page that is counted on.
const ROOM: f64 = 0.97;
/// The pixels of a sheet in one inch of paper.
const PIXELS: f64 = 96.0;
/// The most page breaks that are put in.
const MOST_BREAKS: usize = 500;

/// Something drawn on the sheet, with its edges in pixels.
struct Drawn {
    what: String,
    at: CellRef,
    left: f64,
    right: f64,
    top: f64,
    bottom: f64,
}

/// Where columns or rows begin, in pixels, with the end of the last.
struct Edges(Vec<f64>);

impl Edges {
    fn end(&self) -> f64 {
        self.0.last().copied().unwrap_or(0.0)
    }

    fn start(&self, i: usize) -> f64 {
        self.0.get(i).copied().unwrap_or_else(|| self.end())
    }

    /// Where the page ends that begins at `from` and has `room` pixels.
    fn page(&self, from: usize, room: f64) -> usize {
        let last = self.0.len() - 1;
        let from = from.min(last);
        // Half a pixel is nothing on paper, but much in rounding.
        let until = self.0[from] + room + 0.5;
        let full = self.0.partition_point(|x| *x <= until).saturating_sub(1);
        full.clamp((from + 1).min(last), last)
    }

    /// Where the pages end that hold `page` pixels each, the later ones less
    /// by what is `repeated`. A new page starts after each of `breaks` too,
    /// which are in rising order.
    fn pages(&self, first: usize, page: f64, repeated: f64, breaks: &[u32]) -> Vec<f64> {
        let mut out = Vec::new();
        let last = self.0.len() - 1;
        let mut from = first.min(last);
        let mut room = page;
        while from < last {
            let mut to = self.page(from, room);
            if let Some(b) = breaks.get(breaks.partition_point(|b| *b as usize <= from)) {
                to = to.min(*b as usize);
            }
            out.push(self.0[to]);
            from = to;
            room = (page - repeated).max(1.0);
        }
        out
    }

    /// The breaks that keep every group whole on all papers, from the first
    /// group to the last; `None` if one is larger than a page.
    fn arrange(
        &self,
        first: usize,
        papers: &[f64],
        repeated: f64,
        groups: &[Group],
    ) -> Option<Vec<u32>> {
        let later = |page: f64| (page - repeated).max(1.0);
        let last = self.0.len() - 1;
        let mut at: Vec<(usize, f64)> = papers.iter().map(|p| (first.min(last), *p)).collect();
        let mut breaks = Vec::new();
        for g in groups {
            let mut whole = true;
            for ((from, room), page) in at.iter_mut().zip(papers) {
                let mut end = self.page(*from, *room);
                while end < last && self.0[end] <= g.from + 1.0 {
                    (*from, *room) = (end, later(*page));
                    end = self.page(*from, *room);
                }
                whole &= self.0[end] >= g.to - 1.0;
            }
            if whole {
                continue;
            }
            let start = g.start as usize;
            if start <= first || breaks.len() >= MOST_BREAKS {
                return None;
            }
            for ((from, room), page) in at.iter_mut().zip(papers) {
                (*from, *room) = (start, later(*page));
                if self.0[self.page(*from, *room)] < g.to - 1.0 {
                    return None;
                }
            }
            breaks.push(g.start);
        }
        Some(breaks)
    }
}

/// Drawings that lie beside each other, so that no page can end among them.
struct Group {
    /// The row or the column it begins in, from 0.
    start: u32,
    from: f64,
    to: f64,
}

/// The groups along one side, in rising order.
fn groups(mut all: Vec<Group>) -> Vec<Group> {
    all.sort_by(|a, b| a.from.total_cmp(&b.from).then(a.start.cmp(&b.start)));
    let mut out: Vec<Group> = Vec::new();
    for g in all {
        match out.last_mut() {
            Some(l) if g.from < l.to - 1.0 => l.to = l.to.max(g.to),
            _ => out.push(g),
        }
    }
    out
}

/// The size of the largest group.
fn largest(groups: &[Group]) -> f64 {
    groups.iter().map(|g| g.to - g.from).fold(1.0, f64::max)
}

/// Whether an edge of a page runs through something.
fn is_cut(ends: &[f64], from: f64, to: f64) -> bool {
    let i = ends.partition_point(|e| *e <= from + 1.0);
    ends.get(i).is_some_and(|e| *e < to - 1.0)
}

/// The width and the height of a paper in inches, by its number in Excel.
fn paper(code: u8) -> Option<(f64, f64)> {
    Some(match code {
        1 => (8.5, 11.0),
        3 => (11.0, 17.0),
        5 => (8.5, 14.0),
        7 => (7.25, 10.5),
        8 => (11.69, 16.54),
        9 => (8.27, 11.69),
        11 => (5.83, 8.27),
        12 => (10.12, 14.33),
        13 => (7.17, 10.12),
        _ => return None,
    })
}

/// A sheet on its paper.
struct Sheet {
    columns: Edges,
    rows: Edges,
    drawn: Vec<Drawn>,
    /// The room for the sheet on each paper it may be printed on, in pixels.
    papers: Vec<(f64, f64)>,
    first: (usize, usize),
    repeated: (f64, f64),
    /// The room the letters and the numbers beside the cells take.
    names: (f64, f64),
}

impl Sheet {
    /// The room for cells on each paper, at a scale.
    fn rooms(&self, scale: f64) -> (Vec<f64>, Vec<f64>) {
        (self.papers.iter())
            .map(|(w, h)| {
                (
                    (w / scale - self.names.0).max(1.0),
                    (h / scale - self.names.1).max(1.0),
                )
            })
            .unzip()
    }

    /// The numbers of what is cut.
    fn cut(&self, print: &PlanPrint, scale: f64) -> Vec<usize> {
        let mut cut = vec![false; self.drawn.len()];
        // Fitted to pages, Excel passes over the breaks that were set.
        let breaks = |own: &[u32]| {
            let mut own = if print.fit.is_some() {
                Vec::new()
            } else {
                own.to_vec()
            };
            own.sort_unstable();
            own
        };
        let (columns, rows) = (breaks(&print.column_breaks), breaks(&print.row_breaks));
        let (widths, heights) = self.rooms(scale);
        for (width, height) in widths.into_iter().zip(heights) {
            let x = (self.columns).pages(self.first.0, width, self.repeated.0, &columns);
            let y = (self.rows).pages(self.first.1, height, self.repeated.1, &rows);
            for (d, cut) in self.drawn.iter().zip(&mut cut) {
                *cut |= is_cut(&x, d.left, d.right) || is_cut(&y, d.top, d.bottom);
            }
        }
        (0..cut.len()).filter(|i| cut[*i]).collect()
    }

    /// New pages or a smaller print that leave everything whole. What the
    /// sheet says of size, pages and breaks is not looked at.
    fn arranged(&self, print: &PlanPrint) -> Option<PlanPrint> {
        let columns = groups(
            (self.drawn.iter())
                .map(|d| Group {
                    start: d.at.col,
                    from: d.left,
                    to: d.right,
                })
                .collect(),
        );
        let rows = groups(
            (self.drawn.iter())
                .map(|d| Group {
                    start: d.at.row,
                    from: d.top,
                    to: d.bottom,
                })
                .collect(),
        );
        // So small that the sheet is as wide as the page, or only what is
        // drawn fits on one.
        let least = |width: f64| {
            let tall = largest(&rows) + self.repeated.1 + self.names.1;
            let all = (self.papers.iter()).map(|(w, h)| (w / (width + self.names.0)).min(h / tall));
            (all.fold(1.0, f64::min) * 100.0).floor()
        };
        for (percent, may_part) in [
            (100.0, false),
            (least(self.columns.end().max(1.0)), false),
            (least(largest(&columns) + self.repeated.0), true),
        ] {
            if percent < SMALLEST {
                continue;
            }
            let (widths, heights) = self.rooms(percent / 100.0);
            let across = (self.columns).arrange(self.first.0, &widths, self.repeated.0, &columns);
            let down = (self.rows).arrange(self.first.1, &heights, self.repeated.1, &rows);
            let (Some(across), Some(down)) = (across, down) else {
                continue;
            };
            if !across.is_empty() && !may_part {
                continue;
            }
            let p = PlanPrint {
                scale: (percent < 100.0).then_some(percent as u16),
                fit: None,
                column_breaks: across,
                row_breaks: down,
                ..print.clone()
            };
            if self.cut(&p, percent / 100.0).is_empty() {
                return Some(p);
            }
        }
        None
    }

    /// What to do about a drawing that is cut.
    fn way_out(&self, print: &PlanPrint) -> String {
        let beyond =
            |d: &Drawn| d.right > self.columns.end() + 1.0 || d.bottom > self.rows.end() + 1.0;
        if print.area.is_some() && self.drawn.iter().any(beyond) {
            return "let the \"area\" reach around all that is drawn, or give it another place or size"
                .into();
        }
        let Some(better) = self.arranged(print) else {
            return "give it another place or a smaller size".into();
        };
        let mut say = Vec::new();
        if let Some(s) = better.scale {
            say.push(format!("\"scale\": {s}"));
        }
        if !better.row_breaks.is_empty() {
            say.push(format!("\"breaks_after_rows\": {:?}", better.row_breaks));
        }
        if !better.column_breaks.is_empty() {
            let names: Vec<String> = (better.column_breaks.iter())
                .map(|c| col_name(c.saturating_sub(1)))
                .collect();
            say.push(format!("\"breaks_after_columns\": {names:?}"));
        }
        let mut leave = Vec::new();
        if print.scale.is_some() && better.scale.is_none() {
            leave.push("\"scale\"");
        }
        if print.fit.is_some() {
            leave.push("\"fit\"");
        }
        if !print.row_breaks.is_empty() && better.row_breaks.is_empty() {
            leave.push("\"breaks_after_rows\"");
        }
        if !print.column_breaks.is_empty() && better.column_breaks.is_empty() {
            leave.push("\"breaks_after_columns\"");
        }
        let long = better.row_breaks.len() + better.column_breaks.len() > 10;
        if long && print.area.is_none() {
            return "leave out \"scale\", \"fit\" and the breaks of \"print\": then Heseb arranges the pages"
                .into();
        }
        let mut out = String::new();
        if !say.is_empty() {
            out = format!("in \"print\" say {}", say.join(", "));
        }
        if !leave.is_empty() {
            out += if out.is_empty() {
                "in \"print\" "
            } else {
                ", and "
            };
            out += &format!("leave out {}", leave.join(", "));
        }
        out
    }
}

impl Builder<'_> {
    /// Sets a sheet so that no page cuts a chart or a picture in two, if its
    /// author says nothing of the size and the pages. Else it warns.
    pub(super) fn pages(&mut self, si: usize, budget: &mut usize) {
        if self.sheets[si].hidden != Hidden::No {
            return;
        }
        let Some(sheet) = self.on_paper(si, *budget) else {
            return;
        };
        *budget = budget.saturating_sub(sheet.rows.0.len());
        let print = &self.sheets[si].print;
        let free = print.scale.is_none()
            && print.fit.is_none()
            && print.area.is_none()
            && print.row_breaks.is_empty()
            && print.column_breaks.is_empty();
        let scale = match (print.scale, print.fit) {
            (Some(s), _) => f64::from(s) / 100.0,
            (None, Some((across, down))) => {
                let part = |pages: u16, room: f64, all: f64| {
                    if pages == 0 || all <= 0.0 {
                        1.0
                    } else {
                        f64::from(pages) * room / all
                    }
                };
                let all = (sheet.papers.iter())
                    .map(|(w, h)| {
                        part(across, *w, sheet.columns.end() + sheet.names.0).min(part(
                            down,
                            *h,
                            sheet.rows.end() + sheet.names.1,
                        ))
                    })
                    .fold(1.0, f64::min);
                all.max(0.1)
            }
            _ => 1.0,
        };
        let cut = sheet.cut(print, scale);
        if cut.is_empty() {
            return;
        }
        if free && let Some(better) = sheet.arranged(print) {
            self.sheets[si].print = better;
            return;
        }
        let hint = sheet.way_out(print);
        let named: Vec<&str> = cut
            .iter()
            .take(5)
            .map(|i| sheet.drawn[*i].what.as_str())
            .collect();
        let more = match cut.len() - named.len() {
            0 => String::new(),
            n => format!(" and {n} more"),
        };
        let message = format!(
            "on paper the edge of a page cuts {}{more}",
            named.join(", ")
        );
        self.warn(&format!("/sheets/{si}/print"), message, Some(hint));
    }

    /// Measures a sheet on which something is drawn.
    fn on_paper(&self, si: usize, budget: usize) -> Option<Sheet> {
        let s = &self.sheets[si];
        let mut all: Vec<(String, CellRef, f64, f64)> = Vec::new();
        for c in &s.charts {
            all.push((format!("the chart at {}", c.at), c.at, c.width, c.height));
        }
        for c in &s.new_charts {
            let (w, h) = (f64::from(c.body.width), f64::from(c.body.height));
            all.push((format!("the chart at {}", c.body.at), c.body.at, w, h));
        }
        for i in &s.images {
            all.push((format!("the picture at {}", i.at), i.at, i.width, i.height));
        }
        if let Some(a) = s.print.area {
            all.retain(|(_, at, ..)| a.contains(*at));
        }
        if all.is_empty() {
            return None;
        }
        let columns = self.columns_until(s, &all);
        let rows = self.rows_until(s, &all, budget.min(MOST_ROWS))?;
        // What reaches beyond the end of the sheet ends there.
        let end = if s.print.area.is_some() {
            (f64::MAX, f64::MAX)
        } else {
            (columns.end(), rows.end())
        };
        let drawn = all
            .into_iter()
            .map(|(what, at, width, height)| {
                let (left, top) = (columns.start(at.col as usize), rows.start(at.row as usize));
                Drawn {
                    what,
                    at,
                    left,
                    right: (left + width).min(end.0),
                    top,
                    bottom: (top + height).min(end.1),
                }
            })
            .collect();
        let p = &s.print;
        let [left, right, top, bottom, ..] = p.margins.unwrap_or([0.7, 0.7, 0.75, 0.75, 0.3, 0.3]);
        // Without a word the printer decides, which has either of these.
        let papers = match p.paper {
            Some(code) => vec![paper(code)?],
            None => vec![paper(9)?, paper(1)?],
        };
        let papers = papers
            .into_iter()
            .map(|(w, h)| {
                if p.landscape == Some(true) {
                    (h, w)
                } else {
                    (w, h)
                }
            })
            .map(|(w, h)| {
                let room = |all: f64, edges: f64| ((all - edges) * PIXELS * ROOM).max(1.0);
                (room(w, left + right), room(h, top + bottom))
            })
            .collect();
        let span = |edges: &Edges, r: Option<(u32, u32)>| {
            r.map_or(0.0, |(a, b)| {
                edges.start(b as usize + 1) - edges.start(a as usize)
            })
        };
        let first = p.area.map_or((0, 0), |a| (a.c1 as usize, a.r1 as usize));
        let repeated = (span(&columns, p.repeat_columns), span(&rows, p.repeat_rows));
        Some(Sheet {
            columns,
            rows,
            drawn,
            papers,
            first,
            repeated,
            names: if p.headings { NAMES } else { (0.0, 0.0) },
        })
    }

    fn columns_until(&self, s: &PlanSheet, all: &[(String, CellRef, f64, f64)]) -> Edges {
        let area = s.print.area.map_or(MAX_COLS, |a| a.c2 + 1);
        let mut lefts: Vec<(u32, f64)> = all.iter().map(|a| (a.1.col, a.2)).collect();
        lefts.sort_by_key(|l| l.0);
        let mut lefts = lefts.into_iter().peekable();
        let mut edges = vec![0.0];
        let (mut x, mut right) = (0.0, 0.0f64);
        for c in 0..area {
            while let Some((_, width)) = lefts.next_if(|l| l.0 == c) {
                right = right.max(x + width);
            }
            if lefts.peek().is_none() && c >= s.used_cols && x >= right {
                break;
            }
            let col = s.columns.get(&c);
            if !col.is_some_and(|c| c.hidden) {
                x += col.and_then(|c| c.width).map_or(64.0, column_pixels);
            }
            edges.push(x);
        }
        Edges(edges)
    }

    fn rows_until(
        &self,
        s: &PlanSheet,
        all: &[(String, CellRef, f64, f64)],
        most: usize,
    ) -> Option<Edges> {
        let base = self.base_size();
        let usual = 20.0 * base / 11.0;
        let last = all.iter().map(|a| a.1.row).max()? as usize;
        let mut tops: Vec<(usize, f64)> = all.iter().map(|a| (a.1.row as usize, a.3)).collect();
        tops.sort_by_key(|t| t.0);
        // Down to the last cell, for a print that is fitted to pages.
        let used = match s.print.fit {
            Some((_, down)) if down > 0 => s.used_rows as usize,
            _ => 0,
        };
        let end = s.print.area.map_or(MAX_ROWS, |a| a.r2 + 1) as usize;
        if last.max(used) >= most {
            return None;
        }
        let mut edges = vec![0.0];
        let (mut y, mut bottom) = (0.0, 0.0f64);
        let mut tops = tops.into_iter().peekable();
        for r in 0..end.min(most) {
            while let Some((_, height)) = tops.next_if(|t| t.0 == r) {
                bottom = bottom.max(y + height);
            }
            if r > last && r >= used && y >= bottom {
                break;
            }
            let row = s.rows.get(&(r as u32));
            if !row.is_some_and(|r| r.hidden) {
                y += match row.and_then(|r| r.height) {
                    Some(points) => points * 4.0 / 3.0,
                    // Larger letters make the row higher.
                    None => (s.cells.range((r as u32, 0)..=(r as u32, MAX_COLS)))
                        .filter_map(|(_, c)| self.styles[c.style as usize].size)
                        .map(|size| size.0 * 20.0 / 11.0)
                        .fold(usual, f64::max),
                };
            }
            edges.push(y);
        }
        Some(Edges(edges))
    }
}
