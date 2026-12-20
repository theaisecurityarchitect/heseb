//! Lines and planes through points: `LINEST`, `TREND` and their relatives.

use std::sync::Arc;

use super::{FuncDef, func_a};
use crate::formula::ast::ErrKind;
use crate::formula::engine::{R, Stop};
use crate::formula::eval::{Cx, finite};
use crate::formula::value::{Array, Value};

/// How the points are given.
struct Points {
    y: Vec<f64>,
    /// The columns of x, one for each variable.
    x: Vec<Vec<f64>>,
    /// Whether each variable stands in a column (and not in a row).
    by_columns: bool,
    /// The shape of y.
    shape: (usize, usize),
}

fn numbers(cx: &Cx, v: &Value) -> R<(Vec<f64>, usize, usize)> {
    let a = cx.array(v)?;
    cx.eng.tick(a.data.len() as u64 / 4 + 1)?;
    let mut out = Vec::with_capacity(a.data.len());
    for v in &a.data {
        match v {
            Value::Num(n) => out.push(*n),
            Value::Err(e) => return Err((*e).into()),
            _ => return Err(ErrKind::Value.into()),
        }
    }
    Ok((out, a.rows, a.cols))
}

const fn left_out(v: Option<&Value>) -> bool {
    matches!(v, None | Some(Value::Empty))
}

/// The variables of x as columns.
fn variables(v: &[f64], rows: usize, cols: usize, by_columns: bool) -> Vec<Vec<f64>> {
    if by_columns {
        (0..cols)
            .map(|c| (0..rows).map(|r| v[r * cols + c]).collect())
            .collect()
    } else {
        (0..rows)
            .map(|r| v[r * cols..(r + 1) * cols].to_vec())
            .collect()
    }
}

fn points(cx: &Cx, a: &[Value], logarithms: bool) -> R<Points> {
    let (mut y, rows, cols) = numbers(cx, &a[0])?;
    if logarithms {
        for v in &mut y {
            if *v <= 0.0 {
                return Err(ErrKind::Num.into());
            }
            *v = v.ln();
        }
    }
    let n = y.len();
    let (x, by_columns) = if left_out(a.get(1)) {
        (vec![(1..=n).map(|i| i as f64).collect()], rows > 1)
    } else {
        // A single thing that is no number is no list of them.
        if let Value::Empty | Value::Text(_) | Value::Bool(_) = match &a[1] {
            Value::Array(_) => Value::Num(0.0),
            Value::Ref(r) if r.range.area() > 1 => Value::Num(0.0),
            v => cx.first(v)?,
        } {
            return Err(ErrKind::Ref.into());
        }
        let (v, xr, xc) = numbers(cx, &a[1])?;
        if (xr, xc) == (rows, cols) {
            // One variable, whatever the shape.
            (vec![v], rows > 1)
        } else if cols == 1 && xr == rows {
            (variables(&v, xr, xc, true), true)
        } else if rows == 1 && xc == cols {
            (variables(&v, xr, xc, false), false)
        } else {
            return Err(ErrKind::Ref.into());
        }
    };
    if x.len() > 64 {
        return Err(Stop::Unknown(
            "Heseb fits up to 64 variables at once".into(),
        ));
    }
    cx.eng.tick((n * x.len() * x.len()) as u64 / 4 + 1)?;
    Ok(Points {
        y,
        x,
        by_columns,
        shape: (rows, cols),
    })
}

struct Fit {
    /// The factor of each variable.
    factors: Vec<f64>,
    constant: f64,
    /// The means of the variables and of the points, through which it goes.
    through: (Vec<f64>, f64),
    /// For each variable and last for the constant: the variance of the
    /// estimate, as a multiple of that of the points.
    spread: Vec<f64>,
    /// The sum of squares that is left over.
    rest: f64,
    /// The sum of squares that the fit explains.
    explained: f64,
    freedom: f64,
}

/// Least squares by Householder reflections, on variables taken around
/// their means, so that large numbers far from 0 lose no digits.
fn fit(p: &Points, with_constant: bool) -> R<Fit> {
    let (n, k) = (p.y.len(), p.x.len());
    let mean = |v: &[f64]| {
        if with_constant {
            // Once more around the first mean, for numbers close together
            // and far from 0.
            let m = v.iter().sum::<f64>() / n as f64;
            m + v.iter().map(|v| v - m).sum::<f64>() / n as f64
        } else {
            0.0
        }
    };
    let y_mean = mean(&p.y);
    let x_means: Vec<f64> = p.x.iter().map(|c| mean(c)).collect();
    let mut y: Vec<f64> = p.y.iter().map(|v| v - y_mean).collect();
    let total: f64 = y.iter().map(|v| v * v).sum();
    let mut x: Vec<Vec<f64>> =
        p.x.iter()
            .zip(&x_means)
            .map(|(c, m)| c.iter().map(|v| v - m).collect())
            .collect();
    let used = k + usize::from(with_constant);
    if n < used {
        return Err(Stop::Unknown(
            "there are fewer points than factors to find".into(),
        ));
    }
    let mut diagonal = vec![0.0; k];
    let mut flat = false;
    let size = |v: &[f64]| v.iter().map(|v| v * v).sum::<f64>().sqrt();
    // What rounding leaves of a variable that never changes is nothing.
    let spreads: Vec<f64> =
        p.x.iter()
            .zip(&x)
            .map(|(raw, c)| {
                if with_constant && raw.iter().all(|v| *v == raw[0]) {
                    0.0
                } else {
                    size(c)
                }
            })
            .collect();
    for c in 0..k {
        let norm = if c < n { size(&x[c][c..]) } else { 0.0 };
        // One variable alone depends on no other.
        let least = if k == 1 { 0.0 } else { spreads[c] * 1e-12 };
        if spreads[c] == 0.0 || norm <= least {
            if k > 1 {
                return Err(Stop::Unknown(
                    "the variables depend on each other, so that the factors are not certain"
                        .into(),
                ));
            }
            flat = true;
            break;
        }
        let alpha = if x[c][c] > 0.0 { -norm } else { norm };
        let mut v = x[c][c..].to_vec();
        v[0] -= alpha;
        let vv: f64 = v.iter().map(|v| v * v).sum();
        let reflect = |t: &mut [f64]| {
            let s = 2.0 * v.iter().zip(&*t).map(|(a, b)| a * b).sum::<f64>() / vv;
            for (t, v) in t.iter_mut().zip(&v) {
                *t -= s * v;
            }
        };
        for other in &mut x[c + 1..] {
            reflect(&mut other[c..]);
        }
        reflect(&mut y[c..]);
        diagonal[c] = alpha;
    }
    if flat {
        // One variable that never changes explains nothing.
        return Ok(Fit {
            factors: vec![0.0],
            constant: y_mean,
            through: (x_means, y_mean),
            spread: vec![0.0, 1.0 / n as f64],
            rest: total,
            explained: 0.0,
            freedom: (n - usize::from(with_constant)) as f64,
        });
    }
    // The triangle, solved from its last line upwards.
    let solve = |mut b: Vec<f64>| {
        for r in (0..k).rev() {
            for c in r + 1..k {
                b[r] -= x[c][r] * b[c];
            }
            b[r] /= diagonal[r];
        }
        b
    };
    let mut factors = solve(y[..k].to_vec());
    if let ([x], [factor]) = (&p.x[..], &mut factors[..]) {
        // The short way for one variable loses nothing in between: the
        // points of a line through whole numbers give a whole number.
        let off = x.iter().map(|x| x - x_means[0]);
        let squares: f64 = off.clone().map(|x| x * x).sum();
        let products: f64 = off.zip(&p.y).map(|(x, y)| x * (y - y_mean)).sum();
        *factor = products / squares;
    }
    // The inverse of the triangle, column by column, gives the spreads.
    let mut spread = vec![0.0; k + 1];
    let mut at_means = 0.0;
    for c in 0..k {
        let mut unit = vec![0.0; k];
        unit[c] = 1.0;
        let col = solve(unit);
        for (s, v) in spread.iter_mut().zip(&col) {
            *s += v * v;
        }
        let m: f64 = col.iter().zip(&x_means).map(|(a, b)| a * b).sum();
        at_means += m * m;
    }
    if with_constant {
        spread[k] = 1.0 / n as f64 + at_means;
    }
    let rest: f64 = y[k..].iter().map(|v| v * v).sum();
    let constant = y_mean
        - factors
            .iter()
            .zip(&x_means)
            .map(|(f, m)| f * m)
            .sum::<f64>();
    Ok(Fit {
        factors,
        constant,
        through: (x_means, y_mean),
        spread,
        // What rounding leaves of a fit without a rest is none.
        rest: if rest <= total * 1e-28 { 0.0 } else { rest },
        explained: y[..k].iter().map(|v| v * v).sum(),
        freedom: (n - used) as f64,
    })
}

fn flag(cx: &Cx, v: Option<&Value>, default: bool) -> R<bool> {
    match v {
        Some(Value::Empty) | None => Ok(default),
        Some(v) => cx.boolean(v),
    }
}

/// `LINEST` and `LOGEST`.
fn estimate(cx: &mut Cx, a: &[Value], logarithms: bool) -> R<Value> {
    let with_constant = flag(cx, a.get(2), true)?;
    let stats = flag(cx, a.get(3), false)?;
    let p = points(cx, a, logarithms)?;
    let f = fit(&p, with_constant)?;
    let k = f.factors.len();
    let out = |n: f64| if logarithms { n.exp() } else { n };
    let num = |n: f64| match finite(n) {
        Ok(n) => Value::Num(n),
        Err(e) => Value::Err(e),
    };
    let mut data: Vec<Value> = f.factors.iter().rev().map(|m| num(out(*m))).collect();
    data.push(num(out(f.constant)));
    if !stats {
        return Ok(Array {
            rows: 1,
            cols: k + 1,
            data,
            more: 0,
        }
        .into_value());
    }
    let variance = if f.freedom > 0.0 {
        f.rest / f.freedom
    } else {
        0.0
    };
    data.extend(
        f.spread[..k]
            .iter()
            .rev()
            .map(|s| num((s * variance).sqrt())),
    );
    data.push(if with_constant {
        num((f.spread[k] * variance).sqrt())
    } else {
        Value::Err(ErrKind::NA)
    });
    if f.rest == 0.0 && f.explained > 0.0 && f.freedom > 0.0 {
        // Excel divides by what rounding has left, whatever that is.
        return Err(super::open_question(
            "for the errors of points that lie on a line exactly",
        ));
    }
    let whole = f.explained + f.rest;
    let pairs = [
        (
            num(if whole == 0.0 {
                1.0
            } else {
                f.explained / whole
            }),
            num(variance.sqrt()),
        ),
        (
            num(f.explained / k as f64 / variance),
            Value::Num(f.freedom),
        ),
        (num(f.explained), num(f.rest)),
    ];
    for (l, r) in pairs {
        data.push(l);
        data.push(r);
        data.extend(std::iter::repeat_n(Value::Err(ErrKind::NA), k - 1));
    }
    Ok(Array {
        rows: 5,
        cols: k + 1,
        data,
        more: 0,
    }
    .into_value())
}

/// `TREND` and `GROWTH`.
fn predict(cx: &mut Cx, a: &[Value], logarithms: bool) -> R<Value> {
    let with_constant = flag(cx, a.get(3), true)?;
    let p = points(cx, a, logarithms)?;
    let f = fit(&p, with_constant)?;
    let k = f.factors.len();
    let (x, rows, cols) = if left_out(a.get(2)) {
        (p.x.clone(), p.shape.0, p.shape.1)
    } else {
        let (v, r, c) = numbers(cx, &a[2])?;
        if k == 1 {
            (vec![v], r, c)
        } else if p.by_columns && c == k {
            (variables(&v, r, c, true), r, 1)
        } else if !p.by_columns && r == k {
            (variables(&v, r, c, false), 1, c)
        } else {
            return Err(ErrKind::Ref.into());
        }
    };
    let n = rows * cols;
    cx.eng.tick((n * k) as u64 / 4 + 1)?;
    let data = (0..n)
        .map(|i| {
            let y = f.through.1
                + f.factors
                    .iter()
                    .zip(x.iter().zip(&f.through.0))
                    .map(|(m, (c, mean))| m * (c[i] - mean))
                    .sum::<f64>();
            match finite(if logarithms { y.exp() } else { y }) {
                Ok(n) => Value::Num(n),
                Err(e) => Value::Err(e),
            }
        })
        .collect();
    Ok(Value::Array(Arc::new(Array::new(rows, cols, data))))
}

pub const FUNCS: &[FuncDef] = &[
    func_a("LINEST", 1, 4, 0b1100, |cx, a| estimate(cx, a, false)),
    func_a("LOGEST", 1, 4, 0b1100, |cx, a| estimate(cx, a, true)),
    func_a("TREND", 1, 4, 0b1000, |cx, a| predict(cx, a, false)),
    func_a("GROWTH", 1, 4, 0b1000, |cx, a| predict(cx, a, true)),
];
