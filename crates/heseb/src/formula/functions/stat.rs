//! Counting, averages, spread, ranks and simple regression.

use super::math::{aligned, matching};
use super::{ALL, FuncDef, MANY, NONE, func, func_a};
use crate::formula::ast::ErrKind;
use crate::formula::engine::R;
use crate::formula::eval::{Cx, finite, to_num};
use crate::formula::value::{Array, Value, num_cmp};

fn ok(n: f64) -> R<Value> {
    Ok(Value::Num(finite(n)?))
}

fn mean(v: &[f64]) -> f64 {
    v.iter().sum::<f64>() / v.len() as f64
}

fn devsq(v: &[f64]) -> f64 {
    let m = mean(v);
    v.iter().map(|x| (x - m) * (x - m)).sum()
}

fn variance(v: &[f64], sample: bool) -> Result<f64, ErrKind> {
    let n = v.len();
    if n == 0 || (sample && n < 2) {
        return Err(ErrKind::Div0);
    }
    Ok(devsq(v) / if sample { n - 1 } else { n } as f64)
}

fn sorted(mut v: Vec<f64>) -> Vec<f64> {
    v.sort_by(f64::total_cmp);
    v
}

/// The value at a share `p` of the way through sorted numbers, counting the
/// ends in.
fn percentile_inc(v: &[f64], p: f64) -> Result<f64, ErrKind> {
    if v.is_empty() || !(0.0..=1.0).contains(&p) {
        return Err(ErrKind::Num);
    }
    let pos = p * (v.len() - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = (lo + 1).min(v.len() - 1);
    Ok(v[lo] + (v[hi] - v[lo]) * (pos - lo as f64))
}

fn percentile_exc(v: &[f64], p: f64) -> Result<f64, ErrKind> {
    let n = v.len() as f64;
    if v.is_empty() || p <= 0.0 || p >= 1.0 {
        return Err(ErrKind::Num);
    }
    let pos = p * (n + 1.0);
    if pos < 1.0 || pos > n {
        return Err(ErrKind::Num);
    }
    let lo = pos.floor() as usize;
    if lo >= v.len() {
        return Ok(v[v.len() - 1]);
    }
    Ok(v[lo - 1] + (v[lo] - v[lo - 1]) * (pos - lo as f64))
}

/// The pairs of numbers at the same places of two arguments.
fn pairs(cx: &Cx, a: &Value, b: &Value) -> R<(Vec<f64>, Vec<f64>)> {
    let (grids, _) = aligned(cx, &[a, b]).map_err(|e| match e {
        crate::formula::engine::Stop::Err(ErrKind::Value) => ErrKind::NA.into(),
        other => other,
    })?;
    let (mut xs, mut ys) = (Vec::new(), Vec::new());
    for (x, y) in grids[0].data.iter().zip(&grids[1].data) {
        match (x, y) {
            (Value::Err(e), _) | (_, Value::Err(e)) => return Err((*e).into()),
            (Value::Num(x), Value::Num(y)) => {
                xs.push(*x);
                ys.push(*y);
            }
            _ => {}
        }
    }
    Ok((xs, ys))
}

fn covar(xs: &[f64], ys: &[f64]) -> f64 {
    let (mx, my) = (mean(xs), mean(ys));
    xs.iter().zip(ys).map(|(x, y)| (x - mx) * (y - my)).sum()
}

fn correl(xs: &[f64], ys: &[f64]) -> Result<f64, ErrKind> {
    if xs.len() < 2 {
        return Err(ErrKind::Div0);
    }
    let d = (devsq(xs) * devsq(ys)).sqrt();
    if d == 0.0 {
        return Err(ErrKind::Div0);
    }
    Ok(covar(xs, ys) / d)
}

/// The line through pairs of numbers: slope and intercept.
fn line(ys: &[f64], xs: &[f64]) -> Result<(f64, f64), ErrKind> {
    if xs.is_empty() {
        return Err(ErrKind::Div0);
    }
    let d = devsq(xs);
    if d == 0.0 {
        return Err(ErrKind::Div0);
    }
    let slope = covar(xs, ys) / d;
    Ok((slope, mean(ys) - slope * mean(xs)))
}

/// The standard normal distribution.
fn phi(x: f64) -> f64 {
    0.5 * erfc(-x / std::f64::consts::SQRT_2)
}

/// The complementary error function.
fn erfc(x: f64) -> f64 {
    let ax = x.abs();
    let r = if ax < 2.0 {
        // A series of positive terms, so nothing cancels:
        // erf(x) = 2/sqrt(pi) * exp(-x*x) * sum of 2^n x^(2n+1) / (1*3*...*(2n+1)).
        let mut term = ax;
        let mut sum = ax;
        let mut n = 0.0;
        while term > sum * 1e-17 && n < 200.0 {
            n += 1.0;
            term *= 2.0 * ax * ax / (2.0 * n + 1.0);
            sum += term;
        }
        1.0 - 2.0 / std::f64::consts::PI.sqrt() * (-ax * ax).exp() * sum
    } else {
        // A continued fraction, from the far end to the front:
        // erfc(x) = exp(-x*x)/sqrt(pi) / (x + (1/2)/(x + 1/(x + (3/2)/(x + ...)))).
        let mut f = ax;
        let mut k = 80.0;
        while k >= 1.0 {
            f = ax + (k / 2.0) / f;
            k -= 1.0;
        }
        (-ax * ax).exp() / std::f64::consts::PI.sqrt() / f
    };
    if x < 0.0 { 2.0 - r } else { r }
}

/// The inverse of the standard normal distribution.
fn phi_inv(p: f64) -> Result<f64, ErrKind> {
    if p <= 0.0 || p >= 1.0 {
        return Err(ErrKind::Num);
    }
    // Peter Acklam's approximation, then one step of Halley's method.
    const A: [f64; 6] = [
        -3.969683028665376e1,
        2.209460984245205e2,
        -2.759285104469687e2,
        1.383577518672690e2,
        -3.066479806614716e1,
        2.506628277459239e0,
    ];
    const B: [f64; 5] = [
        -5.447609879822406e1,
        1.615858368580409e2,
        -1.556989798598866e2,
        6.680131188771972e1,
        -1.328068155288572e1,
    ];
    const C: [f64; 6] = [
        -7.784894002430293e-3,
        -3.223964580411365e-1,
        -2.400758277161838e0,
        -2.549732539343734e0,
        4.374664141464968e0,
        2.938163982698783e0,
    ];
    const D: [f64; 4] = [
        7.784695709041462e-3,
        3.224671290700398e-1,
        2.445134137142996e0,
        3.754408661907416e0,
    ];
    let low = 0.02425;
    let x = if p < low {
        let q = (-2.0 * p.ln()).sqrt();
        (((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    } else if p <= 1.0 - low {
        let q = p - 0.5;
        let r = q * q;
        (((((A[0] * r + A[1]) * r + A[2]) * r + A[3]) * r + A[4]) * r + A[5]) * q
            / (((((B[0] * r + B[1]) * r + B[2]) * r + B[3]) * r + B[4]) * r + 1.0)
    } else {
        let q = (-2.0 * (1.0 - p).ln()).sqrt();
        -(((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    };
    let e = phi(x) - p;
    let u = e * (2.0 * std::f64::consts::PI).sqrt() * (x * x / 2.0).exp();
    Ok(x - u / (1.0 + x * u / 2.0))
}

fn count(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let mut n = 0u64;
    for arg in a {
        cx.each(arg, &mut |v, from_range| {
            match v {
                Value::Num(_) => n += 1,
                Value::Bool(_) if !from_range => n += 1,
                Value::Text(_) if !from_range && to_num(v).is_ok() => n += 1,
                _ => {}
            }
            Ok(())
        })?;
    }
    ok(n as f64)
}

fn counta(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let mut n = 0u64;
    for arg in a {
        cx.each(arg, &mut |v, _| {
            if !matches!(v, Value::Empty) {
                n += 1;
            }
            Ok(())
        })?;
    }
    ok(n as f64)
}

fn rank(cx: &mut Cx, a: &[Value], average: bool) -> R<Value> {
    let x = cx.num(&a[0])?;
    let nums = cx.numbers(&a[1..2])?;
    let ascending = match a.get(2) {
        Some(v) => cx.num(v)? != 0.0,
        None => false,
    };
    let mut better = 0usize;
    let mut same = 0usize;
    for n in &nums {
        match num_cmp(*n, x) {
            std::cmp::Ordering::Equal => same += 1,
            std::cmp::Ordering::Less if ascending => better += 1,
            std::cmp::Ordering::Greater if !ascending => better += 1,
            _ => {}
        }
    }
    if same == 0 {
        return Err(ErrKind::NA.into());
    }
    let r = better as f64 + 1.0;
    ok(if average {
        r + (same - 1) as f64 / 2.0
    } else {
        r
    })
}

fn nth(cx: &mut Cx, a: &[Value], largest: bool) -> R<Value> {
    let v = sorted(cx.numbers(&a[..1])?);
    let k = cx.num(&a[1])?.ceil();
    if k < 1.0 || k > v.len() as f64 {
        return Err(ErrKind::Num.into());
    }
    let k = k as usize;
    ok(if largest { v[v.len() - k] } else { v[k - 1] })
}

fn percent_rank(cx: &mut Cx, a: &[Value], inclusive: bool) -> R<Value> {
    let v = sorted(cx.numbers(&a[..1])?);
    let x = cx.num(&a[1])?;
    let sig = match a.get(2) {
        Some(s) => cx.int(s)?,
        None => 3,
    };
    if v.is_empty() || sig < 1 || x < v[0] || x > v[v.len() - 1] {
        return Err(ErrKind::NA.into());
    }
    let n = v.len() as f64;
    let rank_of = |i: usize| -> f64 {
        if inclusive {
            if n == 1.0 { 1.0 } else { i as f64 / (n - 1.0) }
        } else {
            (i as f64 + 1.0) / (n + 1.0)
        }
    };
    let below = v.iter().filter(|y| **y < x).count();
    let r = if v.contains(&x) {
        rank_of(below)
    } else {
        let (lo, hi) = (v[below - 1], v[below]);
        let (rl, rh) = (rank_of(below - 1), rank_of(below));
        rl + (rh - rl) * (x - lo) / (hi - lo)
    };
    let p = 10f64.powi(sig.min(15) as i32);
    ok((r * p).floor() / p)
}

fn quartile_p(cx: &Cx, v: &Value) -> R<f64> {
    let q = cx.num(v)?.trunc();
    if !(0.0..=4.0).contains(&q) {
        return Err(ErrKind::Num.into());
    }
    Ok(q / 4.0)
}

pub const FUNCS: &[FuncDef] = &[
    func("COUNT", 1, MANY, NONE, count),
    func("COUNTA", 1, MANY, NONE, counta),
    func("COUNTBLANK", 1, 1, NONE, |cx, a| {
        let Value::Ref(area) = &a[0] else {
            return Err(ErrKind::Value.into());
        };
        let mut filled = 0u64;
        cx.eng.visit(*area, &mut |_, _, v| {
            if !matches!(v, Value::Empty) && !matches!(v, Value::Text(t) if t.is_empty()) {
                filled += 1;
            }
            Ok(())
        })?;
        ok((area.range.area() - filled) as f64)
    }),
    func("COUNTIF", 2, 2, 0b10, |cx, a| {
        ok(matching(cx, None, a)?.1 as f64)
    }),
    func("COUNTIFS", 2, MANY, NONE, |cx, a| {
        ok(matching(cx, None, a)?.1 as f64)
    }),
    func("AVERAGE", 1, MANY, NONE, |cx, a| {
        let n = cx.numbers(a)?;
        if n.is_empty() {
            return Err(ErrKind::Div0.into());
        }
        ok(mean(&n))
    }),
    func("AVERAGEA", 1, MANY, NONE, |cx, a| {
        let n = cx.numbers_a(a)?;
        if n.is_empty() {
            return Err(ErrKind::Div0.into());
        }
        ok(mean(&n))
    }),
    func("AVERAGEIF", 2, 3, 0b010, |cx, a| {
        let values = match a.get(2) {
            Some(v) if !matches!(v, Value::Empty) => v.clone(),
            _ => a[0].clone(),
        };
        let (vals, _) = matching(cx, Some(&values), &a[..2])?;
        average_of(&vals)
    }),
    func("AVERAGEIFS", 3, MANY, NONE, |cx, a| {
        let (vals, _) = matching(cx, Some(&a[0]), &a[1..])?;
        average_of(&vals)
    }),
    func("MAXIFS", 3, MANY, NONE, |cx, a| {
        let (vals, _) = matching(cx, Some(&a[0]), &a[1..])?;
        extreme_of(&vals, true)
    }),
    func("MINIFS", 3, MANY, NONE, |cx, a| {
        let (vals, _) = matching(cx, Some(&a[0]), &a[1..])?;
        extreme_of(&vals, false)
    }),
    func("MAX", 1, MANY, NONE, |cx, a| {
        ok(cx.numbers(a)?.into_iter().reduce(f64::max).unwrap_or(0.0))
    }),
    func("MIN", 1, MANY, NONE, |cx, a| {
        ok(cx.numbers(a)?.into_iter().reduce(f64::min).unwrap_or(0.0))
    }),
    func("MAXA", 1, MANY, NONE, |cx, a| {
        ok(cx.numbers_a(a)?.into_iter().reduce(f64::max).unwrap_or(0.0))
    }),
    func("MINA", 1, MANY, NONE, |cx, a| {
        ok(cx.numbers_a(a)?.into_iter().reduce(f64::min).unwrap_or(0.0))
    }),
    func("MEDIAN", 1, MANY, NONE, |cx, a| {
        let v = sorted(cx.numbers(a)?);
        if v.is_empty() {
            return Err(ErrKind::Num.into());
        }
        let mid = v.len() / 2;
        ok(if v.len() % 2 == 1 {
            v[mid]
        } else {
            (v[mid - 1] + v[mid]) / 2.0
        })
    }),
    func("MODE", 1, MANY, NONE, mode),
    func("MODE.SNGL", 1, MANY, NONE, mode),
    func("STDEV", 1, MANY, NONE, |cx, a| {
        ok(variance(&cx.numbers(a)?, true)?.sqrt())
    }),
    func("STDEV.S", 1, MANY, NONE, |cx, a| {
        ok(variance(&cx.numbers(a)?, true)?.sqrt())
    }),
    func("STDEVA", 1, MANY, NONE, |cx, a| {
        ok(variance(&cx.numbers_a(a)?, true)?.sqrt())
    }),
    func("STDEVP", 1, MANY, NONE, |cx, a| {
        ok(variance(&cx.numbers(a)?, false)?.sqrt())
    }),
    func("STDEV.P", 1, MANY, NONE, |cx, a| {
        ok(variance(&cx.numbers(a)?, false)?.sqrt())
    }),
    func("STDEVPA", 1, MANY, NONE, |cx, a| {
        ok(variance(&cx.numbers_a(a)?, false)?.sqrt())
    }),
    func("VAR", 1, MANY, NONE, |cx, a| {
        ok(variance(&cx.numbers(a)?, true)?)
    }),
    func("VAR.S", 1, MANY, NONE, |cx, a| {
        ok(variance(&cx.numbers(a)?, true)?)
    }),
    func("VARA", 1, MANY, NONE, |cx, a| {
        ok(variance(&cx.numbers_a(a)?, true)?)
    }),
    func("VARP", 1, MANY, NONE, |cx, a| {
        ok(variance(&cx.numbers(a)?, false)?)
    }),
    func("VAR.P", 1, MANY, NONE, |cx, a| {
        ok(variance(&cx.numbers(a)?, false)?)
    }),
    func("VARPA", 1, MANY, NONE, |cx, a| {
        ok(variance(&cx.numbers_a(a)?, false)?)
    }),
    func("DEVSQ", 1, MANY, NONE, |cx, a| {
        let n = cx.numbers(a)?;
        if n.is_empty() {
            return Err(ErrKind::Num.into());
        }
        ok(devsq(&n))
    }),
    func("AVEDEV", 1, MANY, NONE, |cx, a| {
        let n = cx.numbers(a)?;
        if n.is_empty() {
            return Err(ErrKind::Num.into());
        }
        let m = mean(&n);
        ok(n.iter().map(|x| (x - m).abs()).sum::<f64>() / n.len() as f64)
    }),
    func("GEOMEAN", 1, MANY, NONE, |cx, a| {
        let n = cx.numbers(a)?;
        if n.is_empty() || n.iter().any(|x| *x <= 0.0) {
            return Err(ErrKind::Num.into());
        }
        ok((n.iter().map(|x| x.ln()).sum::<f64>() / n.len() as f64).exp())
    }),
    func("HARMEAN", 1, MANY, NONE, |cx, a| {
        let n = cx.numbers(a)?;
        if n.is_empty() || n.iter().any(|x| *x <= 0.0) {
            return Err(ErrKind::Num.into());
        }
        ok(n.len() as f64 / n.iter().map(|x| 1.0 / x).sum::<f64>())
    }),
    func("TRIMMEAN", 2, 2, 0b10, |cx, a| {
        let v = sorted(cx.numbers(&a[..1])?);
        let p = cx.num(&a[1])?;
        if v.is_empty() || !(0.0..1.0).contains(&p) {
            return Err(ErrKind::Num.into());
        }
        let cut = ((v.len() as f64 * p) / 2.0).floor() as usize;
        ok(mean(&v[cut..v.len() - cut]))
    }),
    func("LARGE", 2, 2, 0b10, |cx, a| nth(cx, a, true)),
    func("SMALL", 2, 2, 0b10, |cx, a| nth(cx, a, false)),
    func("RANK", 2, 3, 0b101, |cx, a| rank(cx, a, false)),
    func("RANK.EQ", 2, 3, 0b101, |cx, a| rank(cx, a, false)),
    func("RANK.AVG", 2, 3, 0b101, |cx, a| rank(cx, a, true)),
    func("PERCENTILE", 2, 2, 0b10, |cx, a| {
        ok(percentile_inc(
            &sorted(cx.numbers(&a[..1])?),
            cx.num(&a[1])?,
        )?)
    }),
    func("PERCENTILE.INC", 2, 2, 0b10, |cx, a| {
        ok(percentile_inc(
            &sorted(cx.numbers(&a[..1])?),
            cx.num(&a[1])?,
        )?)
    }),
    func("PERCENTILE.EXC", 2, 2, 0b10, |cx, a| {
        ok(percentile_exc(
            &sorted(cx.numbers(&a[..1])?),
            cx.num(&a[1])?,
        )?)
    }),
    func("QUARTILE", 2, 2, 0b10, |cx, a| {
        ok(percentile_inc(
            &sorted(cx.numbers(&a[..1])?),
            quartile_p(cx, &a[1])?,
        )?)
    }),
    func("QUARTILE.INC", 2, 2, 0b10, |cx, a| {
        ok(percentile_inc(
            &sorted(cx.numbers(&a[..1])?),
            quartile_p(cx, &a[1])?,
        )?)
    }),
    func("QUARTILE.EXC", 2, 2, 0b10, |cx, a| {
        ok(percentile_exc(
            &sorted(cx.numbers(&a[..1])?),
            quartile_p(cx, &a[1])?,
        )?)
    }),
    func("PERCENTRANK", 2, 3, 0b110, |cx, a| {
        percent_rank(cx, a, true)
    }),
    func("PERCENTRANK.INC", 2, 3, 0b110, |cx, a| {
        percent_rank(cx, a, true)
    }),
    func("PERCENTRANK.EXC", 2, 3, 0b110, |cx, a| {
        percent_rank(cx, a, false)
    }),
    func("CORREL", 2, 2, NONE, |cx, a| {
        let (xs, ys) = pairs(cx, &a[0], &a[1])?;
        ok(correl(&xs, &ys)?)
    }),
    func("PEARSON", 2, 2, NONE, |cx, a| {
        let (xs, ys) = pairs(cx, &a[0], &a[1])?;
        ok(correl(&xs, &ys)?)
    }),
    func("RSQ", 2, 2, NONE, |cx, a| {
        let (xs, ys) = pairs(cx, &a[0], &a[1])?;
        let r = correl(&xs, &ys)?;
        ok(r * r)
    }),
    func("COVAR", 2, 2, NONE, |cx, a| covariance(cx, a, false)),
    func("COVARIANCE.P", 2, 2, NONE, |cx, a| covariance(cx, a, false)),
    func("COVARIANCE.S", 2, 2, NONE, |cx, a| covariance(cx, a, true)),
    func("SLOPE", 2, 2, NONE, |cx, a| {
        let (ys, xs) = pairs(cx, &a[0], &a[1])?;
        ok(line(&ys, &xs)?.0)
    }),
    func("INTERCEPT", 2, 2, NONE, |cx, a| {
        let (ys, xs) = pairs(cx, &a[0], &a[1])?;
        ok(line(&ys, &xs)?.1)
    }),
    func("STEYX", 2, 2, NONE, |cx, a| {
        let (ys, xs) = pairs(cx, &a[0], &a[1])?;
        if xs.len() < 3 {
            return Err(ErrKind::Div0.into());
        }
        let (slope, icpt) = line(&ys, &xs)?;
        let sse: f64 = xs
            .iter()
            .zip(&ys)
            .map(|(x, y)| (y - (icpt + slope * x)).powi(2))
            .sum();
        ok((sse / (xs.len() - 2) as f64).sqrt())
    }),
    func("FORECAST", 3, 3, 0b001, forecast),
    func("FORECAST.LINEAR", 3, 3, 0b001, forecast),
    func("STANDARDIZE", 3, 3, ALL, |cx, a| {
        let (x, m, s) = (cx.num(&a[0])?, cx.num(&a[1])?, cx.num(&a[2])?);
        if s <= 0.0 {
            return Err(ErrKind::Num.into());
        }
        ok((x - m) / s)
    }),
    func("FISHER", 1, 1, ALL, |cx, a| {
        let x = cx.num(&a[0])?;
        if x.abs() >= 1.0 {
            return Err(ErrKind::Num.into());
        }
        ok(x.atanh())
    }),
    func("FISHERINV", 1, 1, ALL, |cx, a| ok(cx.num(&a[0])?.tanh())),
    func("SKEW", 1, MANY, NONE, |cx, a| {
        let v = cx.numbers(a)?;
        let n = v.len() as f64;
        if v.len() < 3 {
            return Err(ErrKind::Div0.into());
        }
        let s = variance(&v, true)?.sqrt();
        if s == 0.0 {
            return Err(ErrKind::Div0.into());
        }
        let m = mean(&v);
        ok(n / ((n - 1.0) * (n - 2.0)) * v.iter().map(|x| ((x - m) / s).powi(3)).sum::<f64>())
    }),
    func("KURT", 1, MANY, NONE, |cx, a| {
        let v = cx.numbers(a)?;
        let n = v.len() as f64;
        if v.len() < 4 {
            return Err(ErrKind::Div0.into());
        }
        let s = variance(&v, true)?.sqrt();
        if s == 0.0 {
            return Err(ErrKind::Div0.into());
        }
        let m = mean(&v);
        let sum4: f64 = v.iter().map(|x| ((x - m) / s).powi(4)).sum();
        ok(n * (n + 1.0) / ((n - 1.0) * (n - 2.0) * (n - 3.0)) * sum4
            - 3.0 * (n - 1.0) * (n - 1.0) / ((n - 2.0) * (n - 3.0)))
    }),
    func("NORM.S.DIST", 2, 2, ALL, |cx, a| {
        let z = cx.num(&a[0])?;
        ok(if cx.boolean(&a[1])? {
            phi(z)
        } else {
            (-z * z / 2.0).exp() / (2.0 * std::f64::consts::PI).sqrt()
        })
    }),
    func("NORMSDIST", 1, 1, ALL, |cx, a| ok(phi(cx.num(&a[0])?))),
    func("NORM.DIST", 4, 4, ALL, norm_dist),
    func("NORMDIST", 4, 4, ALL, norm_dist),
    func("NORM.S.INV", 1, 1, ALL, |cx, a| {
        ok(phi_inv(cx.num(&a[0])?)?)
    }),
    func("NORMSINV", 1, 1, ALL, |cx, a| ok(phi_inv(cx.num(&a[0])?)?)),
    func("NORM.INV", 3, 3, ALL, norm_inv),
    func("NORMINV", 3, 3, ALL, norm_inv),
    func("CONFIDENCE", 3, 3, ALL, confidence),
    func("CONFIDENCE.NORM", 3, 3, ALL, confidence),
    func("PHI", 1, 1, ALL, |cx, a| {
        let z = cx.num(&a[0])?;
        ok((-z * z / 2.0).exp() / (2.0 * std::f64::consts::PI).sqrt())
    }),
    func("POISSON.DIST", 3, 3, ALL, poisson),
    func("POISSON", 3, 3, ALL, poisson),
    func("EXPON.DIST", 3, 3, ALL, expon),
    func("EXPONDIST", 3, 3, ALL, expon),
    func("BINOM.DIST", 4, 4, ALL, binom),
    func("BINOMDIST", 4, 4, ALL, binom),
    func("PERMUTATIONA", 2, 2, ALL, |cx, a| {
        let (n, k) = (cx.num(&a[0])?.trunc(), cx.num(&a[1])?.trunc());
        if n < 0.0 || k < 0.0 {
            return Err(ErrKind::Num.into());
        }
        ok(n.powf(k))
    }),
    func_a("FREQUENCY", 2, 2, NONE, |cx, a| {
        let data = cx.numbers(&a[..1])?;
        let bins = sorted(cx.numbers(&a[1..2])?);
        let mut counts = vec![0.0; bins.len() + 1];
        for x in data {
            let i = bins.partition_point(|b| *b < x);
            counts[i] += 1.0;
        }
        Ok(Array::column(counts.into_iter().map(Value::Num).collect()).into_value())
    }),
    func_a("MODE.MULT", 1, MANY, NONE, |cx, a| {
        let v = sorted(cx.numbers(a)?);
        let mut best = 1;
        let mut runs: Vec<(f64, usize)> = Vec::new();
        for x in v {
            match runs.last_mut() {
                Some((y, n)) if *y == x => *n += 1,
                _ => runs.push((x, 1)),
            }
            best = best.max(runs.last().map_or(1, |r| r.1));
        }
        if best < 2 {
            return Err(ErrKind::NA.into());
        }
        Ok(Array::column(
            runs.into_iter()
                .filter(|r| r.1 == best)
                .map(|r| Value::Num(r.0))
                .collect(),
        )
        .into_value())
    }),
];

fn average_of(vals: &[Value]) -> R<Value> {
    let mut sum = 0.0;
    let mut n = 0u64;
    for v in vals {
        match v {
            Value::Num(x) => {
                sum += x;
                n += 1;
            }
            Value::Err(e) => return Err((*e).into()),
            _ => {}
        }
    }
    if n == 0 {
        return Err(ErrKind::Div0.into());
    }
    ok(sum / n as f64)
}

fn extreme_of(vals: &[Value], max: bool) -> R<Value> {
    let mut best: Option<f64> = None;
    for v in vals {
        match v {
            Value::Num(x) => {
                best = Some(match best {
                    Some(b) if max => b.max(*x),
                    Some(b) => b.min(*x),
                    None => *x,
                });
            }
            Value::Err(e) => return Err((*e).into()),
            _ => {}
        }
    }
    ok(best.unwrap_or(0.0))
}

fn mode(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let nums = cx.numbers(a)?;
    // The most frequent number; of several, the one that comes first.
    let v = sorted(nums.clone());
    let mut best = 1;
    let mut winners: Vec<f64> = Vec::new();
    let mut i = 0;
    while i < v.len() {
        let mut j = i;
        while j < v.len() && v[j] == v[i] {
            j += 1;
        }
        if j - i > best {
            best = j - i;
            winners.clear();
        }
        if j - i == best && best > 1 {
            winners.push(v[i]);
        }
        i = j;
    }
    match nums.iter().find(|x| winners.contains(x)) {
        Some(x) => ok(*x),
        None => Err(ErrKind::NA.into()),
    }
}

fn covariance(cx: &mut Cx, a: &[Value], sample: bool) -> R<Value> {
    let (xs, ys) = pairs(cx, &a[0], &a[1])?;
    let n = xs.len();
    if n == 0 || (sample && n < 2) {
        return Err(ErrKind::Div0.into());
    }
    ok(covar(&xs, &ys) / if sample { n - 1 } else { n } as f64)
}

fn forecast(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let x = cx.num(&a[0])?;
    let (ys, xs) = pairs(cx, &a[1], &a[2])?;
    let (slope, icpt) = line(&ys, &xs)?;
    ok(icpt + slope * x)
}

fn norm_dist(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let (x, m, s) = (cx.num(&a[0])?, cx.num(&a[1])?, cx.num(&a[2])?);
    if s <= 0.0 {
        return Err(ErrKind::Num.into());
    }
    let z = (x - m) / s;
    ok(if cx.boolean(&a[3])? {
        phi(z)
    } else {
        (-z * z / 2.0).exp() / (s * (2.0 * std::f64::consts::PI).sqrt())
    })
}

fn norm_inv(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let (p, m, s) = (cx.num(&a[0])?, cx.num(&a[1])?, cx.num(&a[2])?);
    if s <= 0.0 {
        return Err(ErrKind::Num.into());
    }
    ok(m + s * phi_inv(p)?)
}

fn confidence(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let (alpha, s, n) = (cx.num(&a[0])?, cx.num(&a[1])?, cx.num(&a[2])?.trunc());
    if alpha <= 0.0 || alpha >= 1.0 || s <= 0.0 || n < 1.0 {
        return Err(ErrKind::Num.into());
    }
    ok(-phi_inv(alpha / 2.0)? * s / n.sqrt())
}

fn poisson(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let (x, m) = (cx.num(&a[0])?.trunc(), cx.num(&a[1])?);
    if x < 0.0 || m < 0.0 || x > 1e6 {
        return Err(ErrKind::Num.into());
    }
    let cumulative = cx.boolean(&a[2])?;
    let mut term = (-m).exp();
    let mut sum = term;
    let mut k = 0.0;
    while k < x {
        k += 1.0;
        term *= m / k;
        sum += term;
    }
    ok(if cumulative { sum } else { term })
}

fn expon(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let (x, l) = (cx.num(&a[0])?, cx.num(&a[1])?);
    if x < 0.0 || l <= 0.0 {
        return Err(ErrKind::Num.into());
    }
    ok(if cx.boolean(&a[2])? {
        1.0 - (-l * x).exp()
    } else {
        l * (-l * x).exp()
    })
}

fn binom(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let (k, n, p) = (
        cx.num(&a[0])?.trunc(),
        cx.num(&a[1])?.trunc(),
        cx.num(&a[2])?,
    );
    if k < 0.0 || k > n || !(0.0..=1.0).contains(&p) || n > 1e6 {
        return Err(ErrKind::Num.into());
    }
    let cumulative = cx.boolean(&a[3])?;
    // Terms in logarithms, so that large counts neither overflow nor vanish.
    let ln_term = |i: f64| -> f64 {
        let mut c = 0.0;
        let mut j = 0.0;
        while j < i {
            c += ((n - j) / (j + 1.0)).ln();
            j += 1.0;
        }
        let lp = if i == 0.0 { 0.0 } else { i * p.ln() };
        let lq = if n - i == 0.0 {
            0.0
        } else {
            (n - i) * (1.0 - p).ln()
        };
        c + lp + lq
    };
    if !cumulative {
        return ok(ln_term(k).exp());
    }
    cx.eng.tick((k as u64).saturating_mul(k as u64) / 2 + 1)?;
    let mut sum = 0.0;
    let mut i = 0.0;
    while i <= k {
        sum += ln_term(i).exp();
        i += 1.0;
    }
    ok(sum.min(1.0))
}
