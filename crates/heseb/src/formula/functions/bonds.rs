//! Securities: the days between coupons, prices, yields and depreciation by
//! the French rules.

use super::datetime::{add_months, days360, year_frac, year_length};
use super::{ALL, FuncDef, func};
use crate::date::{days_in_month, first_day, last_day, later, ymd_from_serial};
use crate::formula::ast::ErrKind;
use crate::formula::engine::R;
use crate::formula::eval::{Cx, finite};
use crate::formula::value::Value;

fn ok(n: f64) -> R<Value> {
    Ok(Value::Num(finite(n)?))
}

fn num_err<T>() -> R<T> {
    Err(ErrKind::Num.into())
}

fn day(cx: &Cx, v: &Value) -> R<f64> {
    let n = cx.num(v)?.floor();
    if !(first_day()..=last_day()).contains(&n) {
        return num_err();
    }
    Ok(n)
}

/// The same where the day before the first one counts, too.
fn day_or_none(cx: &Cx, v: &Value) -> R<f64> {
    let n = cx.num(v)?.floor();
    if n == 0.0 { Ok(n) } else { day(cx, v) }
}

/// How the days are counted: 0 and 4 with months of 30 days (the American
/// and the European way), 1 as they are, 2 and 3 with years of 360 and 365.
fn basis(cx: &Cx, v: Option<&Value>) -> R<i64> {
    let b = match v {
        Some(Value::Empty) | None => 0,
        Some(v) => cx.int_below(v)?,
    };
    if !(0..=4).contains(&b) {
        return num_err();
    }
    Ok(b)
}

fn frequency(cx: &Cx, v: &Value) -> R<f64> {
    let f = cx.num(v)?.trunc();
    if f == 1.0 || f == 2.0 || f == 4.0 {
        Ok(f)
    } else {
        num_err()
    }
}

/// The days from one date to another.
fn days(from: f64, to: f64, basis: i64) -> R<f64> {
    Ok(match basis {
        0 => days360(from, to, false)?,
        4 => days360(from, to, true)?,
        _ => to - from,
    })
}

/// The part of a year between two dates.
fn years(from: f64, to: f64, basis: i64) -> R<f64> {
    Ok(year_frac(from, to, basis)?)
}

/// The coupon `k` periods away from one. If that one is the last of its
/// month, so are all.
fn coupon(anchor: f64, k: i64, freq: f64) -> R<f64> {
    let (y, m, d) = ymd_from_serial(anchor).ok_or(ErrKind::Num)?;
    Ok(add_months(
        anchor,
        k * (12.0 / freq) as i64,
        d == days_in_month(y, m),
    )?)
}

/// The parts of a year that interest paid at the end is counted by: from
/// issue to maturity, from issue to settlement, from settlement to maturity.
/// Where days are counted as they are, Excel takes the length of a year
/// between issue and settlement for all of them.
fn parts(issue: f64, settle: f64, maturity: f64, basis: i64) -> R<[f64; 3]> {
    if basis == 1 {
        let year = year_length(issue, settle)?;
        return Ok([
            (maturity - issue) / year,
            (settle - issue) / year,
            (maturity - settle) / year,
        ]);
    }
    Ok([
        years(issue, maturity, basis)?,
        years(issue, settle, basis)?,
        years(settle, maturity, basis)?,
    ])
}

/// The coupons around the day of settlement.
struct Period {
    before: f64,
    after: f64,
    /// How many coupons are still to come.
    left: f64,
}

fn period(settle: f64, maturity: f64, freq: f64) -> R<Period> {
    let (y1, m1, _) = ymd_from_serial(settle).ok_or(ErrKind::Num)?;
    let (y2, m2, _) = ymd_from_serial(maturity).ok_or(ErrKind::Num)?;
    let months = (y2 - y1) * 12 + i64::from(m2) - i64::from(m1);
    // Close by that count, and the rest one by one.
    let mut k = (months / (12.0 / freq) as i64 - 1).max(0);
    loop {
        match coupon(maturity, -(k + 1), freq) {
            Ok(d) if d > settle => k += 1,
            Ok(_) => break,
            Err(_) => return num_err(),
        }
    }
    while k > 0 && coupon(maturity, -k, freq)? <= settle {
        k -= 1;
    }
    Ok(Period {
        before: coupon(maturity, -(k + 1), freq)?,
        after: coupon(maturity, -k, freq)?,
        left: (k + 1) as f64,
    })
}

/// The days of a whole period between coupons.
fn period_days(p: &Period, freq: f64, basis: i64) -> f64 {
    match basis {
        1 => p.after - p.before,
        3 => 365.0 / freq,
        _ => 360.0 / freq,
    }
}

/// What the coupon functions share: settlement, maturity, frequency, basis.
fn coupons(cx: &Cx, a: &[Value]) -> R<(f64, Period, f64, i64)> {
    cx.eng.tick(8)?;
    let (settle, maturity) = (day_or_none(cx, &a[0])?, day(cx, &a[1])?);
    let freq = frequency(cx, &a[2])?;
    let b = basis(cx, a.get(3))?;
    if settle >= maturity {
        return num_err();
    }
    let open = || super::open_question("for a coupon before the year 1900");
    if settle + later() == 0.0 {
        return Err(open());
    }
    let p = period(settle, maturity, freq).map_err(|_| open())?;
    Ok((settle, p, freq, b))
}

/// What is needed to price a security with coupons.
struct Terms {
    /// The coupon paid at each date, for 100.
    coupon: f64,
    redemption: f64,
    freq: f64,
    /// The share of the running period that is still to come.
    ahead: f64,
    /// The share that is over.
    over: f64,
    left: f64,
}

impl Terms {
    fn new(
        settle: f64,
        maturity: f64,
        rate: f64,
        redemption: f64,
        freq: f64,
        basis: i64,
    ) -> R<Self> {
        let p = period(settle, maturity, freq)?;
        let whole = period_days(&p, freq, basis);
        let over = days(p.before, settle, basis)?;
        Ok(Self {
            coupon: 100.0 * rate / freq,
            redemption,
            freq,
            // What is not over, also where the days until the next coupon
            // are others.
            ahead: (whole - over) / whole,
            over: over / whole,
            left: p.left,
        })
    }

    fn price(&self, yld: f64) -> f64 {
        let accrued = self.coupon * self.over;
        let y = yld / self.freq;
        if self.left == 1.0 {
            return (self.coupon + self.redemption) / (1.0 + self.ahead * y) - accrued;
        }
        let v = 1.0 / (1.0 + y);
        let first = v.powf(self.ahead);
        // A geometric row of coupons.
        let row = if y == 0.0 {
            self.left
        } else {
            (1.0 - v.powf(self.left)) / (1.0 - v)
        };
        self.coupon * first * row + self.redemption * first * v.powf(self.left - 1.0) - accrued
    }

    /// The yield at a price; the price falls as the yield grows.
    fn yield_at(&self, price: f64) -> R<f64> {
        if self.left == 1.0 {
            let full = price + self.coupon * self.over;
            return Ok(((self.coupon + self.redemption) / full - 1.0) / self.ahead * self.freq);
        }
        solve(self.freq, price, |y| self.price(y))
    }
}

/// The yield at which a price is reached; prices fall as the yield grows.
fn solve(freq: f64, price: f64, at: impl Fn(f64) -> f64) -> R<f64> {
    let (mut lo, mut hi) = (-0.999_999 * freq, 1.0);
    while at(hi) > price {
        hi *= 2.0;
        if hi > 1e12 {
            return num_err();
        }
    }
    if at(lo) < price {
        return num_err();
    }
    for _ in 0..200 {
        let mid = f64::midpoint(lo, hi);
        if mid == lo || mid == hi {
            break;
        }
        if at(mid) > price {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Ok(f64::midpoint(lo, hi))
}

/// Settlement and maturity, in that order.
fn dates(cx: &Cx, a: &[Value]) -> R<(f64, f64)> {
    let (s, m) = (day(cx, &a[0])?, day(cx, &a[1])?);
    if s >= m {
        return num_err();
    }
    Ok((s, m))
}

/// The same for papers without coupons, where the first date may be none.
fn plain_dates(cx: &Cx, a: &[Value]) -> R<(f64, f64)> {
    let (s, m) = (day_or_none(cx, &a[0])?, day(cx, &a[1])?);
    if s >= m {
        return num_err();
    }
    Ok((s, m))
}

/// Refuses yields so high that Excel gives up at some point.
fn sane(yld: f64, limit: f64) -> R<f64> {
    if yld > limit {
        return Err(super::open_question("for a yield this high"));
    }
    Ok(yld)
}

fn duration(cx: &Cx, a: &[Value], modified: bool) -> R<Value> {
    let (settle, maturity) = dates(cx, a)?;
    let (rate, yld) = (cx.num(&a[2])?, cx.num(&a[3])?);
    let freq = frequency(cx, &a[4])?;
    if rate < 0.0 || yld < 0.0 {
        return num_err();
    }
    sane(yld, 1e4)?;
    let t = Terms::new(settle, maturity, rate, 100.0, freq, basis(cx, a.get(5))?)?;
    let v = 1.0 / (1.0 + yld / freq);
    let (mut weighted, mut total) = (0.0, 0.0);
    let mut k = 0.0;
    cx.eng.tick(t.left as u64 + 1)?;
    while k < t.left {
        let when = k + t.ahead;
        let mut flow = t.coupon;
        if k == t.left - 1.0 {
            flow += 100.0;
        }
        let worth = flow * v.powf(when);
        weighted += worth * when;
        total += worth;
        k += 1.0;
    }
    let d = weighted / total / freq;
    ok(if modified { d * v } else { d })
}

/// How many periods lie between two dates, counted by the coupons around an
/// anchor. Whole periods count as one.
fn periods(cx: &Cx, anchor: f64, from: f64, to: f64, freq: f64, basis: i64) -> R<f64> {
    count_periods(cx, anchor, from, to, freq, basis, true)
}

/// The same with the days of all periods, also of the whole ones, by the
/// length of a period: 184 of 180 days are more than one.
fn by_days(cx: &Cx, anchor: f64, from: f64, to: f64, freq: f64, basis: i64) -> R<f64> {
    count_periods(cx, anchor, from, to, freq, basis, false)
}

/// How many periods the last coupon at or before a day is after an anchor.
fn place_of(anchor: f64, day: f64, freq: f64) -> R<i64> {
    let months = (12.0 / freq) as i64;
    let (y1, m1, _) = ymd_from_serial(anchor).ok_or(ErrKind::Num)?;
    let (y2, m2, _) = ymd_from_serial(day).ok_or(ErrKind::Num)?;
    let apart = (y2 - y1) * 12 + i64::from(m2) - i64::from(m1);
    let mut k = apart.div_euclid(months);
    while coupon(anchor, k, freq)? > day {
        k -= 1;
    }
    while coupon(anchor, k + 1, freq)? <= day {
        k += 1;
    }
    Ok(k)
}

fn count_periods(
    cx: &Cx,
    anchor: f64,
    from: f64,
    to: f64,
    freq: f64,
    basis: i64,
    ones: bool,
) -> R<f64> {
    if to <= from {
        return Ok(0.0);
    }
    let mut k = place_of(anchor, from, freq)?;
    let mut sum = 0.0;
    loop {
        let (start, end) = (coupon(anchor, k, freq)?, coupon(anchor, k + 1, freq)?);
        if start >= to {
            return Ok(sum);
        }
        cx.eng.tick(4)?;
        let whole = match basis {
            1 => end - start,
            3 => 365.0 / freq,
            _ => 360.0 / freq,
        };
        if ones && from <= start && end <= to {
            sum += 1.0;
        } else {
            sum += days(from.max(start), to.min(end), basis)? / whole;
        }
        k += 1;
    }
}

fn accrued(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let (issue, first, settle) = (day(cx, &a[0])?, day(cx, &a[1])?, day(cx, &a[2])?);
    let rate = cx.num(&a[3])?;
    let par = match &a[4] {
        Value::Empty => 1000.0,
        v => cx.num(v)?,
    };
    let freq = frequency(cx, &a[5])?;
    let b = basis(cx, a.get(6))?;
    let from_issue = match a.get(7) {
        None | Some(Value::Empty) => true,
        Some(v) => cx.boolean(v)?,
    };
    if rate <= 0.0 || par <= 0.0 || issue >= settle || issue < 1.0 {
        return num_err();
    }
    let each = par * rate / freq;
    // The period before the first coupon is the measure of them all.
    let before = || {
        coupon(first, -1, freq)
            .map_err(|_| super::open_question("for a coupon before the year 1900"))
    };
    let whole = match b {
        1 => first - before()?,
        3 => 365.0 / freq,
        _ => 360.0 / freq,
    };
    if !from_issue {
        // From the start of that period on, all days at once.
        let start = issue.max(before()?);
        if settle < start {
            return Err(super::open_question(
                "for a settlement before the period of the first coupon",
            ));
        }
        return ok(each * days(start, settle, b)? / whole);
    }
    // The coupon at or before the issue, and those after it.
    let mut k = place_of(first, issue, freq)?;
    if coupon(first, k + 1, freq)? > settle {
        return ok(each * days(issue, settle, b)? / whole);
    }
    let mut sum = 0.0;
    let start = coupon(first, k, freq)?;
    if start < issue {
        k += 1;
        let end = coupon(first, k, freq)?;
        sum += match b {
            // The European way, whichever is asked for, and for that one
            // also measured by it.
            0 => days360(issue, end, true)? / whole,
            4 => days360(issue, end, true)? / days360(start, end, true)?,
            _ => (end - issue) / whole,
        };
    }
    loop {
        cx.eng.tick(4)?;
        let (start, end) = (coupon(first, k, freq)?, coupon(first, k + 1, freq)?);
        if end > settle {
            return ok(each * (sum + days(start, settle, b)? / whole));
        }
        sum += 1.0;
        k += 1;
    }
}

// ---- an odd first period

struct OddFirst {
    /// Periods from issue to the first coupon and to settlement, and from
    /// settlement to the first coupon.
    whole: f64,
    over: f64,
    ahead: f64,
    /// The coupons after the first one.
    left: f64,
    coupon: f64,
    freq: f64,
}

impl OddFirst {
    /// `a`: settlement, maturity, issue, first coupon, rate, then frequency
    /// and basis as the eighth and the ninth.
    fn new(cx: &Cx, a: &[Value]) -> R<Self> {
        let (settle, maturity) = dates(cx, a)?;
        let (issue, first) = (day(cx, &a[2])?, day(cx, &a[3])?);
        let rate = cx.num(&a[4])?;
        let freq = frequency(cx, &a[7])?;
        let b = basis(cx, a.get(8))?;
        if rate < 0.0 || issue >= settle || settle >= first || first >= maturity {
            return num_err();
        }
        // The period that ends with the first coupon, and the coupons after it.
        let p = period(first - 1.0, maturity, freq)?;
        let at_end = |n: f64| ymd_from_serial(n).is_some_and(|(y, m, d)| d == days_in_month(y, m));
        if p.after != first {
            return num_err();
        }
        // Counted from a last day of February the coupons before it lie on
        // other days than counted from the end of the term.
        if at_end(first) != at_end(maturity) {
            return Err(super::open_question(
                "when the first coupon is not in line with the others",
            ));
        }
        let o = Self {
            whole: periods(cx, maturity, issue, first, freq, b)?,
            over: by_days(cx, maturity, issue, settle, freq, b)?,
            ahead: periods(cx, maturity, settle, first, freq, b)?,
            left: p.left - 1.0,
            coupon: 100.0 * rate / freq,
            freq,
        };
        // Months of 30 days can count one day twice or not at all, and then
        // it depends on the side from which the days are counted.
        if (b == 0 || b == 4) && (o.whole - o.over - o.ahead).abs() > 1e-9 {
            return Err(super::open_question("for days at the end of these months"));
        }
        Ok(o)
    }

    fn price(&self, yld: f64, redemption: f64) -> f64 {
        let y = yld / self.freq;
        let v = 1.0 / (1.0 + y);
        let row = if y == 0.0 {
            self.left
        } else {
            (1.0 - v.powf(self.left)) / y
        };
        v.powf(self.ahead) * (self.coupon * (self.whole + row) + redemption * v.powf(self.left))
            - self.coupon * self.over
    }
}

// ---- an odd last period

struct OddLast {
    /// Periods from the last coupon to maturity, to settlement, and from
    /// settlement to maturity.
    whole: f64,
    over: f64,
    ahead: f64,
    coupon: f64,
    freq: f64,
}

fn odd_last(cx: &Cx, a: &[Value]) -> R<OddLast> {
    let (settle, maturity) = dates(cx, a)?;
    let last = day(cx, &a[2])?;
    let rate = cx.num(&a[3])?;
    let freq = frequency(cx, &a[6])?;
    // Years of 360 or 365 days make no difference here.
    let b = match basis(cx, a.get(7))? {
        2 | 3 => 1,
        b => b,
    };
    if rate < 0.0 || last >= settle {
        return num_err();
    }
    if last + later() < 30.0 {
        return num_err();
    }
    if last + later() < 290.0 {
        return Err(super::open_question("for a coupon before the year 1900"));
    }
    // From the last day of a month Excel counts in a way of its own.
    if ymd_from_serial(last).is_none_or(|(y, m, d)| d == days_in_month(y, m)) {
        return Err(super::open_question(
            "when the last coupon is on the last day of a month",
        ));
    }
    let whole = periods(cx, last, last, maturity, freq, b)?;
    let over = periods(cx, last, last, settle, freq, b)?;
    Ok(OddLast {
        whole,
        over,
        ahead: periods(cx, last, settle, maturity, freq, b)?,
        coupon: 100.0 * rate / freq,
        freq,
    })
}

// ---- treasury bills

/// The days of a bill, which runs for a year at the most.
fn bill(cx: &Cx, a: &[Value]) -> R<f64> {
    let (settle, maturity) = dates(cx, a)?;
    if maturity > add_months(settle, 12, false)? {
        return num_err();
    }
    Ok(maturity - settle)
}

// ---- depreciation by the French rules

struct Asset {
    cost: f64,
    salvage: f64,
    period: f64,
    rate: f64,
    /// The part of a year before the end of the first period.
    first: f64,
}

fn asset(cx: &Cx, a: &[Value]) -> R<Asset> {
    let cost = cx.num(&a[0])?;
    let (bought, first) = (day_or_none(cx, &a[1])?, day(cx, &a[2])?);
    let (salvage, period, rate) = (cx.num(&a[3])?, cx.num(&a[4])?, cx.num(&a[5])?);
    if period > 0.0 && period < 1.0 {
        return Err(super::open_question("for a part of the first year"));
    }
    let period = period.trunc();
    let b = basis(cx, a.get(6))?;
    if cost <= 0.0
        || salvage < 0.0
        || salvage > cost
        || period < 0.0
        || rate <= 0.0
        || bought > first
        || b == 2
    {
        return num_err();
    }
    Ok(Asset {
        cost,
        salvage,
        period,
        rate,
        first: years(bought, first, b)?,
    })
}

fn amor_linear(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let a = asset(cx, a)?;
    let each = a.cost * a.rate;
    let first = each * a.first;
    let whole = a.cost - a.salvage;
    let full = ((whole - first) / each).trunc();
    ok(if a.period == 0.0 {
        first.min(whole)
    } else if a.period <= full {
        each
    } else if a.period == full + 1.0 {
        (whole - each * full - first).max(0.0)
    } else {
        0.0
    })
}

fn amor_degressive(cx: &mut Cx, a: &[Value]) -> R<Value> {
    let a = asset(cx, a)?;
    let life = 1.0 / a.rate;
    // Excel's documentation names these lives as ones without a result.
    if life < 3.0 || life > 4.0 && life < 5.0 {
        return num_err();
    }
    let factor = if life <= 4.0 {
        1.5
    } else if life <= 6.0 {
        2.0
    } else {
        2.5
    };
    let rate = a.rate * factor;
    let round = |x: f64| super::math::round_half(x, 0);
    let whole = a.cost - a.salvage;
    let each = round(a.first * rate * a.cost);
    if each >= whole {
        // All is gone at once, and still there is a second time.
        return ok(match a.period {
            0.0 => whole,
            1.0 => round(rate * a.salvage),
            _ => 0.0,
        });
    }
    let mut each = each;
    let mut book = a.cost - each;
    let mut rest = book - a.salvage;
    let mut n = 0.0;
    while n < a.period {
        cx.eng.tick(1)?;
        each = round(rate * book);
        rest -= each;
        if rest < 0.0 {
            // The last two years take half of what is left each.
            return ok(if a.period - n <= 1.0 {
                round(book * 0.5)
            } else {
                0.0
            });
        }
        book -= each;
        if each == 0.0 {
            break;
        }
        n += 1.0;
    }
    ok(each)
}

pub const FUNCS: &[FuncDef] = &[
    func("COUPPCD", 3, 4, ALL, |cx, a| ok(coupons(cx, a)?.1.before)),
    func("COUPNCD", 3, 4, ALL, |cx, a| ok(coupons(cx, a)?.1.after)),
    func("COUPNUM", 3, 4, ALL, |cx, a| {
        let (settle, maturity) = dates(cx, a)?;
        let freq = frequency(cx, &a[2])?;
        basis(cx, a.get(3))?;
        let p = period(settle, maturity, freq)?;
        // The coupon before has to be a day there is.
        if p.before < 0.0 {
            return num_err();
        }
        ok(p.left)
    }),
    func("COUPDAYS", 3, 4, ALL, |cx, a| {
        let (_, p, f, b) = coupons(cx, a)?;
        ok(period_days(&p, f, b))
    }),
    func("COUPDAYBS", 3, 4, ALL, |cx, a| {
        let (settle, p, _, b) = coupons(cx, a)?;
        ok(days(p.before, settle, b)?)
    }),
    func("COUPDAYSNC", 3, 4, ALL, |cx, a| {
        let (settle, p, f, b) = coupons(cx, a)?;
        ok(match b {
            0 | 4 => period_days(&p, f, b) - days(p.before, settle, b)?,
            _ => p.after - settle,
        })
    }),
    func("PRICE", 6, 7, ALL, |cx, a| {
        let (s, m) = dates(cx, a)?;
        let (rate, yld, red) = (cx.num(&a[2])?, cx.num(&a[3])?, cx.num(&a[4])?);
        let f = frequency(cx, &a[5])?;
        if rate < 0.0 || yld < 0.0 || red <= 0.0 {
            return num_err();
        }
        sane(yld, 1e4)?;
        ok(Terms::new(s, m, rate, red, f, basis(cx, a.get(6))?)?.price(yld))
    }),
    func("YIELD", 6, 7, ALL, |cx, a| {
        let (s, m) = dates(cx, a)?;
        let (rate, price, red) = (cx.num(&a[2])?, cx.num(&a[3])?, cx.num(&a[4])?);
        let f = frequency(cx, &a[5])?;
        if rate < 0.0 || price <= 0.0 || red <= 0.0 {
            return num_err();
        }
        cx.eng.tick(500)?;
        let terms = Terms::new(s, m, rate, red, f, basis(cx, a.get(6))?)?;
        ok(sane(terms.yield_at(price)?, 6.0)?)
    }),
    func("DURATION", 5, 6, ALL, |cx, a| duration(cx, a, false)),
    func("MDURATION", 5, 6, ALL, |cx, a| duration(cx, a, true)),
    func("ACCRINT", 6, 8, ALL, accrued),
    func("ACCRINTM", 4, 5, ALL, |cx, a| {
        let (issue, settle) = plain_dates(cx, a)?;
        let rate = cx.num(&a[2])?;
        let par = match &a[3] {
            Value::Empty => 1000.0,
            v => cx.num(v)?,
        };
        if rate <= 0.0 || par <= 0.0 {
            return num_err();
        }
        ok(par * rate * years(issue, settle, basis(cx, a.get(4))?)?)
    }),
    func("DISC", 4, 5, ALL, |cx, a| {
        let (s, m) = plain_dates(cx, a)?;
        let (price, red) = (cx.num(&a[2])?, cx.num(&a[3])?);
        if price <= 0.0 || red <= 0.0 {
            return num_err();
        }
        ok((red - price) / red / years(s, m, basis(cx, a.get(4))?)?)
    }),
    func("INTRATE", 4, 5, ALL, |cx, a| {
        let (s, m) = plain_dates(cx, a)?;
        let (paid, red) = (cx.num(&a[2])?, cx.num(&a[3])?);
        if paid <= 0.0 || red <= 0.0 {
            return num_err();
        }
        ok((red - paid) / paid / years(s, m, basis(cx, a.get(4))?)?)
    }),
    func("RECEIVED", 4, 5, ALL, |cx, a| {
        let (s, m) = plain_dates(cx, a)?;
        let (paid, disc) = (cx.num(&a[2])?, cx.num(&a[3])?);
        let left = 1.0 - disc * years(s, m, basis(cx, a.get(4))?)?;
        if paid <= 0.0 || disc <= 0.0 || left <= 0.0 {
            return num_err();
        }
        ok(paid / left)
    }),
    func("PRICEDISC", 4, 5, ALL, |cx, a| {
        let (s, m) = plain_dates(cx, a)?;
        let (disc, red) = (cx.num(&a[2])?, cx.num(&a[3])?);
        if disc <= 0.0 || red <= 0.0 {
            return num_err();
        }
        ok(red - disc * red * years(s, m, basis(cx, a.get(4))?)?)
    }),
    func("YIELDDISC", 4, 5, ALL, |cx, a| {
        let (s, m) = plain_dates(cx, a)?;
        let (price, red) = (cx.num(&a[2])?, cx.num(&a[3])?);
        if price <= 0.0 || red <= 0.0 {
            return num_err();
        }
        ok((red - price) / price / years(s, m, basis(cx, a.get(4))?)?)
    }),
    func("PRICEMAT", 5, 6, ALL, |cx, a| {
        let (s, m) = dates(cx, a)?;
        let issue = day_or_none(cx, &a[2])?;
        let (rate, yld) = (cx.num(&a[3])?, cx.num(&a[4])?);
        let b = basis(cx, a.get(5))?;
        if rate < 0.0 || yld < 0.0 || issue > s {
            return num_err();
        }
        let [all, before, after] = parts(issue, s, m, b)?;
        let full = 100.0 + all * rate * 100.0;
        ok(full / (1.0 + after * yld) - before * rate * 100.0)
    }),
    func("YIELDMAT", 5, 6, ALL, |cx, a| {
        let (s, m) = dates(cx, a)?;
        let issue = day_or_none(cx, &a[2])?;
        let (rate, price) = (cx.num(&a[3])?, cx.num(&a[4])?);
        let b = basis(cx, a.get(5))?;
        if rate < 0.0 || price <= 0.0 || issue > s {
            return num_err();
        }
        let [all, before, after] = parts(issue, s, m, b)?;
        let full = 1.0 + all * rate;
        let paid = price / 100.0 + before * rate;
        ok((full / paid - 1.0) / after)
    }),
    func("ODDFPRICE", 8, 9, ALL, |cx, a| {
        let o = OddFirst::new(cx, a)?;
        let (yld, red) = (cx.num(&a[5])?, cx.num(&a[6])?);
        if yld < 0.0 || red <= 0.0 {
            return num_err();
        }
        ok(o.price(yld, red))
    }),
    func("ODDFYIELD", 8, 9, ALL, |cx, a| {
        let o = OddFirst::new(cx, a)?;
        let (price, red) = (cx.num(&a[5])?, cx.num(&a[6])?);
        if price <= 0.0 || red <= 0.0 {
            return num_err();
        }
        let yld = solve(o.freq, price, |y| o.price(y, red))?;
        ok(sane(yld, 10.0)?)
    }),
    func("ODDLPRICE", 7, 8, ALL, |cx, a| {
        let o = odd_last(cx, a)?;
        let (yld, red) = (cx.num(&a[4])?, cx.num(&a[5])?);
        if yld < 0.0 || red <= 0.0 {
            return num_err();
        }
        ok((red + o.whole * o.coupon) / (1.0 + o.ahead * yld / o.freq) - o.over * o.coupon)
    }),
    func("ODDLYIELD", 7, 8, ALL, |cx, a| {
        let o = odd_last(cx, a)?;
        let (price, red) = (cx.num(&a[4])?, cx.num(&a[5])?);
        if price <= 0.0 || red <= 0.0 {
            return num_err();
        }
        let paid = price + o.over * o.coupon;
        ok(((red + o.whole * o.coupon) / paid - 1.0) * o.freq / o.ahead)
    }),
    func("TBILLPRICE", 3, 3, ALL, |cx, a| {
        let (d, disc) = (bill(cx, a)?, cx.num(&a[2])?);
        let price = 100.0 * (1.0 - disc * d / 360.0);
        if disc <= 0.0 || price < 0.0 {
            return num_err();
        }
        ok(price)
    }),
    func("TBILLYIELD", 3, 3, ALL, |cx, a| {
        let (d, price) = (bill(cx, a)?, cx.num(&a[2])?);
        if price <= 0.0 {
            return num_err();
        }
        ok((100.0 - price) / price * 360.0 / d)
    }),
    func("TBILLEQ", 3, 3, ALL, |cx, a| {
        let (d, disc) = (bill(cx, a)?, cx.num(&a[2])?);
        let price = 1.0 - disc * d / 360.0;
        if disc <= 0.0 || price <= 0.0 {
            return num_err();
        }
        if d <= 182.0 {
            return ok(365.0 * disc / (360.0 - disc * d));
        }
        // Over half a year with interest in between.
        let t = d / if d == 366.0 { 366.0 } else { 365.0 };
        let root = (t * t - (2.0 * t - 1.0) * (1.0 - 1.0 / price)).sqrt();
        ok(2.0 * (root - t) / (2.0 * t - 1.0))
    }),
    func("AMORLINC", 6, 7, ALL, amor_linear),
    func("AMORDEGRC", 6, 7, ALL, amor_degressive),
];
