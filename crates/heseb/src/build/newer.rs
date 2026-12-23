//! The kinds of charts that came to Excel in 2016: waterfalls, treemaps,
//! sunbursts, histograms, pareto charts, box plots and funnels. They are
//! written in a form of their own, and Excel works out what they show.

use super::*;
use crate::model::{Headings, Quartiles, Series};

/// The most levels the parts of a treemap or a sunburst have.
const MAX_LEVELS: u32 = 8;
/// The most ranges a histogram has.
const MAX_BINS: u32 = 100;
/// The most points whose names are looked at.
pub(crate) const MAX_NAMED: u32 = 100_000;

/// A checked chart of the newer kinds.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanNewChart {
    /// The kind.
    pub kind: ChartKind,
    /// Its place and size, and what programs show that do not know it.
    pub body: PlanTextBox,
    /// The title.
    pub title: Option<String>,
    /// The series; only box plots have more than one.
    pub series: Vec<PlanSeries>,
    /// The axis of categories.
    pub x_axis: Axis,
    /// The axis of values.
    pub y_axis: Axis,
    /// Where the legend stands.
    pub legend: LegendPosition,
    /// The labels.
    pub labels: Option<Labels>,
    /// The colours: of the series, of what rises, falls and stands in a
    /// waterfall, or of the parts on the first level.
    pub colors: Vec<Color>,
    /// The gap between columns in per cent.
    pub gap: Option<u16>,
    /// The points of a waterfall that are totals, counted from 0.
    pub totals: Vec<u32>,
    /// Those that are still names of categories, with their place in the
    /// description.
    pub(crate) named: Vec<(String, String)>,
    /// Whether the columns of a waterfall are joined by lines.
    pub connectors: bool,
    /// How many ranges a histogram has.
    pub bins: Option<u32>,
    /// How wide a range is.
    pub bin_width: Option<f64>,
    /// All values up to this fall into one range.
    pub underflow: Option<f64>,
    /// All values above this fall into one range.
    pub overflow: Option<f64>,
    /// How the quarters of a box plot are counted.
    pub quartiles: Quartiles,
    /// Whether the mean is marked.
    pub mean: bool,
    /// Whether a line joins the means.
    pub mean_line: bool,
    /// Whether the points inside are shown.
    pub inner_points: bool,
    /// Whether the points far outside are shown.
    pub outliers: bool,
    /// Where a treemap names the first level.
    pub headings: Headings,
}

/// Whether a kind is written in the newer form.
pub(crate) const fn is_newer(kind: ChartKind) -> bool {
    matches!(
        kind,
        ChartKind::Waterfall
            | ChartKind::Treemap
            | ChartKind::Sunburst
            | ChartKind::Histogram
            | ChartKind::Pareto
            | ChartKind::BoxPlot
            | ChartKind::Funnel
    )
}

const fn of_parts(kind: ChartKind) -> bool {
    matches!(kind, ChartKind::Treemap | ChartKind::Sunburst)
}

/// The text a cell of the plan shows.
pub(crate) fn shown(plan: &Plan, at: (usize, u32, u32)) -> String {
    let cell = plan.sheets[at.0].cells.get(&(at.1, at.2));
    cell.map_or(String::new(), |c| {
        display_text(&c.content, &plan.styles[c.style as usize], &plan.fmt)
    })
}

/// The place of the n-th point of a range of one row or column.
pub(crate) fn point(r: &ChartRange, n: u32) -> (usize, u32, u32) {
    if r.range.cols() > 1 && r.range.rows() == 1 {
        (r.sheet, r.range.r1, r.range.c1 + n)
    } else {
        (r.sheet, r.range.r1 + n, r.range.c1)
    }
}

/// Finds the totals of waterfalls that are given by the names of their
/// categories, and says which are not there.
pub(crate) fn find_totals(plan: &mut Plan) -> Vec<Problem> {
    let mut out = Vec::new();
    for si in 0..plan.sheets.len() {
        for i in 0..plan.sheets[si].new_charts.len() {
            let c = &mut plan.sheets[si].new_charts[i];
            let named = std::mem::take(&mut c.named);
            let Some(cats) = c.series.first().and_then(|s| s.categories) else {
                continue;
            };
            if named.is_empty() {
                continue;
            }
            let count = (cats.range.area() as u32).min(MAX_NAMED);
            let names: Vec<String> = (0..count).map(|n| shown(plan, point(&cats, n))).collect();
            let mut places: HashMap<String, Vec<u32>> = HashMap::new();
            for (i, n) in (0u32..).zip(&names) {
                places.entry(n.trim().to_lowercase()).or_default().push(i);
            }
            let (mut found, mut seen) = (Vec::new(), HashSet::new());
            for (name, path) in named {
                // Each name counts once.
                let key = name.trim().to_lowercase();
                if !seen.insert(key.clone()) {
                    continue;
                }
                let hits = places.remove(&key).unwrap_or_default();
                if hits.is_empty() {
                    let names: Vec<&str> = (names.iter().map(String::as_str))
                        .filter(|n| !n.is_empty())
                        .take(50)
                        .collect();
                    out.push(Problem {
                        path,
                        message: format!("the chart has no category called \"{name}\""),
                        hint: suggest(&name, &names).or_else(|| {
                            let names = ellipsis(&names.join(", "), 200);
                            Some(format!(
                                "the categories are {names}; a cell with a value of the chart, such as \"B7\", can be named as well"
                            ))
                        }),
                    });
                }
                found.extend(hits);
            }
            let c = &mut plan.sheets[si].new_charts[i];
            c.totals.extend(found);
            c.totals.sort_unstable();
            c.totals.dedup();
        }
    }
    out
}

/// Whether charts of a kind have an axis below and one at the side.
pub(super) fn axes(kind: ChartKind) -> (bool, bool) {
    use ChartKind as K;
    match kind {
        K::Pie | K::Doughnut => (false, false),
        K::Funnel => (!of_parts(kind), false),
        k => (!of_parts(k), !of_parts(k)),
    }
}

impl Builder<'_> {
    /// Warns of what a chart of the newer kinds does not know.
    fn idle_new_words(&mut self, c: &Chart, path: &str) {
        use ChartKind as K;
        let given = |a: &Axis| *a != Axis::default();
        let counted = matches!(c.kind, K::Waterfall | K::Histogram | K::Pareto | K::BoxPlot);
        self.idle(
            path,
            &[
                ("style", c.style.is_some()),
                ("hole", c.hole.is_some()),
                ("overlap", c.overlap.is_some()),
                ("smooth", c.smooth.is_some()),
                ("markers", c.markers.is_some()),
                ("y2_axis", given(&c.y2_axis)),
                ("gap", of_parts(c.kind) && c.gap.is_some()),
                ("x_axis", of_parts(c.kind) && given(&c.x_axis)),
                ("y_axis", !counted && given(&c.y_axis)),
            ],
            "a chart of this kind has no such thing",
            None,
        );
        let x = &c.x_axis;
        self.idle(
            &format!("{path}/x_axis"),
            &[
                ("min", x.min.is_some()),
                ("max", x.max.is_some()),
                ("step", x.step.is_some()),
                ("log", x.log),
                ("reverse", x.reverse),
            ],
            "this axis of a chart of this kind cannot be set so",
            None,
        );
        self.idle(
            &format!("{path}/y_axis"),
            &[("log", c.y_axis.log), ("reverse", c.y_axis.reverse)],
            "the axes of charts of this kind are neither logarithmic nor turned",
            None,
        );
        for (i, s) in c.series.iter().enumerate() {
            self.idle(
                &format!("{path}/series/{i}"),
                &[
                    ("type", s.kind.is_some_and(|k| k != c.kind)),
                    ("axis", s.axis == AxisSide::Secondary),
                    ("line_width", s.line_width.is_some()),
                    ("smooth", s.smooth.is_some()),
                    ("markers", s.markers.is_some()),
                    ("trendline", s.trendline.is_some()),
                    ("sizes", s.sizes.is_some()),
                ],
                "the series of a chart of this kind has no such thing",
                None,
            );
        }
    }

    /// Says where words for the newer kinds stand at a chart of another.
    pub(super) fn new_words_elsewhere(&mut self, c: &Chart, path: &str) {
        use ChartKind as K;
        let binned = matches!(c.kind, K::Histogram | K::Pareto);
        let boxes = c.kind == K::BoxPlot;
        for (word, given, fits, kind) in [
            (
                "totals",
                !c.totals.0.is_empty(),
                c.kind == K::Waterfall,
                "waterfall",
            ),
            (
                "connectors",
                c.connectors.is_some(),
                c.kind == K::Waterfall,
                "waterfall",
            ),
            ("bins", c.bins.is_some(), binned, "histogram"),
            ("bin_width", c.bin_width.is_some(), binned, "histogram"),
            ("underflow", c.underflow.is_some(), binned, "histogram"),
            ("overflow", c.overflow.is_some(), binned, "histogram"),
            ("quartiles", c.quartiles.is_some(), boxes, "box-plot"),
            ("mean", c.mean.is_some(), boxes, "box-plot"),
            ("mean_line", c.mean_line.is_some(), boxes, "box-plot"),
            ("inner_points", c.inner_points.is_some(), boxes, "box-plot"),
            ("outliers", c.outliers.is_some(), boxes, "box-plot"),
            (
                "headings",
                c.headings.is_some(),
                c.kind == K::Treemap,
                "treemap",
            ),
        ] {
            if given && !fits {
                self.err(
                    &format!("{path}/{word}"),
                    format!("\"{word}\" is for a chart of the type \"{kind}\""),
                    None,
                );
            }
        }
    }

    /// A block of cells for a chart: the last columns are values, the first
    /// ones what they belong to, and the first row holds names.
    fn new_block(
        &mut self,
        c: &Chart,
        data: &str,
        si: usize,
        path: &str,
    ) -> Option<Vec<PlanSeries>> {
        let block = self.area(data, si, path, true)?;
        let r = block.range;
        let alone = matches!(c.kind, ChartKind::Histogram | ChartKind::Pareto) && r.cols() == 1;
        if r.rows() < 2 || r.cols() < 2 && !alone {
            self.err(path, format!("\"{data}\" has {} rows and {} columns; the data of a chart has the categories in its first column and a name per series in its first row", r.rows(), r.cols()), None);
            return None;
        }
        let part = |r1, c1, r2, c2| ChartRange {
            sheet: block.sheet,
            range: Range { r1, c1, r2, c2 },
        };
        let first = match c.kind {
            _ if alone => r.c1,
            // All columns but the last one are levels.
            ChartKind::Treemap | ChartKind::Sunburst => r.c2,
            _ => r.c1 + 1,
        };
        let mut out = Vec::new();
        for col in first..=r.c2 {
            out.push(PlanSeries {
                name: Some(SeriesName::Cell(part(r.r1, col, r.r1, col))),
                values: part(r.r1 + 1, col, r.r2, col),
                categories: (!alone).then(|| part(r.r1 + 1, r.c1, r.r2, first - 1)),
                sizes: None,
                kind: None,
                secondary: false,
                color: None,
                line_width: None,
                smooth: None,
                markers: None,
                labels: None,
                trendline: None,
            });
        }
        Some(out)
    }

    fn new_series(&mut self, c: &Chart, s: &Series, si: usize, path: &str) -> Option<PlanSeries> {
        let values = self.line(&s.values, si, &format!("{path}/values"));
        let cats = match &s.categories {
            Some(t) if of_parts(c.kind) => self.area(t, si, &format!("{path}/categories"), false),
            Some(t) => self.line(t, si, &format!("{path}/categories")),
            None => None,
        };
        let name = match &s.name {
            None => None,
            Some(n) if n.trim_start().starts_with('=') => {
                let a = self.line(n, si, &format!("{path}/name"));
                a.map(|a| {
                    SeriesName::Cell(ChartRange {
                        sheet: a.sheet,
                        range: Range::cell(a.range.first()),
                    })
                })
            }
            Some(n) => self.clean(n, &format!("{path}/name")).map(SeriesName::Text),
        };
        let values = values?;
        if s.categories.is_some() && cats.is_none() {
            return None;
        }
        if let Some(cats) = cats {
            let lying = values.range.cols() > 1;
            let (points, count) = if lying && of_parts(c.kind) {
                (u64::from(cats.range.cols()), u64::from(values.range.cols()))
            } else if of_parts(c.kind) {
                (u64::from(cats.range.rows()), u64::from(values.range.rows()))
            } else {
                (cats.range.area(), values.range.area())
            };
            if points != count {
                self.err(
                    path,
                    format!("the series has {count} values but {points} categories"),
                    None,
                );
                return None;
            }
        }
        Some(PlanSeries {
            name,
            values,
            categories: cats,
            sizes: None,
            kind: None,
            secondary: false,
            color: s.color,
            line_width: None,
            smooth: None,
            markers: None,
            labels: None,
            trendline: None,
        })
    }

    pub(super) fn new_chart(
        &mut self,
        si: usize,
        c: &Chart,
        path: &str,
        at: CellRef,
    ) -> Option<PlanNewChart> {
        use ChartKind as K;
        let before = self.cx.count();
        self.idle_new_words(c, path);
        let series = match &c.data {
            Some(data) => self.new_block(c, data, si, &format!("{path}/data"))?,
            None => {
                let all = c.series.iter().enumerate();
                let all: Vec<_> = all
                    .filter_map(|(i, s)| self.new_series(c, s, si, &format!("{path}/series/{i}")))
                    .collect();
                if c.series.is_empty() {
                    self.err(
                        path,
                        "a chart needs \"series\" or \"data\"",
                        Some("give the cells to draw, such as \"data\": \"A1:C13\"".into()),
                    );
                }
                all
            }
        };
        if series.len() > self.limits.series {
            self.err(
                path,
                format!("a chart has up to {} series", self.limits.series),
                None,
            );
            return None;
        }
        if series.len() > 1 && c.kind != K::BoxPlot {
            let hint = match c.kind {
                K::Histogram => "to compare some, take a \"box-plot\" or a chart for each",
                _ => "take a chart for each",
            };
            self.err(
                path,
                format!(
                    "a chart of the type \"{}\" shows one series",
                    c.kind.as_str()
                ),
                Some(hint.into()),
            );
        }
        let first = series.first()?;
        match (c.kind, first.categories) {
            (K::Treemap | K::Sunburst, None) => self.err(
                path,
                "the parts need their names under \"categories\", one column for each level",
                None,
            ),
            (K::Treemap | K::Sunburst, Some(r)) => {
                let lying = first.values.range.cols() > 1;
                let levels = if lying { r.range.rows() } else { r.range.cols() };
                if levels > MAX_LEVELS {
                    self.err(
                        path,
                        format!("the parts have up to {MAX_LEVELS} levels; here are {levels}"),
                        None,
                    );
                }
            }
            (K::Histogram, Some(_)) => self.err(
                path,
                "a histogram counts how often values occur and has no categories",
                Some("name only the column of the values, with its header: \"data\": \"B1:B40\"; for the sum of each category take a \"pareto\" or a \"column\" chart".into()),
            ),
            (K::Pareto, Some(_)) => {
                let binned = c.bins.is_some()
                    || c.bin_width.is_some()
                    || c.underflow.is_some()
                    || c.overflow.is_some();
                if binned {
                    self.err(
                        path,
                        "a pareto chart has ranges or categories, not both",
                        Some("leave out the categories, or \"bins\" and the like".into()),
                    );
                }
            }
            _ => {}
        }
        if c.bins.is_some() && c.bin_width.is_some() {
            self.err(
                path,
                "a histogram takes the number of its ranges from \"bins\" or their width from \"bin_width\", not both",
                None,
            );
        }
        if c.bins.is_some_and(|b| !(1..=MAX_BINS).contains(&b)) {
            self.err(
                &format!("{path}/bins"),
                format!("a histogram has 1 to {MAX_BINS} ranges"),
                None,
            );
        }
        if c.bin_width.is_some_and(|w| w <= 0.0) {
            self.err(
                &format!("{path}/bin_width"),
                "the width of a range is above zero",
                None,
            );
        }
        if let (Some(lo), Some(hi)) = (c.underflow, c.overflow) {
            if lo >= hi {
                self.err(path, "\"underflow\" lies below \"overflow\"", None);
            }
        }
        if c.gap.is_some_and(|g| g > 500) {
            self.err(
                &format!("{path}/gap"),
                "the gap is from 0 to 500 per cent",
                None,
            );
        }
        // Cells first; what names no value of the chart is a category.
        let (mut totals, mut named) = (Vec::new(), Vec::new());
        if c.totals.0.len() > MAX_NAMED as usize {
            self.err(
                &format!("{path}/totals"),
                format!("a waterfall has up to {MAX_NAMED} totals"),
                None,
            );
            return None;
        }
        for (i, t) in c.totals.0.iter().enumerate() {
            let tp = format!("{path}/totals/{i}");
            let cell = t.trim().strip_prefix('=').unwrap_or(t.trim());
            let r = &first.values;
            let hit = CellRef::parse(cell).filter(|a| r.sheet == si && r.range.contains(*a));
            match hit {
                Some(a) => totals.push((a.row - r.range.r1) + (a.col - r.range.c1)),
                None if first.categories.is_some() => named.push((t.clone(), tp)),
                None => self.err(
                    &tp,
                    format!("\"{t}\" is not a cell with a value of the chart"),
                    None,
                ),
            }
        }
        totals.sort_unstable();
        totals.dedup();
        let title = match &c.title {
            Some(t) => self
                .clean(t, &format!("{path}/title"))
                .filter(|t| !t.is_empty()),
            None => None,
        };
        let alt = self.alt(c.alt.as_ref(), &format!("{path}/alt"));
        let (x, y) = axes(c.kind);
        let mut x_axis = self.check_axis(&c.x_axis, x, &format!("{path}/x_axis"));
        let mut y_axis = self.check_axis(&c.y_axis, y, &format!("{path}/y_axis"));
        // A label of the only series may stand at the series.
        let (own, lp) = match (&c.labels, c.series.first().and_then(|s| s.labels.as_ref())) {
            (None, Some(l)) => (Some(l), format!("{path}/series/0/labels")),
            (l, _) => (l.as_ref(), format!("{path}/labels")),
        };
        let mut labels = match own {
            // Parts are known by their names, and so is nothing else.
            None if of_parts(c.kind) => Some(Labels {
                category: true,
                ..Labels::default()
            }),
            own => self.check_labels(own, c.kind, Stacking::None, &lp),
        };
        // What the cells show is what Excel takes by itself.
        let cells = self.sheets[first.values.sheet]
            .cells
            .get(&(first.values.range.r1, first.values.range.c1))
            .filter(|_| !matches!(c.kind, K::Histogram | K::Pareto))
            .and_then(|cell| self.styles[cell.style as usize].format.clone());
        let formats = [
            (&mut x_axis.format, format!("{path}/x_axis/format")),
            (&mut y_axis.format, format!("{path}/y_axis/format")),
        ];
        let own = labels
            .as_mut()
            .map(|l| (&mut l.format, format!("{lp}/format")));
        let mut signs = Vec::new();
        for (f, at) in formats.into_iter().chain(own) {
            if *f == cells {
                *f = None;
            } else if f.as_ref().is_some_and(|f| f.contains(['.', ','])) {
                signs.push(at);
            }
        }
        for at in signs {
            let lang = self.fmt.locale.lang;
            self.warn(
                &at,
                format!("Excel reads points and commas in the formats of these charts as they are typed in its own language; this one is written for \"{lang}\" and looks wrong in others"),
                Some("leave the format out and the numbers look as in their cells, in every language".into()),
            );
        }
        let legend = match c.legend {
            Some(Legend(p)) => p,
            None if c.kind == K::Waterfall => LegendPosition::Top,
            None if series.len() > 1 => LegendPosition::Top,
            None => LegendPosition::None,
        };
        if self.cx.count() > before {
            return None;
        }
        let german = self.fmt.locale.lang.starts_with("de");
        let text = if german {
            "Dieses Diagramm zeigen Excel 2016 und neuere Versionen."
        } else {
            "Excel 2016 and newer versions show this chart."
        };
        Some(PlanNewChart {
            kind: c.kind,
            body: PlanTextBox {
                at,
                width: c.width.round() as u32,
                height: c.height.round() as u32,
                text: text.into(),
                font: None,
                size: None,
                bold: false,
                italic: false,
                underline: false,
                color: None,
                fill: None,
                line: None,
                line_width: None,
                align: None,
                valign: None,
                alt,
            },
            title,
            series,
            x_axis,
            y_axis,
            legend,
            labels,
            colors: c.colors.clone(),
            gap: c.gap,
            totals,
            named,
            connectors: c.connectors.unwrap_or(true),
            bins: c.bins,
            bin_width: c.bin_width,
            underflow: c.underflow,
            overflow: c.overflow,
            quartiles: c.quartiles.unwrap_or_default(),
            mean: c.mean.unwrap_or(true),
            mean_line: c.mean_line.unwrap_or(false),
            inner_points: c.inner_points.unwrap_or(false),
            outliers: c.outliers.unwrap_or(true),
            headings: c.headings.unwrap_or_default(),
        })
    }
}
