//! Special functions of mathematics: gamma, beta, error function, and the
//! searches that turn a distribution around.
//!
//! The densities follow Catherine Loader's saddle-point form: the large
//! terms that would cancel each other are never formed.

use std::f64::consts::PI;

use crate::formula::engine::{R, Stop};
use crate::formula::eval::Cx;

const LN_2PI: f64 = 1.837_877_066_409_345_5;
/// The most terms of a series or a fraction before Heseb gives up.
const MAX_TERMS: u32 = 200_000;

fn no_result() -> Stop {
    Stop::Unknown("the numbers are too large for Heseb to calculate with".into())
}

/// The error of Stirling's formula for `ln n!`, for `n` above 0.
fn stirling_error(n: f64) -> f64 {
    if n < 12.0 {
        return ln_gamma(n + 1.0) - (n + 0.5) * n.ln() + n - LN_2PI / 2.0;
    }
    let s = 1.0 / (n * n);
    (1.0 / 12.0 - s * (1.0 / 360.0 - s * (1.0 / 1260.0 - s * (1.0 / 1680.0 - s * (1.0 / 1188.0)))))
        / n
}

/// The logarithm of the gamma function, for `x` above 0.
pub fn ln_gamma(x: f64) -> f64 {
    if x == 1.0 || x == 2.0 {
        return 0.0;
    }
    // Move up to where Stirling's series is exact, and back by a product.
    let mut product = 1.0;
    let mut z = x;
    while z < 15.0 {
        product *= z;
        z += 1.0;
    }
    let s = 1.0 / (z * z);
    let series = (1.0 / 12.0
        - s * (1.0 / 360.0
            - s * (1.0 / 1260.0
                - s * (1.0 / 1680.0 - s * (1.0 / 1188.0 - s * (691.0 / 360_360.0))))))
        / z;
    (z - 0.5) * z.ln() - z + LN_2PI / 2.0 + series - product.ln()
}

/// The gamma function. Not finite where it has no value.
pub fn gamma(x: f64) -> f64 {
    if x == x.floor() {
        if x <= 0.0 {
            return f64::NAN;
        }
        if x <= 171.0 {
            let mut p = 1.0;
            let mut k = 2.0;
            while k < x {
                p *= k;
                k += 1.0;
            }
            return p;
        }
    }
    if x < 0.5 {
        return PI / ((PI * x).sin() * gamma(1.0 - x));
    }
    ln_gamma(x).exp()
}

/// `x ln(x/m) + m - x`, without cancelling where the two are close.
fn deviance(x: f64, m: f64) -> f64 {
    if (x - m).abs() < 0.1 * (x + m) {
        let v = (x - m) / (x + m);
        let mut s = (x - m) * v;
        let mut ej = 2.0 * x * v;
        let v2 = v * v;
        for j in 1..1000 {
            ej *= v2;
            let next = s + ej / f64::from(2 * j + 1);
            if next == s {
                break;
            }
            s = next;
        }
        return s;
    }
    x * (x / m).ln() + m - x
}

/// The density of the Poisson distribution, for any `x` from 0.
pub fn poisson_density(x: f64, mean: f64) -> f64 {
    if mean == 0.0 {
        return f64::from(u8::from(x == 0.0));
    }
    if x == 0.0 {
        return (-mean).exp();
    }
    (-stirling_error(x) - deviance(x, mean)).exp() / (2.0 * PI * x).sqrt()
}

/// The density of the binomial distribution, for any `x` from 0 to `n`.
/// `q` is `1 - p`, given apart because it may be tiny.
pub fn binomial_density(x: f64, n: f64, p: f64, q: f64) -> f64 {
    if p == 0.0 {
        return f64::from(u8::from(x == 0.0));
    }
    if q == 0.0 {
        return f64::from(u8::from(x == n));
    }
    if x == 0.0 {
        if n == 0.0 {
            return 1.0;
        }
        let l = if p < 0.1 {
            -deviance(n, n * q) - n * p
        } else {
            n * q.ln()
        };
        return l.exp();
    }
    if x == n {
        let l = if q < 0.1 {
            -deviance(n, n * p) - n * q
        } else {
            n * p.ln()
        };
        return l.exp();
    }
    if x < 0.0 || x > n {
        return 0.0;
    }
    let l = stirling_error(n)
        - stirling_error(x)
        - stirling_error(n - x)
        - deviance(x, n * p)
        - deviance(n - x, n * q);
    l.exp() * (n / (2.0 * PI * x * (n - x))).sqrt()
}

/// The incomplete gamma function as shares below and above `x`.
pub fn gamma_shares(cx: &Cx, a: f64, x: f64) -> R<(f64, f64)> {
    if x <= 0.0 {
        return Ok((0.0, 1.0));
    }
    if !x.is_finite() {
        return Ok((1.0, 0.0));
    }
    // x^a e^-x / gamma(a + 1)
    let front = poisson_density(a, x);
    if x < a + 1.0 {
        let mut term = 1.0;
        let mut sum = 1.0;
        let mut k = a;
        for i in 0..MAX_TERMS {
            k += 1.0;
            term *= x / k;
            sum += term;
            if term < sum * 1e-17 {
                cx.eng.tick(u64::from(i) / 8 + 1)?;
                let p = (front * sum).min(1.0);
                return Ok((p, 1.0 - p));
            }
        }
    } else {
        let tiny = 1e-300;
        let mut b = x + 1.0 - a;
        let mut c = 1.0 / tiny;
        let mut d = 1.0 / if b == 0.0 { tiny } else { b };
        let mut h = d;
        for i in 1..MAX_TERMS {
            let an = -f64::from(i) * (f64::from(i) - a);
            b += 2.0;
            d = an * d + b;
            if d.abs() < tiny {
                d = tiny;
            }
            c = b + an / c;
            if c.abs() < tiny {
                c = tiny;
            }
            d = 1.0 / d;
            let step = d * c;
            h *= step;
            if (step - 1.0).abs() < 3e-16 || an == 0.0 {
                cx.eng.tick(u64::from(i) / 8 + 1)?;
                let q = (front * a * h).clamp(0.0, 1.0);
                return Ok((1.0 - q, q));
            }
        }
    }
    Err(no_result())
}

/// The incomplete beta function as shares below and above `x`; `y` is
/// `1 - x`, given apart because it may be tiny.
pub fn beta_shares(cx: &Cx, a: f64, b: f64, x: f64, y: f64) -> R<(f64, f64)> {
    if x <= 0.0 {
        return Ok((0.0, 1.0));
    }
    if y <= 0.0 {
        return Ok((1.0, 0.0));
    }
    let turned = x > (a + 1.0) / (a + b + 2.0);
    let (a, b, x, y) = if turned { (b, a, y, x) } else { (a, b, x, y) };
    // x^a y^b / (a B(a, b))
    let front = binomial_density(a, a + b, x, y) * (b / (a + b));
    let tiny = 1e-300;
    let fix = |v: f64| if v.abs() < tiny { tiny } else { v };
    // The even part of the usual fraction, in which `a - (a + b) x` can be
    // written as `a y - b x`: with huge parameters nothing cancels.
    let drift = a * y - b * x;
    let down = |m: f64| {
        m + m * (b - m) * x / (a + 2.0 * m - 1.0)
            + (a + m) * (drift + 1.0 + m * (1.0 + y)) / (a + 2.0 * m + 1.0)
    };
    let first = fix(a * (drift + 1.0) / (a + 1.0));
    let (mut h, mut c, mut d) = (first, first, 0.0);
    for i in 1..MAX_TERMS {
        let m = f64::from(i);
        let wide = a + 2.0 * m - 1.0;
        let over = (a + m - 1.0) / wide * ((a + b + m - 1.0) / wide) * m * (b - m) * x * x;
        let under = down(m);
        d = 1.0 / fix(under + over * d);
        c = fix(under + over / c);
        let step = c * d;
        h *= step;
        if (step - 1.0).abs() < 3e-16 {
            cx.eng.tick(u64::from(i) / 4 + 1)?;
            let p = (front * a / h).clamp(0.0, 1.0);
            return Ok(if turned { (1.0 - p, p) } else { (p, 1.0 - p) });
        }
    }
    Err(no_result())
}

/// The error function, exact near 0 as well.
pub fn erf(x: f64) -> f64 {
    let ax = x.abs();
    if ax >= 2.0 {
        return (1.0 - erfc(ax)).copysign(x);
    }
    // 2/sqrt(pi) e^(-x*x) times the sum of 2^n x^(2n+1) / (1*3*...*(2n+1)).
    let mut term = ax;
    let mut sum = ax;
    let mut n = 0.0;
    while term > sum * 1e-17 && n < 200.0 {
        n += 1.0;
        term *= 2.0 * ax * ax / (2.0 * n + 1.0);
        sum += term;
    }
    (2.0 / PI.sqrt() * (-ax * ax).exp() * sum).copysign(x)
}

/// One less the error function.
pub fn erfc(x: f64) -> f64 {
    if x < 2.0 {
        return 1.0 - erf(x);
    }
    // A continued fraction, from the far end to the front.
    let mut f = x;
    let mut k = 80.0;
    while k >= 1.0 {
        f = x + (k / 2.0) / f;
        k -= 1.0;
    }
    (-x * x).exp() / PI.sqrt() / f
}

/// The smallest number from `lo` to `hi`, both at least 0, at which `reached`
/// holds; it holds from there on. The numbers in between are as many as 64
/// bits can tell apart, so 64 halvings find the last digit.
pub fn search(lo: f64, hi: f64, mut reached: impl FnMut(f64) -> R<bool>) -> R<f64> {
    let (mut a, mut b) = (lo.to_bits(), hi.to_bits());
    while b - a > 1 {
        let mid = a + (b - a) / 2;
        if reached(f64::from_bits(mid))? {
            b = mid;
        } else {
            a = mid;
        }
    }
    Ok(f64::from_bits(b))
}
