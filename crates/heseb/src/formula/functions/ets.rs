//! Forecasts by exponential smoothing: `FORECAST.ETS` and its relatives.
//!
//! Excel smooths a level, a trend and a season (additive errors, additive
//! trend, additive season). What it starts from, which weights it tries and
//! how it picks among them is not written down anywhere; what stands here was
//! found by comparing with the answers of Excel itself, to all their digits.
//! Where the comparison left a case open, the answer is left to Excel.

use super::stat::phi_inv;
use super::{FuncDef, func, open_question};
use crate::date::{days_in_month, first_sure_day, last_day, serial_from_ymd, ymd_from_serial};
use crate::formula::ast::ErrKind;
use crate::formula::engine::{R, Stop};
use crate::formula::eval::{Cx, finite};
use crate::formula::value::Value;

/// The most points of a series. The search for a season compares every point
/// with every other.
const MOST: usize = 10_000;
/// The longest season Excel takes.
const LONGEST: usize = 8_760;
/// Gaps no further apart than this, measured by the shortest, are nearly the
/// same: 60 and 62 days are, 59 and 61 are not.
const NEARLY: f64 = 0.0335;
/// The weight of the season where there is none.
const NO_SEASON: f64 = f64::EPSILON;

/// The weights of level and trend that are tried without a season.
#[rustfmt::skip]
const PLAIN: [(f64, f64); 25] = [
    (0.002, 0.001), (0.1, 0.001), (0.126, 0.001), (0.25, 0.001), (0.5, 0.001),
    (0.75, 0.001), (0.9, 0.001), (0.1, 0.099), (0.25, 0.249), (0.5, 0.499),
    (0.75, 0.749), (0.9, 0.899), (0.126, 0.125), (0.998, 0.099),
    (0.998, 0.249), (0.998, 0.499), (0.998, 0.749), (0.998, 0.899),
    (0.166667, 0.0833333), (0.333333, 0.166667), (0.5, 0.25),
    (0.666667, 0.5), (0.666667, 0.166667), (0.833333, 0.0833333),
    (0.833333, 0.75),
];

/// The weights of level, trend and season that are tried with a season.
#[rustfmt::skip]
const SEASONAL: [(f64, f64, f64); 39] = [
    (0.002, 0.001, 0.125), (0.002, 0.001, 0.25), (0.002, 0.001, 0.5),
    (0.002, 0.001, 0.75), (0.1, 0.001, 0.899), (0.1, 0.099, 0.899),
    (0.126, 0.001, 0.001), (0.126, 0.125, 0.001),
    (0.166667, 0.0833333, 0.0833333), (0.166667, 0.0833333, 0.75),
    (0.25, 0.001, 0.749), (0.25, 0.249, 0.749), (0.251, 0.001, 0.001),
    (0.251, 0.001, 0.25), (0.251, 0.25, 0.001), (0.251, 0.25, 0.25),
    (0.333333, 0.166667, 0.166667), (0.333333, 0.166667, 0.5),
    (0.5, 0.001, 0.499), (0.5, 0.25, 0.001), (0.5, 0.25, 0.25),
    (0.5, 0.499, 0.499), (0.501, 0.001, 0.001), (0.501, 0.5, 0.001),
    (0.666667, 0.166667, 0.166667), (0.666667, 0.5, 0.166667),
    (0.75, 0.001, 0.249), (0.75, 0.749, 0.249), (0.751, 0.001, 0.001),
    (0.751, 0.75, 0.001), (0.833333, 0.0833333, 0.0833333),
    (0.833333, 0.75, 0.0833333), (0.9, 0.001, 0.099), (0.9, 0.899, 0.099),
    (0.998, 0.099, 0.001), (0.998, 0.249, 0.001), (0.998, 0.499, 0.001),
    (0.998, 0.749, 0.001), (0.998, 0.899, 0.001),
];

/// How the points of a timeline follow each other.
enum Pace {
    /// By a number.
    Even {
        step: f64,
        /// Whether every gap is the step to the last digit.
        exact: bool,
    },
    /// By months, on the same day of each.
    Months(i64),
}

/// Values at even distances.
struct Series {
    y: Vec<f64>,
    last: f64,
    pace: Pace,
    /// The length of a step as `FORECAST.ETS.STAT` shows it, when known.
    shown: Option<f64>,
}

fn missing(v: Option<&Value>) -> bool {
    matches!(v, None | Some(Value::Empty))
}

/// A whole number that chooses something, or an error.
fn choice(cx: &Cx, v: Option<&Value>, default: usize, range: (usize, usize)) -> R<usize> {
    let Some(v) = v.filter(|v| !missing(Some(v))) else {
        return Ok(default);
    };
    let n = cx.num(v)?;
    if n.fract() != 0.0 || n < range.0 as f64 || n > range.1 as f64 {
        return Err(ErrKind::Num.into());
    }
    Ok(n as usize)
}

/// Several values at one time, made one.
fn together(v: &mut [f64], how: usize) -> f64 {
    let n = v.len();
    match how {
        2 | 3 => n as f64,
        4 => v.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        5 => {
            v.sort_by(f64::total_cmp);
            if n % 2 == 1 {
                v[n / 2]
            } else {
                f64::midpoint(v[n / 2 - 1], v[n / 2])
            }
        }
        6 => v.iter().copied().fold(f64::INFINITY, f64::min),
        7 => v.iter().sum(),
        _ => v.iter().sum::<f64>() / n as f64,
    }
}

/// The step Excel takes from the gaps between the times, in order.
///
/// Where the gaps are nearly the same it is the longest, if more than half of
/// them are that long, and otherwise the shortest. Where they are not, it is
/// what stands most often, and the shorter of two that stand as often.
fn usual(gaps: &[f64]) -> f64 {
    let (least, most) = (gaps[0], gaps[gaps.len() - 1]);
    if most - least <= NEARLY * least {
        let long = gaps.iter().rev().take_while(|g| **g == most).count();
        return if long * 2 > gaps.len() { most } else { least };
    }
    let mut best = (0, least);
    for run in gaps.chunk_by(|a, b| a == b) {
        if run.len() > best.0 {
            best = (run.len(), run[0]);
        }
    }
    best.1
}

/// What stands most often among numbers in order, if nothing else stands as
/// often. Numbers that differ by rounding count as the same.
fn most_often(v: &[f64]) -> Option<f64> {
    let (mut best, mut count, mut tie) = (v[0], 0, false);
    let mut i = 0;
    while i < v.len() {
        let mut j = i;
        while j < v.len() && v[j] - v[i] <= 1e-3 * v[i] {
            j += 1;
        }
        if j - i > count {
            (best, count, tie) = (v[i], j - i, false);
        } else if j - i == count {
            tie = true;
        }
        i = j;
    }
    (!tie).then_some(best)
}

/// The day a number of months after another, the way `DATE` counts: the 31st
/// of a month that has none is the first of the next.
fn months_after(serial: f64, months: i64) -> Option<f64> {
    let (y, m, d) = ymd_from_serial(serial)?;
    let total = y * 12 + i64::from(m) - 1 + months;
    let first = serial_from_ymd(total.div_euclid(12), total.rem_euclid(12) as u32 + 1, 1)?;
    Some(first + f64::from(d) - 1.0).filter(|n| (first_sure_day()..=last_day()).contains(n))
}

/// The months of dates that all fall on the same day of their month, or on
/// its last where the month is too short.
fn months_of(t: &[f64]) -> Option<Vec<i64>> {
    if t[0] < first_sure_day() || t.iter().any(|t| t.fract() != 0.0 || *t > last_day()) {
        return None;
    }
    let days: Vec<(i64, u32, u32)> = t
        .iter()
        .map(|t| ymd_from_serial(*t))
        .collect::<Option<_>>()?;
    let day = days.iter().map(|d| d.2).max()?;
    if days.iter().any(|d| d.2 != day.min(days_in_month(d.0, d.1))) {
        return None;
    }
    let out: Vec<i64> = days.iter().map(|d| d.0 * 12 + i64::from(d.1)).collect();
    out.windows(2).all(|w| w[0] < w[1]).then_some(out)
}

/// Whether months follow each other at one distance.
fn evenly(m: &[i64]) -> bool {
    m.windows(2).all(|w| w[1] - w[0] == m[1] - m[0])
}

/// The months between the times and how many of them make a step, where Excel
/// counts by the calendar: by one, three or six months or by years.
fn calendar(t: &[f64], months: Option<&[i64]>, gaps: &[f64]) -> R<Option<(Vec<i64>, i64)>> {
    let (step, last) = (usual(gaps), t[t.len() - 1]);
    let same = gaps[0] == gaps[gaps.len() - 1];
    if let Some(m) = months {
        let mut g: Vec<f64> = m.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
        g.sort_by(f64::total_cmp);
        let each = most_often(&g).ok_or_else(|| {
            open_question("for a forecast whose times do not follow at even steps")
        })? as i64;
        let counts = matches!(each, 1 | 3 | 6) || each % 12 == 0;
        // Four weeks are weeks, and one gap alone can be too short.
        let short = step == 28.0 || (same && (step == 29.0 || step == 181.0));
        if counts && !short {
            return Ok(Some((m.to_vec(), each)));
        }
    }
    // A few steps about as long as one, three or six months count as these.
    let (each, few) = match step as i64 {
        _ if step.fract() != 0.0 => (0, 0),
        30 | 31 => (1, 4),
        91 | 92 => (3, 4),
        90 => (3, 3),
        182..=184 => (6, 3),
        _ => (0, 0),
    };
    if same && t.len() <= few && t[0] >= 0.0 {
        if last < first_sure_day() {
            return Err(open_question("for a forecast from days before March 1900"));
        }
        let m = (0..t.len() as i64).map(|i| i * each).collect();
        return Ok(Some((m, each)));
    }
    if !same || step.fract() != 0.0 || step < 360.0 || t[0] < 0.0 || last < first_sure_day() {
        return Ok(None);
    }
    let years = (step / 365.25).round();
    let more = step - years * 365.0;
    if (0.0..=(years / 4.0).ceil()).contains(&more) {
        let each = years as i64 * 12;
        let m = (0..t.len() as i64).map(|i| i * each).collect();
        return Ok(Some((m, each)));
    }
    if (-9.0..=years / 4.0 + 9.0).contains(&more) {
        // Some of these Excel takes for years too.
        return Err(open_question("for a forecast whose steps are nearly years"));
    }
    Ok(None)
}

/// Reads values and their times and puts them at even distances.
fn series(cx: &Cx, values: &Value, times: &Value, completion: usize, how: usize) -> R<Series> {
    if matches!(values, Value::Empty) || matches!(times, Value::Empty) {
        return Err(ErrKind::Value.into());
    }
    let (values, times) = (cx.array(values)?, cx.array(times)?);
    if values.data.len() != times.data.len() {
        return Err(ErrKind::NA.into());
    }
    cx.eng.tick(values.data.len() as u64 + 1)?;
    let mut points = Vec::new();
    for (v, t) in values.data.iter().zip(&times.data) {
        match (v, t) {
            (Value::Err(e), _) | (_, Value::Err(e)) => return Err((*e).into()),
            (Value::Num(v), Value::Num(t)) => points.push((*t, *v)),
            _ => {}
        }
    }
    match points.len() {
        0 | 1 => return Err(ErrKind::Div0.into()),
        n if n > MOST => return Err(too_long()),
        n => cx.eng.tick(n as u64 * 8)?,
    }
    points.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut t, mut y) = (Vec::new(), Vec::new());
    for same in points.chunk_by(|a, b| a.0 == b.0) {
        let mut v: Vec<f64> = same.iter().map(|p| p.1).collect();
        t.push(same[0].0);
        // The count is also what one value alone becomes.
        y.push(together(&mut v, how));
    }
    let n = t.len();
    if n == 1 {
        return Err(ErrKind::Num.into());
    }
    let mut gaps: Vec<f64> = t.windows(2).map(|w| w[1] - w[0]).collect();
    gaps.sort_by(f64::total_cmp);
    let uneven = || open_question("for a forecast whose times do not follow at even steps");
    let same = gaps[0] == gaps[n - 2];
    let months = months_of(&t);
    // Where each point stands, counted in steps.
    let (places, pace, shown): (Vec<f64>, Pace, Option<f64>) =
        if let Some((m, each)) = calendar(&t, months.as_deref(), &gaps)? {
            let places: Vec<f64> = m.iter().map(|x| (x - m[0]) as f64 / each as f64).collect();
            let full = places[n - 1] as usize == n - 1;
            (places, Pace::Months(each), full.then(|| usual(&gaps)))
        } else if let Some(m) = months.filter(|m| evenly(m)) {
            // Other numbers of months are only so many days.
            let step = usual(&gaps);
            (
                (0..m.len()).map(|i| i as f64).collect(),
                Pace::Even { step, exact: true },
                Some(step),
            )
        } else {
            let step = most_often(&gaps).ok_or_else(uneven)?;
            // Decimal times are never quite even.
            let exact = gaps[n - 2] - gaps[0] <= 1e-9 * gaps[0];
            // Over all steps, the roundings of single ones even out.
            let last = t[n - 1] - t[0];
            let count = (last / step).round();
            if !(1.0..=1e9).contains(&count) {
                return Err(uneven());
            }
            let even = if same { step } else { last / count };
            (
                t.iter().map(|x| (x - t[0]) / even).collect(),
                Pace::Even { step: even, exact },
                same.then_some(step),
            )
        };
    if places.iter().any(|p| (p - p.round()).abs() > 1e-3) {
        return Err(uneven());
    }
    let length = places[n - 1].round() + 1.0;
    // Up to three in ten may be missing.
    if (length - n as f64) * 10.0 > length * 3.0 {
        return Err(ErrKind::Num.into());
    }
    let mut filled = vec![0.0; length as usize];
    for (i, p) in places.iter().enumerate() {
        let at = p.round() as usize;
        filled[at] = y[i];
        if i > 0 && completion == 1 {
            let before = places[i - 1].round() as usize;
            for (j, gap) in filled[before..at].iter_mut().enumerate().skip(1) {
                let part = j as f64 / (at - before) as f64;
                *gap = y[i - 1] + (y[i] - y[i - 1]) * part;
            }
        }
    }
    Ok(Series {
        y: filled,
        last: t[n - 1],
        pace,
        shown,
    })
}

fn too_long() -> Stop {
    Stop::Unknown(format!(
        "Heseb makes forecasts from up to {MOST} points at once"
    ))
}

impl Series {
    /// How many steps after the last point a time is.
    fn ahead(&self, target: f64) -> R<f64> {
        let h = self.steps_to(target)?;
        // Parts of a step before the first point still count as that point.
        if h <= -(self.y.len() as f64) || h >= 1e9 {
            return Err(ErrKind::Num.into());
        }
        Ok(h)
    }

    fn steps_to(&self, target: f64) -> R<f64> {
        match self.pace {
            Pace::Even { step, exact } => {
                let h = (target - self.last) / step;
                // A thousandth of a step does not count.
                if (h - h.round()).abs() <= 1e-3 {
                    Ok(h.round())
                } else if exact {
                    Ok(h)
                } else {
                    Err(open_question(
                        "for a time between steps that are not all the same",
                    ))
                }
            }
            Pace::Months(step) => {
                if target > last_day() {
                    return Err(open_question("for a forecast so far away"));
                }
                let at = |i: i64| {
                    months_after(self.last, i * step)
                        .ok_or_else(|| open_question("for a forecast so far away"))
                };
                let side = if target >= self.last { 1 } else { -1 };
                let mut i = ((target - self.last) / (step as f64 * 31.0)).trunc() as i64;
                // The estimate is never too far, and close.
                while side as f64 * (target - at(i + side)?) >= 0.0 {
                    i += side;
                }
                let (from, to) = (at(i)?, at(i + side)?);
                Ok(i as f64 + side as f64 * (target - from) / (to - from))
            }
        }
    }
}

/// The slope of the line through values at even distances.
fn slope(y: &[f64]) -> f64 {
    let n = y.len() as f64;
    let middle = (n - 1.0) / 2.0;
    let mean = y.iter().sum::<f64>() / n;
    let up: f64 = y
        .iter()
        .enumerate()
        .map(|(i, v)| (i as f64 - middle) * (v - mean))
        .sum();
    up / (n * (n * n - 1.0) / 12.0)
}

/// How many of the last values are kept back to judge the weights.
fn held_back(n: usize, season: usize) -> usize {
    if n < 11 {
        0
    } else {
        (2 * season).max(10).min(2 * n / 5).max(n.div_ceil(5))
    }
}

/// What the smoothing knows at one time.
#[derive(Clone)]
struct State {
    level: f64,
    trend: f64,
    /// The season; a single 0 without one.
    season: Vec<f64>,
}

type Weights = (f64, f64, f64);

impl State {
    fn step(&mut self, i: usize, v: f64, w: Weights) -> f64 {
        let at = i % self.season.len();
        let e = v - self.level - self.trend - self.season[at];
        self.level += self.trend + w.0 * e;
        self.trend += w.1 * e;
        if self.season.len() > 1 {
            self.season[at] += w.2 * e;
        }
        e
    }

    /// The squares of what the weights miss, with the last values foretold
    /// from before all of them.
    fn misses(&self, y: &[f64], held: usize, w: Weights) -> f64 {
        let mut s = self.clone();
        let known = y.len() - held;
        let mut sum = 0.0;
        for (i, v) in y[..known].iter().enumerate() {
            let e = s.step(i, *v, w);
            sum += e * e;
        }
        for (j, v) in y[known..].iter().enumerate() {
            let e =
                v - (s.level + (j + 1) as f64 * s.trend + s.season[(known + j) % s.season.len()]);
            sum += e * e;
        }
        sum
    }
}

/// Where the smoothing starts, and the values the weights are chosen on.
fn start(y: &[f64], season: usize) -> (State, Vec<f64>) {
    let n = y.len();
    let mut z = y.to_vec();
    if season == 0 {
        if n < 7 {
            let s = slope(y);
            z.extend((n..7).map(|i| y[i % 2] + (i - i % 2) as f64 * s));
        }
        let trend = slope(&z);
        let state = State {
            level: y[0] - trend,
            trend,
            season: vec![0.0],
        };
        return (state, z);
    }
    let m = season;
    let need = (7 * m).div_ceil(2);
    if n < need {
        let each = (0..m)
            .map(|j| {
                let v: Vec<f64> = y.iter().skip(j).step_by(m).copied().collect();
                if v.len() > 1 {
                    slope(&v) / m as f64
                } else {
                    0.0
                }
            })
            .sum::<f64>()
            / m as f64;
        z.extend((n..need).map(|i| y[i % m] + (i - i % m) as f64 * each));
    }
    let len = z.len();
    // Each value against the mean of the two seasons around it.
    let before = m as i64 / 2 - 1;
    let last = (len as i64 - 2 * m as i64 + before).min(before + 3 * m as i64);
    let mut sums = vec![(0.0, 0usize); m];
    for i in before + 1..=last {
        let from = (i - before - 1) as usize;
        let mean = z[from..from + 2 * m].iter().sum::<f64>() / (2 * m) as f64;
        let s = &mut sums[(i - 1) as usize % m];
        s.0 += z[(i - 1) as usize] - mean;
        s.1 += 1;
    }
    let season: Vec<f64> = sums.iter().map(|(s, n)| s / (*n).max(1) as f64).collect();
    let flat: Vec<f64> = z
        .iter()
        .enumerate()
        .map(|(i, v)| v - season[i % m])
        .collect();
    let trend = slope(&flat);
    let state = State {
        level: y[0] - trend - season[0],
        trend,
        season,
    };
    (state, z)
}

struct Model {
    weights: Weights,
    /// Whether the weights are certain: a series that every set of weights
    /// meets exactly leaves them open.
    certain: bool,
    end: State,
    n: usize,
    /// The mean of the squares of all misses.
    variance: f64,
    /// `MASE`, `SMAPE`, `MAE` and `RMSE` as `FORECAST.ETS.STAT` shows them.
    misses: [f64; 4],
}

fn model(cx: &Cx, y: &[f64], season: usize) -> R<Model> {
    let n = y.len();
    if y.iter().any(|v| v.abs() > 1e100) {
        return Err(open_question("for a forecast from numbers so large"));
    }
    // A season needs more than one time around.
    let season = if season >= 2 && 7 * n >= 10 * (season + 1) {
        season
    } else {
        0
    };
    cx.eng.tick(((n + 4 * season) * 12) as u64)?;
    let (start, z) = start(y, season);
    let held = held_back(z.len(), season);
    let tries: Vec<Weights> = if season == 0 {
        PLAIN.iter().map(|w| (w.0, w.1, NO_SEASON)).collect()
    } else {
        SEASONAL.to_vec()
    };
    let (mut best, mut least, mut next) = (tries[0], f64::INFINITY, f64::INFINITY);
    for w in tries {
        let s = start.misses(&z, held, w);
        if s < least {
            (best, next, least) = (w, least, s);
        } else if s < next {
            next = s;
        }
    }
    let size: f64 = {
        let mean = z.iter().sum::<f64>() / z.len() as f64;
        z.iter()
            .map(|v| (v - mean) * (v - mean) + v * v * 1e-6)
            .sum()
    };
    let met = least <= size * 1e-20;
    if !met && next - least <= least * 1e-9 {
        return Err(open_question(
            "for a forecast where two sets of weights fit as well as each other",
        ));
    }
    // Along the way.
    let mut end = start.clone();
    let mut errors = Vec::with_capacity(n);
    let mut trends = Vec::with_capacity(n + 1);
    trends.push(end.trend);
    for (i, v) in y.iter().enumerate() {
        errors.push(end.step(i, *v, best));
        trends.push(end.trend);
    }
    // A trend that swings more than it leads is not believed.
    let (half, count) = if n > 10 { (n / 2, n / 2) } else { (0, n) };
    let tail = trends.get(half + 2..).unwrap_or_default();
    let mut weights = best;
    if count > 1 && !met {
        let sum: f64 = tail.iter().sum();
        let squares: f64 = tail.iter().map(|t| t * t).sum();
        let less = (count - 1) as f64;
        let spread = (squares - sum * sum / less) / less;
        let mean = (sum / count as f64).powi(2);
        if (spread - mean).abs() <= 1e-9 * mean.max(squares) {
            return Err(open_question(
                "for a forecast whose trend is as unsteady as it is strong",
            ));
        }
        if spread > mean {
            end.level = y[n - 1] - end.season[(n - 1) % end.season.len()];
            end.trend = start.trend;
            weights.1 = 0.001;
        }
    }
    let held = match held_back(n, season) {
        0 => n,
        h => h,
    };
    let (e, w) = (&errors[n - held..], &y[n - held..]);
    let known = if held < n { &y[..n - held] } else { y };
    let k = held as f64;
    let mae = e.iter().map(|e| e.abs()).sum::<f64>() / k;
    let naive = known.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f64>()
        / (known.len() - 1).max(1) as f64;
    let part = |(e, v): (&f64, &f64)| {
        if *e == 0.0 {
            0.0
        } else {
            2.0 * e.abs() / (v.abs() + (v - e).abs())
        }
    };
    Ok(Model {
        weights,
        certain: !met,
        end,
        n,
        variance: errors.iter().map(|e| e * e).sum::<f64>() / n as f64,
        misses: [
            if mae == 0.0 { 0.0 } else { mae / naive },
            e.iter().zip(w).map(part).sum::<f64>() / k,
            mae,
            (e.iter().map(|e| e * e).sum::<f64>() / k).sqrt(),
        ],
    })
}

impl Model {
    /// The value a number of steps after the last point.
    fn at(&self, h: f64) -> f64 {
        let whole = h.trunc();
        let m = self.end.season.len() as i64;
        let value = |i: f64| {
            let phase = (self.n as i64 - 1 + i as i64).rem_euclid(m) as usize;
            self.end.level + i * self.end.trend + self.end.season[phase]
        };
        let v = value(whole);
        if h == whole {
            v
        } else {
            v + (h - whole) * (value(whole + 1.0) - v)
        }
    }

    /// How uncertain the value is, as a multiple of the variance.
    fn spread(&self, cx: &Cx, h: f64) -> R<f64> {
        if h > 1e7 {
            return Err(open_question("for a forecast so far away"));
        }
        cx.eng.tick(h as u64 / 4 + 1)?;
        let m = self.end.season.len();
        let (a, b, c) = self.weights;
        let (mut before, mut now) = (0.0, 1.0);
        let whole = h.floor() as usize;
        for j in 1..=whole {
            before = now;
            let season = if m > 1 && j % m == 0 { c } else { 0.0 };
            now += (a + b * j as f64 + season).powi(2);
        }
        // `now` is the spread one step further than `whole`.
        Ok(if whole == 0 {
            now * h
        } else {
            before + (now - before) * h.fract()
        })
    }
}

/// The length of the season Excel finds in a series, 0 for none.
///
/// Excel looks for a peak of the spectrum and, from eleven points on, also
/// at how the series repeats itself. How the two are weighed against each
/// other is known only in part: the cases here are those where Excel's answer
/// was always the same one, over many thousands of series.
fn detect(cx: &Cx, y: &[f64]) -> R<usize> {
    let n = y.len();
    if n < 5 {
        return Ok(0);
    }
    cx.eng.tick((n as u64 * n as u64) / 4 + 1)?;
    let rise = slope(y);
    let mean = y.iter().sum::<f64>() / n as f64;
    let middle = (n as f64 - 1.0) / 2.0;
    let rest: Vec<f64> = y
        .iter()
        .enumerate()
        .map(|(i, v)| v - mean - rise * (i as f64 - middle))
        .collect();
    let left: f64 = rest.iter().map(|v| v * v).sum();
    if left <= 1e-20 * y.iter().map(|v| v * v).sum::<f64>() {
        return Ok(0);
    }
    // The ends count less.
    let mut soft = rest.clone();
    let ends = n / 10;
    for i in 0..ends {
        let w = 0.5 * (1.0 - (std::f64::consts::PI * (2 * i + 1) as f64 / (2 * ends) as f64).cos());
        soft[i] *= w;
        soft[n - 1 - i] *= w;
    }
    let wave: Vec<(f64, f64)> = (0..n)
        .map(|i| (std::f64::consts::TAU * i as f64 / n as f64).sin_cos())
        .collect();
    let (mut top, mut second, mut turns) = (0.0, 0.0, 1);
    for k in 1..=n / 2 {
        let (mut s, mut c, mut at) = (0.0, 0.0, 0);
        for v in &soft {
            s += v * wave[at].0;
            c += v * wave[at].1;
            at += k;
            if at >= n {
                at -= n;
            }
        }
        let power = s * s + c * c;
        if power > top {
            (second, top, turns) = (top, power, k);
        } else if power > second {
            second = power;
        }
    }
    let open = || open_question("for the season of this series");
    let bar = (2.0 - 3.0 / n as f64) * second;
    if (top - bar).abs() <= 1e-9 * top {
        return Err(open());
    }
    let stands_out = top > bar;
    // A half is rounded down.
    let period = (2 * n - turns).div_ceil(2 * turns);
    let longest = 2 * n / 5;
    let found = if stands_out && period <= longest {
        period
    } else {
        0
    };
    if n <= 10 {
        return Ok(found);
    }
    // How much the series is like itself so many steps earlier.
    let reach = (n / 2 + 2).min(n - 2);
    let mut like = vec![0.0; reach + 2];
    for (lag, l) in like.iter_mut().enumerate().skip(1) {
        let sum: f64 = rest[lag..].iter().zip(&rest).map(|(a, b)| a * b).sum();
        *l = sum / left * n as f64 / (n - lag) as f64;
    }
    let peak = (4..=reach).fold(4, |b, j| if like[j] > like[b] { j } else { b });
    if (like[peak] - 0.45).abs() <= 1e-9 {
        return Err(open());
    }
    if like[peak] < 0.45 {
        // It never repeats itself, and the spectrum decides alone.
        return if period > longest {
            Ok(0)
        } else if period <= 5 {
            Ok(found)
        } else {
            Err(open())
        };
    }
    if found == 0 {
        return Err(open());
    }
    if found == peak {
        return Ok(found);
    }
    if found <= 5 {
        return if like[found] >= 0.7 && like[found] >= 0.85 * like[peak] {
            Ok(found)
        } else {
            Err(open())
        };
    }
    // The spectrum is coarse for long seasons; the repetition is sharp.
    let exact = n as f64 / turns as f64;
    let around = ((exact * exact / n as f64 + 0.5).floor() as usize).max(1);
    let (from, to) = (
        (found - around.min(found)).max(4),
        (found + around).min(longest),
    );
    let best = (from..=to).fold(from, |b, j| if like[j] > like[b] { j } else { b });
    let sharp = best < longest
        && like[best] > like[best - 1] + 0.02
        && like[best] > like[best + 1] + 0.02
        && like[best] >= 0.6
        && like[best] >= 0.85 * like[peak];
    if sharp && (best == found || turns >= 4) {
        Ok(best)
    } else {
        Err(open())
    }
}

/// The season an argument names: one to find by itself, none, or a length.
fn season(cx: &Cx, v: Option<&Value>, y: &[f64]) -> R<usize> {
    if !missing(v) {
        let n = cx.num(v.unwrap_or(&Value::Empty))?;
        if n > LONGEST as f64 {
            return Err(open_question("for a season longer than a year of hours"));
        }
    }
    match choice(cx, v, 1, (0, LONGEST))? {
        1 => detect(cx, y),
        n => Ok(n),
    }
}

/// The values at even distances, from the arguments from `at` on.
fn read(cx: &Cx, a: &[Value], values: usize, at: usize) -> R<Series> {
    let completion = choice(cx, a.get(at), 1, (0, 1))?;
    let how = choice(cx, a.get(at + 1), 1, (1, 7))?;
    series(cx, &a[values], &a[values + 1], completion, how)
}

fn ets(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let target = cx.num(&a[0])?;
    let s = read(cx, a, 1, 4)?;
    let h = s.ahead(target)?;
    let season = season(cx, a.get(3), &s.y)?;
    Ok(Value::Num(finite(model(cx, &s.y, season)?.at(h))?))
}

fn interval(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let target = cx.num(&a[0])?;
    let sure = if missing(a.get(3)) {
        0.95
    } else {
        cx.num(&a[3])?
    };
    if !(0.0..1.0).contains(&sure) {
        return Err(ErrKind::Num.into());
    }
    let s = read(cx, a, 1, 5)?;
    let h = s.ahead(target)?;
    if h <= 0.0 {
        return Err(ErrKind::Num.into());
    }
    let season = season(cx, a.get(4), &s.y)?;
    let m = model(cx, &s.y, season)?;
    if !m.certain && m.variance != 0.0 {
        return Err(open_question("for a series without any deviation"));
    }
    let wide = (m.variance * m.spread(cx, h)?).sqrt();
    let out = if sure == 0.0 || wide == 0.0 {
        0.0
    } else {
        phi_inv(f64::midpoint(1.0, sure))? * wide
    };
    Ok(Value::Num(finite(out)?))
}

fn seasonality(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let s = read(cx, a, 0, 2)?;
    Ok(Value::Num(detect(cx, &s.y)? as f64))
}

fn statistic(cx: &mut Cx, a: &[Value]) -> R<Value> {
    if missing(a.get(2)) {
        return Err(ErrKind::Num.into());
    }
    let which = choice(cx, a.get(2), 0, (1, 8))?;
    let s = read(cx, a, 0, 4)?;
    if which == 8 {
        // The season is not needed, but its errors count.
        choice(cx, a.get(3), 1, (0, LONGEST))?;
        return s
            .shown
            .map(Value::Num)
            .ok_or_else(|| open_question("for the length of steps that are not all the same"));
    }
    let season = season(cx, a.get(3), &s.y)?;
    let m = model(cx, &s.y, season)?;
    if !m.certain && (which <= 3 || m.variance != 0.0) {
        return Err(open_question("for a series without any deviation"));
    }
    let out = match which {
        1 => m.weights.0,
        2 => m.weights.1,
        3 => m.weights.2,
        n => m.misses[n - 4],
    };
    Ok(Value::Num(finite(out)?))
}

/// The functions here.
pub const FUNCS: &[FuncDef] = &[
    func("FORECAST.ETS", 3, 6, 0b11_1001, ets),
    func("FORECAST.ETS.CONFINT", 3, 7, 0b111_1001, interval),
    func("FORECAST.ETS.SEASONALITY", 2, 4, 0b1100, seasonality),
    func("FORECAST.ETS.STAT", 3, 6, 0b11_1100, statistic),
];
