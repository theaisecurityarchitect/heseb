//! Loans, savings, cash flows and depreciation.

use super::{ALL, FuncDef, MANY, func, given};
use crate::formula::ast::ErrKind;
use crate::formula::engine::{R, Stop};
use crate::formula::eval::{Cx, finite};
use crate::formula::value::{Value, whole};

fn ok(n: f64) -> R<Value> {
    Ok(Value::Num(finite(n)?))
}

fn opt(cx: &Cx, a: &[Value], i: usize, default: f64) -> R<f64> {
    match a.get(i) {
        None => Ok(default),
        Some(v) => cx.num(v),
    }
}

fn too_large() -> Stop {
    Stop::Unknown("the numbers are too large for Heseb to calculate with".into())
}

/// Whether payments fall at the start of a period.
fn due(cx: &Cx, a: &[Value], i: usize) -> R<f64> {
    Ok(f64::from(u8::from(opt(cx, a, i, 0.0)? != 0.0)))
}

/// What 1 grows to with interest over some periods. Excel multiplies it up
/// by squares, which differs in the last digits from a power.
fn growth(rate: f64, nper: f64) -> f64 {
    if nper.fract() != 0.0 || nper.abs() > 1e9 {
        return (1.0 + rate).powf(nper);
    }
    let (mut n, mut square, mut g) = (nper.abs() as u64, 1.0 + rate, 1.0);
    while n > 0 {
        if n & 1 == 1 {
            g *= square;
        }
        square *= square;
        n >>= 1;
    }
    if nper < 0.0 { 1.0 / g } else { g }
}

fn pmt(rate: f64, nper: f64, pv: f64, fv: f64, due: f64) -> Result<f64, ErrKind> {
    if nper == 0.0 {
        return Err(ErrKind::Num);
    }
    if rate == 0.0 {
        return Ok(-(pv + fv) / nper);
    }
    let g = growth(rate, nper);
    if g.is_infinite() {
        // Nothing but the interest is left.
        return Ok(-pv * rate / (1.0 + rate * due));
    }
    Ok(-(rate * (fv + pv * g)) / ((1.0 + rate * due) * (g - 1.0)))
}

fn fv(rate: f64, nper: f64, pmt: f64, pv: f64, due: f64) -> f64 {
    if rate == 0.0 {
        return -(pv + pmt * nper);
    }
    let g = growth(rate, nper);
    -(pv * g + pmt * (1.0 + rate * due) * ((g - 1.0) / rate))
}

fn ipmt(rate: f64, per: f64, nper: f64, pv: f64, fv_: f64, due: f64) -> Result<f64, ErrKind> {
    if per < 1.0 || per > nper || rate == -1.0 {
        return Err(ErrKind::Num);
    }
    let p = pmt(rate, nper, pv, fv_, due)?;
    if due == 1.0 && per == 1.0 {
        return Ok(0.0);
    }
    let interest = fv(rate, per - 1.0, p, pv, due) * rate;
    Ok(if due == 1.0 {
        interest / (1.0 + rate)
    } else {
        interest
    })
}

fn npv(rate: f64, values: &[f64]) -> f64 {
    let mut total = 0.0;
    let mut d = 1.0;
    for v in values {
        d *= 1.0 + rate;
        total += v / d;
    }
    total
}

/// Finds a zero of `f` near `guess` by the secant method, with a bisection
/// to fall back on.
fn solve(f: impl Fn(f64) -> f64, guess: f64) -> Result<f64, ErrKind> {
    let mut x0 = guess;
    let mut x1 = if guess == 0.0 { 0.01 } else { guess * 1.1 };
    let (mut y0, mut y1) = (f(x0), f(x1));
    for _ in 0..100 {
        if !y1.is_finite() || !y0.is_finite() {
            break;
        }
        if y1.abs() < 1e-10 {
            return Ok(x1);
        }
        if y1 == y0 {
            break;
        }
        let x2 = x1 - y1 * (x1 - x0) / (y1 - y0);
        if !x2.is_finite() || x2 <= -1.0 {
            break;
        }
        if (x2 - x1).abs() < 1e-12 {
            return Ok(x2);
        }
        (x0, y0) = (x1, y1);
        x1 = x2;
        y1 = f(x1);
    }
    // Look for a change of sign between -99 % and a very high rate.
    let grid = [
        -0.99, -0.9, -0.5, -0.2, -0.05, 0.0, 0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 100.0,
        1000.0,
    ];
    for w in grid.windows(2) {
        let (mut lo, mut hi) = (w[0], w[1]);
        let (mut flo, fhi) = (f(lo), f(hi));
        if !flo.is_finite() || !fhi.is_finite() || (flo > 0.0) == (fhi > 0.0) {
            continue;
        }
        for _ in 0..200 {
            let mid = (lo + hi) / 2.0;
            let fm = f(mid);
            if (fm > 0.0) == (flo > 0.0) {
                lo = mid;
                flo = fm;
            } else {
                hi = mid;
            }
            if hi - lo < 1e-13 {
                break;
            }
        }
        return Ok((lo + hi) / 2.0);
    }
    Err(ErrKind::Num)
}

fn flows(cx: &Cx, v: &Value) -> R<Vec<f64>> {
    let vals = cx.numbers(std::slice::from_ref(v))?;
    if vals.len() > 100_000 {
        return Err(ErrKind::Num.into());
    }
    Ok(vals)
}

fn dated(cx: &Cx, values: &Value, dates: &Value) -> R<(Vec<f64>, Vec<f64>)> {
    for v in [values, dates] {
        if matches!(v, Value::Ref(r) if r.range.area() == 1)
            && matches!(cx.scalar(v)?, Value::Text(_))
        {
            return Err(ErrKind::Value.into());
        }
    }
    let v = flows(cx, values)?;
    let d = flows(cx, dates)?;
    if v.len() != d.len() || v.is_empty() {
        return Err(ErrKind::Num.into());
    }
    if d.iter().any(|x| *x < d[0]) {
        return Err(ErrKind::Num.into());
    }
    Ok((v, d.iter().map(|x| x.floor()).collect()))
}

fn xnpv(rate: f64, v: &[f64], d: &[f64]) -> f64 {
    v.iter()
        .zip(d)
        .map(|(v, t)| v / (1.0 + rate).powf((t - d[0]) / 365.0))
        .sum()
}

/// Where Excel stops on its way to a rate of `XIRR`. It halves steps, from
/// its first guess on, until they are small enough, and gives the place where
/// it then is, which is right to eight digits or so.
fn halved(rate: f64, guess: f64) -> R<f64> {
    // From there it does not come below zero.
    if guess >= 1.0 && rate < 0.0 {
        return Err(ErrKind::Num.into());
    }
    if guess > 1e6 {
        return Err(super::open_question("for this first guess"));
    }
    let mut step = if guess == 0.0 { 1e-5 } else { guess };
    while 2.0 * step >= 1e-8 * (1.0 + 2.0 * rate.abs()) {
        step /= 2.0;
    }
    Ok(guess + (((rate - guess) / (2.0 * step)).floor() * 2.0 + 1.0) * step)
}

fn cumulative(cx: &mut Cx, a: &[Value], interest: bool) -> R<Value> {
    let (rate, nper, pv) = (cx.num(&a[0])?, cx.num(&a[1])?, cx.num(&a[2])?);
    let (start, end) = (cx.num(&a[3])?.ceil(), cx.num(&a[4])?.floor());
    let due = cx.num(&a[5])?;
    if rate <= 0.0
        || nper <= 0.0
        || pv <= 0.0
        || start < 1.0
        || end < start
        || end > nper
        || !(due == 0.0 || due == 1.0)
    {
        return Err(ErrKind::Num.into());
    }
    cx.eng.tick((end - start) as u64 + 1)?;
    // What is paid off grows from payment to payment by the interest, which
    // also holds where the numbers leave nearly nothing to pay off.
    let early = 1.0 + rate * due;
    let p = -pv * rate / (1.0 - (1.0 + rate).powf(-nper)) / early;
    let mut total = 0.0;
    let mut per = start;
    while per <= end {
        let off = if due == 1.0 && per == 1.0 {
            p
        } else {
            p * (1.0 + rate).powf(per - 1.0 - nper)
        };
        total += if interest { p - off } else { off };
        per += 1.0;
    }
    ok(total)
}

pub const FUNCS: &[FuncDef] = &[
    func("PMT", 3, 5, ALL, |cx, a| {
        ok(pmt(
            cx.num(&a[0])?,
            cx.num(&a[1])?,
            cx.num(&a[2])?,
            opt(cx, a, 3, 0.0)?,
            due(cx, a, 4)?,
        )?)
    }),
    func("FV", 3, 5, ALL, |cx, a| {
        ok(fv(
            cx.num(&a[0])?,
            cx.num(&a[1])?,
            cx.num(&a[2])?,
            opt(cx, a, 3, 0.0)?,
            due(cx, a, 4)?,
        ))
    }),
    func("PV", 3, 5, ALL, |cx, a| {
        let (rate, nper, p) = (cx.num(&a[0])?, cx.num(&a[1])?, cx.num(&a[2])?);
        let (f, d) = (opt(cx, a, 3, 0.0)?, due(cx, a, 4)?);
        if rate == 0.0 {
            return ok(-(f + p * nper));
        }
        let g = growth(rate, nper);
        if g == 0.0 {
            return Err(ErrKind::Div0.into());
        }
        ok(-(f + p * (1.0 + rate * d) * (g - 1.0) / rate) / g)
    }),
    func("NPER", 3, 5, ALL, |cx, a| {
        let (rate, p, pv) = (cx.num(&a[0])?, cx.num(&a[1])?, cx.num(&a[2])?);
        let (f, d) = (opt(cx, a, 3, 0.0)?, due(cx, a, 4)?);
        if rate == 0.0 {
            if p == 0.0 {
                return Err(ErrKind::Num.into());
            }
            return ok(-(pv + f) / p);
        }
        let z = p * (1.0 + rate * d) / rate;
        let ratio = (z - f) / (z + pv);
        if ratio <= 0.0 || rate <= -1.0 {
            return Err(ErrKind::Num.into());
        }
        ok(ratio.ln() / (1.0 + rate).ln())
    }),
    func("RATE", 3, 6, ALL, |cx, a| {
        let (nper, p, pv) = (cx.num(&a[0])?, cx.num(&a[1])?, cx.num(&a[2])?);
        let (f, d, guess) = (opt(cx, a, 3, 0.0)?, due(cx, a, 4)?, opt(cx, a, 5, 0.1)?);
        if nper <= 0.0 {
            return Err(ErrKind::Num.into());
        }
        if guess <= -1.0 {
            return Err(ErrKind::Value.into());
        }
        if !(0.0..=10.0).contains(&guess) || nper > 1e3 {
            // Excel tries twenty times and gives up.
            return Err(super::open_question("where it may not find the rate"));
        }
        let guess = guess.min(0.5);
        let rate = solve(|r| -fv(r, nper, p, pv, d) + f, guess)?;
        if rate < -0.7 || nper > 2.0 && rate > 0.5 {
            return Err(super::open_question("where it may not find the rate"));
        }
        ok(rate)
    }),
    func("IPMT", 4, 6, ALL, |cx, a| {
        ok(ipmt(
            cx.num(&a[0])?,
            cx.num(&a[1])?,
            cx.num(&a[2])?,
            cx.num(&a[3])?,
            opt(cx, a, 4, 0.0)?,
            due(cx, a, 5)?,
        )?)
    }),
    func("PPMT", 4, 6, ALL, |cx, a| {
        let (rate, per, nper, pv) = (
            cx.num(&a[0])?,
            cx.num(&a[1])?,
            cx.num(&a[2])?,
            cx.num(&a[3])?,
        );
        let (f, d) = (opt(cx, a, 4, 0.0)?, due(cx, a, 5)?);
        ok(pmt(rate, nper, pv, f, d)? - ipmt(rate, per, nper, pv, f, d)?)
    }),
    func("CUMIPMT", 6, 6, ALL, |cx, a| cumulative(cx, a, true)),
    func("CUMPRINC", 6, 6, ALL, |cx, a| cumulative(cx, a, false)),
    func("NPV", 2, MANY, 0b1, |cx, a| {
        let rate = cx.num(&a[0])?;
        if rate == -1.0 {
            return Err(ErrKind::Div0.into());
        }
        ok(npv(rate, &cx.numbers(&a[1..])?))
    }),
    func("IRR", 1, 2, 0b10, |cx, a| {
        given(&a[..1])?;
        if matches!(a[0], Value::Text(_)) {
            return Err(ErrKind::Num.into());
        }
        let v = flows(cx, &a[0])?;
        let guess = opt(cx, a, 1, 0.1)?;
        if guess <= -1.0 {
            return Err(ErrKind::Value.into());
        }
        if !v.iter().any(|x| *x > 0.0) || !v.iter().any(|x| *x < 0.0) {
            return Err(ErrKind::Num.into());
        }
        cx.eng.tick(v.len() as u64 * 400)?;
        ok(solve(|r| npv(r, &v) * (1.0 + r), guess)?)
    }),
    func("MIRR", 3, 3, 0b110, |cx, a| {
        given(&a[..1])?;
        if matches!(a[0], Value::Text(_)) {
            return Err(ErrKind::Div0.into());
        }
        let v = flows(cx, &a[0])?;
        let (fin, re) = (cx.num(&a[1])?, cx.num(&a[2])?);
        let n = v.len() as f64;
        let neg: Vec<f64> = v.iter().map(|x| x.min(0.0)).collect();
        let pos: Vec<f64> = v.iter().map(|x| x.max(0.0)).collect();
        // Where there is nothing, nothing is divided.
        let mut pv_neg = 0.0;
        for (i, x) in neg.iter().enumerate().filter(|(_, x)| **x != 0.0) {
            pv_neg += x / (1.0 + fin).powf(i as f64);
        }
        if re == -1.0 || pv_neg.is_infinite() {
            return Err(ErrKind::Div0.into());
        }
        let fv_pos = npv(re, &pos) * (1.0 + re).powf(n);
        if pv_neg == 0.0 || fv_pos == 0.0 || n < 2.0 {
            return Err(ErrKind::Div0.into());
        }
        ok((-fv_pos / pv_neg).powf(1.0 / (n - 1.0)) - 1.0)
    }),
    func("XNPV", 3, 3, 0b001, |cx, a| {
        let rate = cx.num(&a[0])?;
        let (v, d) = dated(cx, &a[1], &a[2])?;
        if rate <= 0.0 || d.first().is_some_and(|d| *d < 1.0) {
            return Err(ErrKind::Num.into());
        }
        ok(xnpv(rate, &v, &d))
    }),
    func("XIRR", 2, 3, 0b100, |cx, a| {
        let (v, d) = dated(cx, &a[0], &a[1])?;
        // Left out, also after a comma, it is 10 %.
        let guess = match a.get(2) {
            None | Some(Value::Empty) => 0.1,
            Some(v) => cx.num(v)?,
        };
        if guess < 0.0 {
            return Err(ErrKind::Num.into());
        }
        if !v.iter().any(|x| *x > 0.0) || !v.iter().any(|x| *x < 0.0) {
            return Err(ErrKind::Num.into());
        }
        cx.eng.tick(v.len() as u64 * 400)?;
        ok(halved(solve(|r| xnpv(r, &v, &d), guess)?, guess)?)
    }),
    func("SLN", 3, 3, ALL, |cx, a| {
        let (cost, salvage, life) = (cx.num(&a[0])?, cx.num(&a[1])?, cx.num(&a[2])?);
        if life == 0.0 {
            return Err(ErrKind::Div0.into());
        }
        ok((cost - salvage) / life)
    }),
    func("SYD", 4, 4, ALL, |cx, a| {
        let (cost, salvage, life, per) = (
            cx.num(&a[0])?,
            cx.num(&a[1])?,
            cx.num(&a[2])?,
            cx.num(&a[3])?,
        );
        if salvage < 0.0 || life <= 0.0 || per <= 0.0 || per > life {
            return Err(ErrKind::Num.into());
        }
        ok((cost - salvage) * (life - per + 1.0) * 2.0 / (life * (life + 1.0)))
    }),
    func("DDB", 4, 5, ALL, |cx, a| {
        let (cost, salvage, life, period) = (
            cx.num(&a[0])?,
            cx.num(&a[1])?,
            cx.num(&a[2])?,
            cx.num(&a[3])?,
        );
        let factor = opt(cx, a, 4, 2.0)?;
        if cost < 0.0
            || salvage < 0.0
            || life <= 0.0
            || period <= 0.0
            || period > life
            || factor <= 0.0
        {
            return Err(ErrKind::Num.into());
        }
        if period.fract() != 0.0 && period > 1.0 {
            // Between two years by the power instead of one after the other.
            let rate = (factor / life).min(1.0);
            let at = |p: f64| cost * (1.0 - rate).powf(p);
            return ok((at(period - 1.0) - at(period).max(salvage)).max(0.0));
        }
        cx.eng.tick((period as u64).saturating_add(1))?;
        let mut book = cost;
        let mut dep = 0.0;
        let mut p = 0.0;
        while p < period.ceil() {
            dep = (book * factor / life).min((book - salvage).max(0.0));
            book -= dep;
            p += 1.0;
            if p > 1e6 {
                return Err(too_large());
            }
        }
        ok(dep)
    }),
    func("VDB", 5, 7, ALL, vdb),
    func("DB", 4, 5, ALL, |cx, a| {
        let (cost, salvage, life, period) = (
            cx.num(&a[0])?,
            cx.num(&a[1])?,
            cx.num(&a[2])?,
            cx.num(&a[3])?,
        );
        let period = if period > 0.0 {
            period.trunc().max(1.0)
        } else {
            period
        };
        if period > 32_767.0 {
            return Err(super::open_question("for a period this far off"));
        }
        let month = whole(opt(cx, a, 4, 12.0)?);
        if cost < 0.0
            || salvage < 0.0
            || life <= 0.0
            || period <= 0.0
            || !(1.0..=12.0).contains(&month)
            || period > life + 1.0
            || period > life && period > 1.0 && month == 12.0
            || life > 1e6
        {
            return Err(ErrKind::Num.into());
        }
        if cost == 0.0 {
            return ok(0.0);
        }
        let rate = super::math::round_half(1.0 - (salvage / cost).powf(1.0 / life), 3);
        cx.eng.tick((period as u64).saturating_add(1))?;
        let mut total = 0.0;
        let mut dep = cost * rate * month / 12.0;
        // Where the life is over within the first year, it is the last one,
        // too.
        let mut p = if life < 1.0 { 0.0 } else { 1.0 };
        while p < period {
            total += dep;
            p += 1.0;
            dep = if p > life {
                (cost - total) * rate * (12.0 - month) / 12.0
            } else {
                (cost - total) * rate
            };
        }
        ok(dep)
    }),
    func("EFFECT", 2, 2, ALL, |cx, a| {
        let (nominal, n) = (cx.num(&a[0])?, cx.num(&a[1])?.trunc());
        if nominal <= 0.0 || n < 1.0 {
            return Err(ErrKind::Num.into());
        }
        ok((1.0 + nominal / n).powf(n) - 1.0)
    }),
    func("NOMINAL", 2, 2, ALL, |cx, a| {
        let (effect, n) = (cx.num(&a[0])?, cx.num(&a[1])?.trunc());
        if effect <= 0.0 || n < 1.0 {
            return Err(ErrKind::Num.into());
        }
        ok(((1.0 + effect).powf(1.0 / n) - 1.0) * n)
    }),
    func("RRI", 3, 3, ALL, |cx, a| {
        let (nper, pv, f) = (cx.num(&a[0])?, cx.num(&a[1])?, cx.num(&a[2])?);
        if nper <= 0.0 || pv == 0.0 || f / pv < 0.0 {
            return Err(ErrKind::Num.into());
        }
        ok((f / pv).powf(1.0 / nper) - 1.0)
    }),
    func("PDURATION", 3, 3, ALL, |cx, a| {
        let (rate, pv, f) = (cx.num(&a[0])?, cx.num(&a[1])?, cx.num(&a[2])?);
        if rate <= 0.0 || pv <= 0.0 || f <= 0.0 {
            return Err(ErrKind::Num.into());
        }
        ok((f.ln() - pv.ln()) / (1.0 + rate).ln())
    }),
    func("FVSCHEDULE", 2, 2, 0b01, |cx, a| {
        let principal = cx.num(&a[0])?;
        if matches!(a[1], Value::Ref(_)) {
            cx.each(&a[1], &mut |v, _| match v {
                Value::Text(_) => Err(ErrKind::Value.into()),
                _ => Ok(()),
            })?;
        }
        let rates = cx.numbers(&a[1..])?;
        ok(rates.iter().fold(principal, |acc, r| acc * (1.0 + r)))
    }),
    func("ISPMT", 4, 4, ALL, |cx, a| {
        let (rate, per, nper, pv) = (
            cx.num(&a[0])?,
            cx.num(&a[1])?,
            cx.num(&a[2])?,
            cx.num(&a[3])?,
        );
        if nper == 0.0 {
            return Err(ErrKind::Div0.into());
        }
        ok(-pv * rate * (1.0 - per / nper))
    }),
    func("DOLLARDE", 2, 2, ALL, |cx, a| {
        let (x, frac) = (cx.num(&a[0])?, cx.num(&a[1])?.trunc());
        if frac < 0.0 {
            return Err(ErrKind::Num.into());
        }
        if frac == 0.0 {
            return Err(ErrKind::Div0.into());
        }
        let digits = 10f64.powf(frac.log10().ceil());
        ok(x.trunc() + (x - x.trunc()) * digits / frac)
    }),
    func("DOLLARFR", 2, 2, ALL, |cx, a| {
        let (x, frac) = (cx.num(&a[0])?, cx.num(&a[1])?.trunc());
        if frac < 0.0 {
            return Err(ErrKind::Num.into());
        }
        if frac == 0.0 {
            return Err(ErrKind::Div0.into());
        }
        let digits = 10f64.powf(frac.log10().ceil());
        ok(x.trunc() + (x - x.trunc()) * frac / digits)
    }),
    func("DELTA", 1, 2, ALL, |cx, a| {
        ok(f64::from(u8::from(cx.num(&a[0])? == opt(cx, a, 1, 0.0)?)))
    }),
    func("GESTEP", 1, 2, ALL, |cx, a| {
        ok(f64::from(u8::from(cx.num(&a[0])? >= opt(cx, a, 1, 0.0)?)))
    }),
    func("BITAND", 2, 2, ALL, |cx, a| bits(cx, a, |x, y| x & y)),
    func("BITOR", 2, 2, ALL, |cx, a| bits(cx, a, |x, y| x | y)),
    func("BITXOR", 2, 2, ALL, |cx, a| bits(cx, a, |x, y| x ^ y)),
];

/// Depreciation over any stretch of time, by the declining balance and, as
/// soon as that gives more, in equal parts.
fn vdb(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let (cost, salvage, life) = (cx.num(&a[0])?, cx.num(&a[1])?, cx.num(&a[2])?);
    let (start, end) = (cx.num(&a[3])?, cx.num(&a[4])?);
    let factor = opt(cx, a, 5, 2.0)?;
    let never_switch = match a.get(6) {
        None => false,
        Some(v) => cx.boolean(v)?,
    };
    if cost < 0.0
        || salvage < 0.0
        || life <= 0.0
        || start < 0.0
        || end < start
        || end > life
        || factor < 0.0
    {
        return Err(ErrKind::Num.into());
    }
    if life > 1e6 {
        return Err(too_large());
    }
    cx.eng
        .tick((end as u64).saturating_add(1).saturating_mul(2))?;
    let rate = factor / life;
    if start.fract() == 0.0 {
        let (total, _) = written_off(cost, salvage, life, rate, never_switch, start, end);
        return ok(total);
    }
    // From within a year on Excel starts anew with the book value there, and
    // years that begin there.
    let (gone, straight) = written_off(cost, salvage, life, rate, never_switch, 0.0, start);
    let book = cost - gone;
    if never_switch {
        let until = written_off(cost, salvage, life, rate, true, 0.0, end).0;
        return ok(until - gone);
    }
    if straight || (book * rate) >= book - salvage {
        return Err(super::open_question("for a part of a year that late"));
    }
    let left = life - start;
    ok(written_off(book, salvage, left, rate, false, 0.0, end - start).0)
}

/// What is written off from `start`, a whole number of years, to `end`, and
/// whether in equal parts in the end.
fn written_off(
    cost: f64,
    salvage: f64,
    life: f64,
    rate: f64,
    never_switch: bool,
    start: f64,
    end: f64,
) -> (f64, bool) {
    let mut book = cost;
    let mut total = 0.0;
    let mut p = 0.0;
    let mut equal: Option<f64> = None;
    while p < end {
        let left = (book - salvage).max(0.0);
        let declining = (book * rate).min(left);
        let dep = match equal {
            Some(e) => e,
            None if !never_switch && left / (life - p) > declining => {
                let e = left / (life - p);
                equal = Some(e);
                e
            }
            None => declining,
        };
        if p >= start {
            total += dep * (end - p).min(1.0);
        }
        book -= dep;
        p += 1.0;
    }
    (total, equal.is_some())
}

fn bits(cx: &mut Cx, a: &[Value], f: fn(u64, u64) -> u64) -> R<Value> {
    let (x, y) = (cx.num(&a[0])?, cx.num(&a[1])?);
    let max = 281_474_976_710_655.0; // 2^48 - 1
    if x < 0.0 || y < 0.0 || x > max || y > max || x.fract() != 0.0 || y.fract() != 0.0 {
        return Err(ErrKind::Num.into());
    }
    ok(f(x as u64, y as u64) as f64)
}
