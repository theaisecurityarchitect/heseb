//! Distributions, the error function and statistical tests.

use super::math::things;
use super::special::{
    beta_shares, binomial_density, erf, erfc, gamma, gamma_shares, ln_gamma, poisson_density,
    search,
};
use super::stat::{mean, phi, phi_inv, variance};
use super::{ALL, FuncDef, MANY, NONE, filled, func};
use crate::formula::ast::ErrKind;
use crate::formula::engine::{R, Stop};
use crate::formula::eval::{Cx, finite};
use crate::formula::value::{Value, whole};

fn ok(n: f64) -> R<Value> {
    Ok(Value::Num(finite(n)?))
}

fn num_err<T>() -> R<T> {
    Err(ErrKind::Num.into())
}

/// The first `N` arguments as numbers.
fn nums<const N: usize>(cx: &Cx, a: &[Value]) -> R<[f64; N]> {
    let mut out = [0.0; N];
    for (o, v) in out.iter_mut().zip(a) {
        *o = cx.num(v)?;
    }
    Ok(out)
}

/// Degrees of freedom: whole, from 1 to ten thousand million.
fn freedom(n: f64) -> R<f64> {
    let n = n.trunc();
    if (1.0..=1e10).contains(&n) {
        Ok(n)
    } else {
        num_err()
    }
}

/// Refuses so many degrees of freedom that Excel itself is wrong in digits
/// that show.
fn exact(d: f64) -> R<()> {
    if d > 1e6 {
        return Err(super::open_question(
            "for so many degrees of freedom, where its own digits are not right",
        ));
    }
    Ok(())
}

/// Where a share that grows with `x` from 0 reaches `p`.
fn quantile(p: f64, share: impl Fn(f64) -> R<(f64, f64)>) -> R<f64> {
    if p == 0.0 {
        return Ok(0.0);
    }
    if !(0.0..1.0).contains(&p) {
        return num_err();
    }
    if p > 0.5 {
        // Here the share above says more than the one below.
        return quantile_above(1.0 - p, share);
    }
    within(search(0.0, f64::MAX, |x| Ok(share(x)?.0 >= p))?)
}

/// The same for the share above `x`.
fn quantile_above(q: f64, share: impl Fn(f64) -> R<(f64, f64)>) -> R<f64> {
    if q == 1.0 {
        return Ok(0.0);
    }
    if q <= 0.0 || q > 1.0 {
        return num_err();
    }
    if q > 0.5 {
        return within(search(0.0, f64::MAX, |x| Ok(share(x)?.0 >= 1.0 - q))?);
    }
    within(search(0.0, f64::MAX, |x| Ok(share(x)?.1 <= q))?)
}

/// What a search found, unless it ran into the end of all numbers.
fn within(x: f64) -> R<f64> {
    if x >= f64::MAX { num_err() } else { Ok(x) }
}

// ---- gamma and chi-squared

fn gamma_density(x: f64, a: f64, scale: f64) -> f64 {
    let z = x / scale;
    if x == 0.0 {
        return match a.partial_cmp(&1.0) {
            Some(std::cmp::Ordering::Less) => f64::INFINITY,
            Some(std::cmp::Ordering::Equal) => 1.0 / scale,
            _ => 0.0,
        };
    }
    if a < 1.0 {
        poisson_density(a, z) * a / x
    } else {
        poisson_density(a - 1.0, z) / scale
    }
}

fn gamma_dist(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let [x, shape, scale] = nums(cx, a)?;
    if x < 0.0 || shape <= 0.0 || scale <= 0.0 {
        return num_err();
    }
    ok(if cx.boolean(&a[3])? {
        gamma_shares(cx, shape, x / scale)?.0
    } else {
        gamma_density(x, shape, scale)
    })
}

fn gamma_inv(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let [p, shape, scale] = nums(cx, a)?;
    if shape <= 0.0 || scale <= 0.0 {
        return num_err();
    }
    ok(quantile(p, |x| gamma_shares(cx, shape, x))? * scale)
}

fn chi_above(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let [x, df] = nums(cx, a)?;
    let df = freedom(df)?;
    if x < 0.0 {
        return num_err();
    }
    ok(gamma_shares(cx, df / 2.0, x / 2.0)?.1)
}

fn chi_above_inv(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let [q, df] = nums(cx, a)?;
    let df = freedom(df)?;
    ok(quantile_above(q, |x| gamma_shares(cx, df / 2.0, x))? * 2.0)
}

// ---- beta and F

fn beta_density(x: f64, a: f64, b: f64) -> f64 {
    let y = 1.0 - x;
    if x == 0.0 || y == 0.0 {
        let (end, other) = if x == 0.0 { (a, b) } else { (b, a) };
        return if end < 1.0 {
            f64::INFINITY
        } else if end > 1.0 {
            0.0
        } else {
            other
        };
    }
    match (a < 1.0, b < 1.0) {
        (true, true) => a * b / ((a + b) * x * y) * binomial_density(a, a + b, x, y),
        (true, false) => a / x * binomial_density(a, a + b - 1.0, x, y),
        (false, true) => b / y * binomial_density(a - 1.0, a + b - 1.0, x, y),
        (false, false) => (a + b - 1.0) * binomial_density(a - 1.0, a + b - 2.0, x, y),
    }
}

/// The ends of a beta distribution from the arguments from `i` on.
fn ends(cx: &Cx, a: &[Value], i: usize) -> R<(f64, f64)> {
    let get = |i: usize, default: f64| match a.get(i) {
        None => Ok(default),
        Some(v) => cx.num(v),
    };
    Ok((get(i, 0.0)?, get(i + 1, 1.0)?))
}

fn beta_dist(cx: &Cx, a: &[Value], cumulative: bool, rest: usize) -> R<Value> {
    let [x, p, q] = nums(cx, a)?;
    let (lo, hi) = ends(cx, a, rest)?;
    if p <= 0.0 || q <= 0.0 || x < lo || x > hi || lo == hi {
        return num_err();
    }
    let (below, above) = ((x - lo) / (hi - lo), (hi - x) / (hi - lo));
    ok(if cumulative {
        beta_shares(cx, p, q, below, above)?.0
    } else {
        beta_density(below, p, q) / (hi - lo)
    })
}

fn beta_inv(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let [share, p, q] = nums(cx, a)?;
    let (lo, hi) = ends(cx, a, 3)?;
    if share <= 0.0 || share >= 1.0 || p <= 0.0 || q <= 0.0 || hi <= lo {
        return num_err();
    }
    let x = search(0.0, 1.0, |x| {
        let (below, above) = beta_shares(cx, p, q, x, 1.0 - x)?;
        Ok(if share > 0.5 {
            above <= 1.0 - share
        } else {
            below >= share
        })
    })?;
    ok(lo + x * (hi - lo))
}

fn f_shares(cx: &Cx, x: f64, d1: f64, d2: f64) -> R<(f64, f64)> {
    if x <= 0.0 {
        return Ok((0.0, 1.0));
    }
    let r = x * (d1 / d2);
    beta_shares(
        cx,
        d1 / 2.0,
        d2 / 2.0,
        1.0 / (1.0 + 1.0 / r),
        1.0 / (1.0 + r),
    )
}

fn f_density(x: f64, m: f64, n: f64) -> f64 {
    if x == 0.0 {
        return match m.partial_cmp(&2.0) {
            Some(std::cmp::Ordering::Less) => f64::INFINITY,
            Some(std::cmp::Ordering::Equal) => 1.0,
            _ => 0.0,
        };
    }
    let q = n / (n + x * m);
    let p = x * m / (n + x * m);
    if m >= 2.0 {
        m * q / 2.0 * binomial_density((m - 2.0) / 2.0, (m + n - 2.0) / 2.0, p, q)
    } else {
        m * m * q / (2.0 * p * (m + n)) * binomial_density(m / 2.0, (m + n) / 2.0, p, q)
    }
}

fn f_above(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let [x, d1, d2] = nums(cx, a)?;
    let (d1, d2) = (freedom(d1)?, freedom(d2)?);
    if x < 0.0 {
        return num_err();
    }
    ok(f_shares(cx, x, d1, d2)?.1)
}

fn f_above_inv(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let [q, d1, d2] = nums(cx, a)?;
    let (d1, d2) = (freedom(d1)?, freedom(d2)?);
    exact(d1.max(d2))?;
    ok(quantile_above(q, |x| f_shares(cx, x, d1, d2))?)
}

// ---- Student's t

/// The share outside of `-t` and `t`. The degrees of freedom need not be
/// whole: tests with unequal variances give others.
fn t_outside(cx: &Cx, t: f64, df: f64) -> R<f64> {
    // x = df / (df + t*t), written so that nothing overflows.
    let r = t * (t / df);
    if !r.is_finite() {
        // So far out only the first term of the share is left.
        let (a, b) = (f64::midpoint(df, 1.0), df / 2.0);
        let quotient = if df < 300.0 {
            gamma(a) / gamma(b)
        } else {
            (ln_gamma(a) - ln_gamma(b)).exp()
        };
        let far = (df.sqrt() / t.abs()).powf(df);
        return Ok(far * quotient * 2.0 / df / std::f64::consts::PI.sqrt());
    }
    if r == 0.0 {
        return Ok(1.0);
    }
    Ok(beta_shares(cx, df / 2.0, 0.5, 1.0 / (1.0 + r), 1.0 / (1.0 + 1.0 / r))?.0)
}

fn t_density(t: f64, df: f64) -> f64 {
    // gamma((n+1)/2) / (sqrt(n pi) gamma(n/2)) * (1 + t*t/n)^(-(n+1)/2)
    let power = -(df + 1.0) / 2.0 * (t * t / df).ln_1p();
    if df > 1000.0 {
        // The quotient of the gammas by its series; the logarithms would
        // lose digits.
        let s = 1.0 / df;
        let c = 1.0 - s * (0.25 - s * (1.0 / 32.0 + s * (5.0 / 128.0)));
        return c * power.exp() / (2.0 * std::f64::consts::PI).sqrt();
    }
    (ln_gamma(f64::midpoint(df, 1.0)) - ln_gamma(df / 2.0) + power).exp()
        / (df * std::f64::consts::PI).sqrt()
}

fn t_below(cx: &Cx, t: f64, df: f64) -> R<f64> {
    let half = t_outside(cx, t, df)? / 2.0;
    Ok(if t < 0.0 { half } else { 1.0 - half })
}

/// Where the share outside of `-t` and `t` is `p`.
pub fn t_outside_inv(cx: &Cx, p: f64, df: f64) -> R<f64> {
    if p <= 0.0 || p > 1.0 {
        return num_err();
    }
    if p == 1.0 {
        return Ok(0.0);
    }
    exact(df)?;
    within(search(0.0, f64::MAX, |t| Ok(t_outside(cx, t, df)? <= p))?)
}

// ---- counts

/// Where the share of a binomial distribution up to `k` is.
fn binomial_below(cx: &Cx, k: f64, n: f64, p: f64) -> R<f64> {
    if k < 0.0 {
        return Ok(0.0);
    }
    if k >= n {
        return Ok(1.0);
    }
    Ok(beta_shares(cx, k + 1.0, n - k, p, 1.0 - p)?.1)
}

fn binomial_inv(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let [n, p, alpha] = nums(cx, a)?;
    let n = things(n)?;
    if n < 0.0 || p <= 0.0 || p >= 1.0 || alpha <= 0.0 || alpha >= 1.0 {
        return num_err();
    }
    if alpha > 1.0 - 1e-13 {
        return Err(Stop::Unknown(
            "so close to 1 the result depends on the last digits Excel calculates with".into(),
        ));
    }
    let (mut lo, mut hi) = (-1.0, n);
    while hi - lo > 1.0 {
        let mid = f64::midpoint(lo, hi).floor();
        // The last digits of the share are not sure.
        if binomial_below(cx, mid, n, p)? >= alpha - alpha * 1e-14 {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    ok(hi)
}

fn hypergeometric(cx: &Cx, a: &[Value], cumulative: bool) -> R<Value> {
    let [x, n, good, all] = nums(cx, a)?.map(f64::trunc);
    if n < 0.0 || good < 0.0 || all < 0.0 || n > all || good > all || x < 0.0 {
        return num_err();
    }
    things(all)?;
    things(x)?;
    // What cannot be has no share.
    if x < n - (all - good) {
        return ok(0.0);
    }
    if x > n.min(good) {
        return ok(if cumulative { 1.0 } else { 0.0 });
    }
    if all == 0.0 {
        return ok(1.0);
    }
    let (p, bad) = (n / all, all - good);
    let q = (all - n) / all;
    let density = binomial_density(x, good, p, q) * binomial_density(n - x, bad, p, q)
        / binomial_density(n, all, p, q);
    if !cumulative {
        return ok(density);
    }
    if x > n * (good / all) {
        // Above the middle what lies further up is the smaller part, and
        // each term comes from the one before.
        let (mut sum, mut term, mut k) = (0.0, density, x);
        let highest = n.min(good);
        while k < highest {
            term *= (good - k) * (n - k) / ((k + 1.0) * (bad - n + k + 1.0));
            cx.eng.tick(1)?;
            k += 1.0;
            sum += term;
            if term <= sum * 1e-18 {
                break;
            }
        }
        return ok((1.0 - sum).max(0.0));
    }
    // Downwards from x in the same way.
    let (mut sum, mut term, mut k) = (density, density, x);
    let lowest = (n - bad).max(0.0);
    while k > lowest {
        let next = term * k * (bad - n + k) / ((good - k + 1.0) * (n - k + 1.0));
        cx.eng.tick(1)?;
        k -= 1.0;
        sum += next;
        if next <= term && next <= sum * 1e-18 {
            break;
        }
        term = next;
    }
    ok(sum.min(1.0))
}

fn negative_binomial(cx: &Cx, a: &[Value], cumulative: bool) -> R<Value> {
    let [f, s, p] = nums(cx, a)?;
    let (f, s) = (f.trunc(), s.trunc());
    if f < 0.0 || s < 1.0 || f + s > 1e15 || p <= 0.0 || p >= 1.0 {
        return num_err();
    }
    ok(if cumulative {
        beta_shares(cx, s, f + 1.0, p, 1.0 - p)?.0
    } else {
        s / (s + f) * binomial_density(s, s + f, p, 1.0 - p)
    })
}

// ---- shapes of the normal distribution

fn log_normal(cx: &Cx, a: &[Value], cumulative: bool) -> R<Value> {
    let [x, m, s] = nums(cx, a)?;
    if x <= 0.0 || s <= 0.0 {
        return num_err();
    }
    let z = (x.ln() - m) / s;
    ok(if cumulative {
        phi(z)
    } else {
        (-z * z / 2.0).exp() / (x * s * (2.0 * std::f64::consts::PI).sqrt())
    })
}

fn log_normal_inv(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let [p, m, s] = nums(cx, a)?;
    if s <= 0.0 {
        return num_err();
    }
    ok((m + s * phi_inv(p)?).exp())
}

fn weibull(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let [x, shape, scale] = nums(cx, a)?;
    if x < 0.0 || shape <= 0.0 || scale <= 0.0 {
        return num_err();
    }
    let z = (x / scale).powf(shape);
    if z.is_infinite() {
        return num_err();
    }
    ok(if cx.boolean(&a[3])? {
        -(-z).exp_m1()
    } else {
        shape / scale * (x / scale).powf(shape - 1.0) * (-z).exp()
    })
}

// ---- tests

/// The numbers that stand at the same places of two arguments of one shape,
/// and that shape.
fn two(cx: &Cx, a: &Value, b: &Value) -> R<(Vec<(f64, f64)>, usize, usize)> {
    filled(cx, &[a.clone(), b.clone()])?;
    let (x, y) = (cx.array(a)?, cx.array(b)?);
    if x.data.len() != y.data.len() {
        return Err(ErrKind::NA.into());
    }
    let mut out = Vec::new();
    for (x, y) in x.data.iter().zip(&y.data) {
        match (x, y) {
            (Value::Err(e), _) | (_, Value::Err(e)) => return Err((*e).into()),
            (Value::Num(x), Value::Num(y)) => out.push((*x, *y)),
            _ => {}
        }
    }
    cx.eng.tick(x.data.len() as u64 / 4 + 1)?;
    Ok((out, x.rows, x.cols))
}

fn chi_test(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let (pairs, rows, cols) = two(cx, &a[0], &a[1])?;
    let df = match (rows, cols) {
        (1, 1) => return Err(ErrKind::NA.into()),
        (1, n) | (n, 1) => n - 1,
        (r, c) => (r - 1) * (c - 1),
    } as f64;
    let mut sum = 0.0;
    for (actual, expected) in pairs {
        if expected == 0.0 {
            return Err(ErrKind::Div0.into());
        }
        sum += (actual - expected) * (actual - expected) / expected;
    }
    if sum < 0.0 {
        return num_err();
    }
    ok(gamma_shares(cx, df / 2.0, sum / 2.0)?.1)
}

fn f_test(cx: &mut Cx, a: &[Value]) -> R<Value> {
    filled(cx, a)?;
    if a.iter().any(|v| matches!(v, Value::Text(_))) {
        return Err(ErrKind::Div0.into());
    }
    let (x, y) = (cx.numbers(&a[..1])?, cx.numbers(&a[1..2])?);
    let (vx, vy) = (variance(&x, true)?, variance(&y, true)?);
    if vx == 0.0 || vy == 0.0 {
        return Err(ErrKind::Div0.into());
    }
    let (below, above) = f_shares(cx, vx / vy, x.len() as f64 - 1.0, y.len() as f64 - 1.0)?;
    ok((2.0 * below.min(above)).min(1.0))
}

fn t_test(cx: &mut Cx, a: &[Value]) -> R<Value> {
    filled(cx, &a[..2])?;
    let (tails, kind) = (whole(cx.num(&a[2])?), whole(cx.num(&a[3])?));
    if !(1.0..=2.0).contains(&tails) || !(1.0..=3.0).contains(&kind) {
        return num_err();
    }
    let (t, df) = if kind == 1.0 {
        let (pairs, ..) = two(cx, &a[0], &a[1])?;
        let d: Vec<f64> = pairs.iter().map(|(x, y)| x - y).collect();
        let v = variance(&d, true)?;
        let n = d.len() as f64;
        (mean(&d) / (v / n).sqrt(), n - 1.0)
    } else {
        let (x, y) = (cx.numbers(&a[..1])?, cx.numbers(&a[1..2])?);
        let (vx, vy) = (variance(&x, true)?, variance(&y, true)?);
        let (n, m) = (x.len() as f64, y.len() as f64);
        let diff = mean(&x) - mean(&y);
        if kind == 2.0 {
            let pooled = ((n - 1.0) * vx + (m - 1.0) * vy) / (n + m - 2.0);
            (diff / (pooled * (1.0 / n + 1.0 / m)).sqrt(), n + m - 2.0)
        } else {
            let (p, q) = (vx / n, vy / m);
            let df = (p + q) * (p + q) / (p * p / (n - 1.0) + q * q / (m - 1.0));
            (diff / (p + q).sqrt(), df)
        }
    };
    if !t.is_finite() || !df.is_finite() {
        return Err(ErrKind::Div0.into());
    }
    ok(t_outside(cx, t, df)? * tails / 2.0)
}

fn z_test(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let v = cx.numbers(&a[..1])?;
    let x = cx.num(&a[1])?;
    if v.is_empty() {
        return Err(ErrKind::NA.into());
    }
    let sigma = match a.get(2) {
        None => variance(&v, true)?.sqrt(),
        Some(s) => {
            let s = cx.num(s)?;
            if s <= 0.0 {
                return num_err();
            }
            s
        }
    };
    if sigma == 0.0 || v.len() < 2 {
        return Err(ErrKind::Div0.into());
    }
    ok(phi(-(mean(&v) - x) / (sigma / (v.len() as f64).sqrt())))
}

fn prob(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let (pairs, ..) = two(cx, &a[0], &a[1])?;
    let lower = cx.num(&a[2])?;
    let upper = match a.get(3) {
        None => lower,
        Some(v) => cx.num(v)?,
    };
    let (mut total, mut inside) = (0.0, 0.0);
    for (x, p) in pairs {
        if p <= 0.0 || p > 1.0 {
            return num_err();
        }
        total += p;
        if x >= lower && x <= upper {
            inside += p;
        }
    }
    if (total - 1.0f64).abs() > 1e-7 {
        return num_err();
    }
    ok(inside)
}

pub const FUNCS: &[FuncDef] = &[
    func("GAMMA", 1, 1, ALL, |cx, a| ok(gamma(cx.num(&a[0])?))),
    func("GAMMALN", 1, 1, ALL, gamma_ln),
    func("GAMMALN.PRECISE", 1, 1, ALL, gamma_ln),
    func("GAMMA.DIST", 4, 4, ALL, gamma_dist),
    func("GAMMADIST", 4, 4, ALL, gamma_dist),
    func("GAMMA.INV", 3, 3, ALL, gamma_inv),
    func("GAMMAINV", 3, 3, ALL, gamma_inv),
    func("CHISQ.DIST", 3, 3, ALL, |cx, a| {
        let [x, df] = nums(cx, a)?;
        let df = freedom(df)?;
        if x < 0.0 {
            return num_err();
        }
        ok(if cx.boolean(&a[2])? {
            gamma_shares(cx, df / 2.0, x / 2.0)?.0
        } else {
            gamma_density(x, df / 2.0, 2.0)
        })
    }),
    func("CHISQ.DIST.RT", 2, 2, ALL, chi_above),
    func("CHIDIST", 2, 2, ALL, chi_above),
    func("CHISQ.INV", 2, 2, ALL, |cx, a| {
        let [p, df] = nums(cx, a)?;
        let df = freedom(df)?;
        ok(quantile(p, |x| gamma_shares(cx, df / 2.0, x))? * 2.0)
    }),
    func("CHISQ.INV.RT", 2, 2, ALL, chi_above_inv),
    func("CHIINV", 2, 2, ALL, chi_above_inv),
    func("BETA.DIST", 4, 6, ALL, |cx, a| {
        let cumulative = cx.boolean(&a[3])?;
        beta_dist(cx, a, cumulative, 4)
    }),
    func("BETADIST", 3, 5, ALL, |cx, a| beta_dist(cx, a, true, 3)),
    func("BETA.INV", 3, 5, ALL, beta_inv),
    func("BETAINV", 3, 5, ALL, beta_inv),
    func("F.DIST", 4, 4, ALL, |cx, a| {
        let [x, d1, d2] = nums(cx, a)?;
        let (d1, d2) = (freedom(d1)?, freedom(d2)?);
        if x < 0.0 {
            return num_err();
        }
        ok(if cx.boolean(&a[3])? {
            f_shares(cx, x, d1, d2)?.0
        } else {
            f_density(x, d1, d2)
        })
    }),
    func("F.DIST.RT", 3, 3, ALL, f_above),
    func("FDIST", 3, 3, ALL, f_above),
    func("F.INV", 3, 3, ALL, |cx, a| {
        let [p, d1, d2] = nums(cx, a)?;
        let (d1, d2) = (freedom(d1)?, freedom(d2)?);
        exact(d1.max(d2))?;
        ok(quantile(p, |x| f_shares(cx, x, d1, d2))?)
    }),
    func("F.INV.RT", 3, 3, ALL, f_above_inv),
    func("FINV", 3, 3, ALL, f_above_inv),
    func("T.DIST", 3, 3, ALL, |cx, a| {
        let [t, df] = nums(cx, a)?;
        let df = freedom(df)?;
        ok(if cx.boolean(&a[2])? {
            t_below(cx, t, df)?
        } else {
            t_density(t, df)
        })
    }),
    func("T.DIST.2T", 2, 2, ALL, |cx, a| {
        let [t, df] = nums(cx, a)?;
        let df = freedom(df)?;
        if t < 0.0 {
            return num_err();
        }
        ok(t_outside(cx, t, df)?)
    }),
    func("T.DIST.RT", 2, 2, ALL, |cx, a| {
        let [t, df] = nums(cx, a)?;
        ok(t_below(cx, -t, freedom(df)?)?)
    }),
    func("TDIST", 3, 3, ALL, |cx, a| {
        let [t, df, tails] = nums(cx, a)?;
        let (df, tails) = (freedom(df)?, whole(tails));
        if t < 0.0 || !(1.0..=2.0).contains(&tails) {
            return num_err();
        }
        ok(t_outside(cx, t, df)? * tails / 2.0)
    }),
    func("T.INV", 2, 2, ALL, |cx, a| {
        let [p, df] = nums(cx, a)?;
        let df = freedom(df)?;
        if p <= 0.0 || p >= 1.0 {
            return num_err();
        }
        let t = t_outside_inv(cx, 2.0 * p.min(1.0 - p), df)?;
        ok(if p < 0.5 { -t } else { t })
    }),
    func("T.INV.2T", 2, 2, ALL, t_inv),
    func("TINV", 2, 2, ALL, t_inv),
    func("CONFIDENCE.T", 3, 3, ALL, |cx, a| {
        let [alpha, s, n] = nums(cx, a)?;
        let n = n.trunc();
        if alpha <= 0.0 || alpha >= 1.0 || s <= 0.0 || n < 1.0 {
            return num_err();
        }
        if n == 1.0 {
            return Err(ErrKind::Div0.into());
        }
        ok(t_outside_inv(cx, alpha, freedom(n - 1.0)?)? * s / n.sqrt())
    }),
    func("BINOM.INV", 3, 3, ALL, binomial_inv),
    func("CRITBINOM", 3, 3, ALL, binomial_inv),
    func("BINOM.DIST.RANGE", 3, 4, ALL, |cx, a| {
        let [n, p, lo] = nums(cx, a)?;
        let (n, lo) = (things(n)?, lo.trunc());
        let hi = match a.get(3) {
            None => lo,
            Some(v) => cx.num(v)?.trunc(),
        };
        if !(0.0..1e15).contains(&n) || !(0.0..=1.0).contains(&p) || lo < 0.0 || hi < lo || hi > n {
            return num_err();
        }
        if lo == hi {
            return ok(binomial_density(lo, n, p, 1.0 - p));
        }
        ok(binomial_below(cx, hi, n, p)? - binomial_below(cx, lo - 1.0, n, p)?)
    }),
    func("HYPGEOM.DIST", 5, 5, ALL, |cx, a| {
        let cumulative = cx.boolean(&a[4])?;
        hypergeometric(cx, a, cumulative)
    }),
    func("HYPGEOMDIST", 4, 4, ALL, |cx, a| {
        hypergeometric(cx, a, false)
    }),
    func("NEGBINOM.DIST", 4, 4, ALL, |cx, a| {
        let cumulative = cx.boolean(&a[3])?;
        negative_binomial(cx, a, cumulative)
    }),
    func("NEGBINOMDIST", 3, 3, ALL, |cx, a| {
        negative_binomial(cx, a, false)
    }),
    func("LOGNORM.DIST", 4, 4, ALL, |cx, a| {
        let cumulative = cx.boolean(&a[3])?;
        log_normal(cx, a, cumulative)
    }),
    func("LOGNORMDIST", 3, 3, ALL, |cx, a| log_normal(cx, a, true)),
    func("LOGNORM.INV", 3, 3, ALL, log_normal_inv),
    func("LOGINV", 3, 3, ALL, log_normal_inv),
    func("WEIBULL.DIST", 4, 4, ALL, weibull),
    func("WEIBULL", 4, 4, ALL, weibull),
    func("GAUSS", 1, 1, ALL, |cx, a| {
        ok(erf(cx.num(&a[0])? / std::f64::consts::SQRT_2) / 2.0)
    }),
    func("ERF", 1, 2, ALL, |cx, a| {
        let lower = erf(cx.num(&a[0])?);
        ok(match a.get(1) {
            None => lower,
            Some(Value::Empty) => return Err(ErrKind::NA.into()),
            Some(v) => erf(cx.num(v)?) - lower,
        })
    }),
    func("ERF.PRECISE", 1, 1, ALL, |cx, a| ok(erf(cx.num(&a[0])?))),
    func("ERFC", 1, 1, ALL, |cx, a| ok(erfc(cx.num(&a[0])?))),
    func("ERFC.PRECISE", 1, 1, ALL, |cx, a| ok(erfc(cx.num(&a[0])?))),
    func("CHISQ.TEST", 2, 2, NONE, chi_test),
    func("CHITEST", 2, 2, NONE, chi_test),
    func("F.TEST", 2, 2, NONE, f_test),
    func("FTEST", 2, 2, NONE, f_test),
    func("T.TEST", 4, 4, 0b1100, t_test),
    func("TTEST", 4, 4, 0b1100, t_test),
    func("Z.TEST", 2, 3, 0b110, z_test),
    func("ZTEST", 2, 3, 0b110, z_test),
    func("PROB", 3, 4, 0b1100, prob),
    func("SKEW.P", 1, MANY, NONE, |cx, a| {
        let v = cx.numbers(a)?;
        if v.len() < 3 {
            return Err(ErrKind::Div0.into());
        }
        let s = variance(&v, false)?.sqrt();
        if s == 0.0 {
            return Err(ErrKind::Div0.into());
        }
        let m = mean(&v);
        ok(v.iter().map(|x| ((x - m) / s).powi(3)).sum::<f64>() / v.len() as f64)
    }),
];

fn gamma_ln(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let x = cx.num(&a[0])?;
    if x <= 0.0 {
        return num_err();
    }
    ok(ln_gamma(x))
}

fn t_inv(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let [p, df] = nums(cx, a)?;
    if p > 1.0 && p < 2.0 {
        // No such share lies outside, but Excel goes on below 0.
        return ok(-t_outside_inv(cx, 2.0 - p, freedom(df)?)?);
    }
    ok(t_outside_inv(cx, p, freedom(df)?)?)
}
