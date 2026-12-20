//! Dates and times.

use super::{ALL, FuncDef, func};
use crate::date::{
    self, days_in_month, hms_from_serial, serial_from_loose, serial_from_ymd, weekday,
    ymd_from_serial,
};
use crate::formula::ast::ErrKind;
use crate::formula::engine::{R, Stop};
use crate::formula::eval::Cx;
use crate::formula::value::Value;
use crate::formula::written::{self, Written};

fn ok(n: f64) -> R<Value> {
    Ok(Value::Num(n))
}

/// A day from an argument: a serial number without its time of day.
fn day(cx: &Cx, v: &Value) -> R<f64> {
    let n = cx.num(v)?.floor();
    if !(0.0..=date::last_day()).contains(&n) {
        return Err(ErrKind::Num.into());
    }
    Ok(n)
}

/// A day for the functions that round times to whole seconds first, so that
/// the last half second belongs to the next day.
fn near_day(cx: &Cx, v: &Value) -> R<f64> {
    let n = cx.num(v)?;
    day(
        cx,
        &Value::Num(if n > 0.0 { n + 0.5 / 86_400.0 } else { n }),
    )
}

fn ymd(cx: &Cx, v: &Value) -> R<(i64, u32, u32)> {
    let n = near_day(cx, v)?;
    ymd_from_serial(n).ok_or(Stop::Err(ErrKind::Num))
}

fn hms(cx: &Cx, v: &Value) -> R<(u32, u32, u32)> {
    let n = cx.num(v)?;
    if !(0.0..=date::last_day() + 1.0).contains(&n) {
        return Err(ErrKind::Num.into());
    }
    let (h, m, s, _) = hms_from_serial(n);
    Ok((h, m, s))
}

/// The day a number of months after a date, kept inside the month.
pub fn add_months(serial: f64, months: i64, to_end: bool) -> Result<f64, ErrKind> {
    let (y, m, d) = ymd_from_serial(serial).ok_or(ErrKind::Num)?;
    let total = y * 12 + i64::from(m) - 1 + months;
    let (ny, nm) = (total.div_euclid(12), total.rem_euclid(12) as u32 + 1);
    if !(1900..=9999).contains(&ny) {
        return Err(ErrKind::Num);
    }
    let last = days_in_month(ny, nm);
    let nd = if to_end { last } else { d.min(last) };
    // The day 0 of January 1900 is the day before the first of a month.
    let first = serial_from_ymd(ny, nm, 1).ok_or(ErrKind::Num)?;
    if nd == 0 {
        return Ok(first - 1.0);
    }
    serial_from_ymd(ny, nm, nd).ok_or(ErrKind::Num)
}

/// Which days of the week are free, from Monday.
fn weekend(cx: &Cx, v: Option<&Value>) -> R<[bool; 7]> {
    let v = match v {
        Some(Value::Empty) | None => return Ok([false, false, false, false, false, true, true]),
        Some(v) => cx.scalar(v)?,
    };
    if let Value::Text(s) = &v {
        if s.len() != 7 || !s.bytes().all(|b| b == b'0' || b == b'1') || !s.contains('0') {
            return Err(ErrKind::Value.into());
        }
        let mut out = [false; 7];
        for (i, b) in s.bytes().enumerate() {
            out[i] = b == b'1';
        }
        return Ok(out);
    }
    let code = cx.int_cut(&v)?;
    let mut out = [false; 7];
    match code {
        // 1 is Saturday and Sunday, 2 Sunday and Monday, and so on.
        1..=7 => {
            let first = ((code + 4) % 7) as usize;
            out[first] = true;
            out[(first + 1) % 7] = true;
        }
        // 11 is Sunday only, 12 Monday only, and so on.
        11..=17 => out[((code - 11 + 6) % 7) as usize] = true,
        _ => return Err(ErrKind::Num.into()),
    }
    Ok(out)
}

/// Monday is 0.
fn monday_based(serial: f64) -> usize {
    ((weekday(serial) + 6) % 7) as usize
}

fn holidays(cx: &Cx, v: Option<&Value>) -> R<Vec<f64>> {
    let mut out = Vec::new();
    if let Some(v) = v {
        match v {
            Value::Ref(_) | Value::Bool(_) => cx.each(v, &mut |v, _| match v {
                Value::Text(_) | Value::Bool(_) => Err(ErrKind::Value.into()),
                _ => Ok(()),
            })?,
            _ => {}
        }
        let mut days = Vec::new();
        if matches!(v, Value::Array(_)) {
            cx.each(v, &mut |v, _| {
                days.push(crate::formula::eval::to_num(v)?);
                Ok(())
            })?;
        } else {
            if date::later() > 0.0 && matches!(v, Value::Text(_)) {
                let why = "for a holiday given as a text where days count from 1904";
                return Err(super::open_question(why));
            }
            days = cx.numbers(std::slice::from_ref(v))?;
        }
        for n in days {
            let n = n.floor();
            if !(0.0..=date::last_day()).contains(&n) {
                return Err(ErrKind::Num.into());
            }
            out.push(n);
        }
    }
    out.sort_by(f64::total_cmp);
    out.dedup();
    Ok(out)
}

fn network_days(start: f64, end: f64, free: &[bool; 7], holidays: &[f64], one: bool) -> f64 {
    let (lo, hi, sign) = if start <= end {
        (start, end, 1.0)
    } else {
        (end, start, -1.0)
    };
    let total = hi - lo + 1.0;
    let per_week = free.iter().filter(|f| !**f).count() as f64;
    let weeks = (total / 7.0).floor();
    let mut count = weeks * per_week;
    let mut d = lo + weeks * 7.0;
    while d <= hi {
        if !free[monday_based(d)] {
            count += 1.0;
        }
        d += 1.0;
    }
    for h in holidays {
        // Whatever days are free, for a single number Excel only looks
        // whether it lies from Monday to Friday. With a cell or a list it
        // does better, and so does WORKDAY.INTL.
        let day = monday_based(*h);
        let counts = if one { day < 5 } else { !free[day] };
        if *h >= lo && *h <= hi && counts {
            count -= 1.0;
        }
    }
    sign * count
}

fn work_day(cx: &Cx, start: f64, days: i64, free: &[bool; 7], holidays: &[f64]) -> R<f64> {
    if days.unsigned_abs() > 4_000_000 {
        return Err(ErrKind::Num.into());
    }
    let step = if days >= 0 { 1.0 } else { -1.0 };
    let mut left = days.unsigned_abs();
    let mut d = start;
    cx.eng.tick(left * 2 + 1)?;
    while left > 0 {
        d += step;
        if !(0.0..=date::last_day()).contains(&d) {
            return Err(ErrKind::Num.into());
        }
        if !free[monday_based(d)] && holidays.binary_search_by(|h| h.total_cmp(&d)).is_err() {
            left -= 1;
        }
    }
    Ok(d)
}

pub fn days360(start: f64, end: f64, european: bool) -> Result<f64, ErrKind> {
    let (y1, m1, mut d1) = ymd_from_serial(start).ok_or(ErrKind::Num)?;
    let (y2, m2, mut d2) = ymd_from_serial(end).ok_or(ErrKind::Num)?;
    if european {
        d1 = d1.min(30);
        d2 = d2.min(30);
    } else {
        let last1 = d1 == days_in_month(y1, m1);
        let last2 = d2 == days_in_month(y2, m2);
        if m1 == 2 && last1 {
            if m2 == 2 && last2 {
                d2 = 30;
            }
            d1 = 30;
        }
        if d2 == 31 && d1 >= 30 {
            d2 = 30;
        }
        if d1 == 31 {
            d1 = 30;
        }
    }
    Ok(
        ((y2 - y1) * 360 + (i64::from(m2) - i64::from(m1)) * 30 + i64::from(d2) - i64::from(d1))
            as f64,
    )
}

/// How long a year between two dates is, where days are counted as they are.
pub fn year_length(a: f64, b: f64) -> Result<f64, ErrKind> {
    let (y1, m1, d1) = ymd_from_serial(a).ok_or(ErrKind::Num)?;
    let (y2, m2, d2) = ymd_from_serial(b).ok_or(ErrKind::Num)?;
    // Within one year after the start: a leap day in between makes it 366.
    let within_a_year = y1 == y2 || (y2 == y1 + 1 && (m2, d2) <= (m1, d1));
    Ok(if within_a_year {
        let leap_day = |y: i64| serial_from_ymd(y, 2, 29).filter(|_| date::is_leap(y));
        let has = [y1, y2]
            .iter()
            .any(|y| leap_day(*y).is_some_and(|l| l >= a && l <= b));
        if has || (y1 == y2 && date::is_leap(y1)) {
            366.0
        } else {
            365.0
        }
    } else {
        let years = y2 - y1 + 1;
        let leap_before = |y: i64| (y - 1) / 4 - (y - 1) / 100 + (y - 1) / 400;
        let leap = leap_before(y2 + 1) - leap_before(y1);
        (years * 365 + leap) as f64 / years as f64
    })
}

pub fn year_frac(start: f64, end: f64, basis: i64) -> Result<f64, ErrKind> {
    let (a, b) = if start <= end {
        (start, end)
    } else {
        (end, start)
    };
    match basis {
        0 => Ok(days360(a, b, false)? / 360.0),
        2 => Ok((b - a) / 360.0),
        3 => Ok((b - a) / 365.0),
        4 => Ok(days360(a, b, true)? / 360.0),
        1 => Ok((b - a) / year_length(a, b)?),
        _ => Err(ErrKind::Num),
    }
}

fn week_start(kind: i64) -> Result<u32, ErrKind> {
    // The day a week starts on, with Sunday as 0.
    match kind {
        1 | 17 => Ok(0),
        2 | 11 => Ok(1),
        12..=16 => Ok((kind - 10) as u32),
        _ => Err(ErrKind::Num),
    }
}

fn iso_week(serial: f64) -> Result<f64, ErrKind> {
    let thursday = serial - monday_based(serial) as f64 + 3.0;
    let (y, _, _) = ymd_from_serial(thursday).ok_or(ErrKind::Num)?;
    let jan1 = serial_from_ymd(y, 1, 1).ok_or(ErrKind::Num)?;
    Ok(((thursday - jan1) / 7.0).floor() + 1.0)
}

/// The month and the day of a text such as `March 1`. Excel adds this year,
/// which changes neither.
fn without_year(v: &Value) -> Option<(u32, u32)> {
    match v {
        Value::Text(s) => written::month_and_day(s),
        _ => None,
    }
}

/// The date and the time that a text says.
fn written(s: &str) -> R<f64> {
    match written::read(s) {
        Written::Is(n) => Ok(n),
        Written::No => Err(ErrKind::Value.into()),
        Written::Unsure => Err(super::open_question("for a date written like this")),
    }
}

pub const FUNCS: &[FuncDef] = &[
    func("DATE", 3, 3, ALL, |cx, a| {
        let (y, m, d) = (cx.int(&a[0])?, cx.int(&a[1])?, cx.int(&a[2])?);
        // Excel counts the days with 16 bits, and takes the most for more.
        let d = if (-32_768..=32_767).contains(&d) {
            d
        } else {
            32_767
        };
        if !(0..=9999).contains(&y) || m > 32_766 || m < -32_768 {
            return Err(ErrKind::Num.into());
        }
        ok(serial_from_loose(y, m, d).ok_or(ErrKind::Num)?)
    }),
    func("TIME", 3, 3, ALL, |cx, a| {
        let (h, m, s) = (cx.int(&a[0])?, cx.int(&a[1])?, cx.int(&a[2])?);
        if h.abs() > 32_767 || m.abs() > 32_767 || s.abs() > 32_767 {
            return Err(ErrKind::Num.into());
        }
        let secs = h * 3600 + m * 60 + s;
        if secs < 0 {
            return Err(ErrKind::Num.into());
        }
        ok((secs % 86_400) as f64 / 86_400.0)
    }),
    func("YEAR", 1, 1, ALL, |cx, a| ok(ymd(cx, &a[0])?.0 as f64)),
    func("MONTH", 1, 1, ALL, |cx, a| {
        ok(f64::from(match without_year(&a[0]) {
            Some((m, _)) => m,
            None => ymd(cx, &a[0])?.1,
        }))
    }),
    func("DAY", 1, 1, ALL, |cx, a| {
        ok(f64::from(match without_year(&a[0]) {
            Some((_, d)) => d,
            None => ymd(cx, &a[0])?.2,
        }))
    }),
    func("HOUR", 1, 1, ALL, |cx, a| ok(f64::from(hms(cx, &a[0])?.0))),
    func("MINUTE", 1, 1, ALL, |cx, a| {
        ok(f64::from(hms(cx, &a[0])?.1))
    }),
    func("SECOND", 1, 1, ALL, |cx, a| {
        ok(f64::from(hms(cx, &a[0])?.2))
    }),
    func("TODAY", 0, 0, ALL, |cx, _| match cx.eng.now {
        Some(n) => ok(n.floor()),
        None => Err(Stop::Unknown(
            "TODAY needs the date of today, and none was given".into(),
        )),
    }),
    func("NOW", 0, 0, ALL, |cx, _| match cx.eng.now {
        Some(n) => ok(n),
        None => Err(Stop::Unknown(
            "NOW needs the present time, and none was given".into(),
        )),
    }),
    func("WEEKDAY", 1, 2, ALL, |cx, a| {
        let d = near_day(cx, &a[0])?;
        let kind = match a.get(1) {
            None => 1,
            Some(v) => cx.int(v)?,
        };
        let sunday0 = f64::from(weekday(d));
        ok(match kind {
            1 | 17 => sunday0 + 1.0,
            2 | 11 => (sunday0 + 6.0) % 7.0 + 1.0,
            3 => (sunday0 + 6.0) % 7.0,
            12..=16 => (sunday0 + 7.0 - (kind - 10) as f64) % 7.0 + 1.0,
            _ => return Err(ErrKind::Num.into()),
        })
    }),
    func("WEEKNUM", 1, 2, ALL, |cx, a| {
        let d = day(cx, &a[0])?;
        let kind = match a.get(1) {
            None | Some(Value::Empty) => 1,
            Some(v) => cx.int(v)?,
        };
        if kind == 21 {
            return ok(iso_week(d)?);
        }
        let start = week_start(kind)?;
        let (y, _, _) = ymd_from_serial(d).ok_or(ErrKind::Num)?;
        let jan1 = serial_from_ymd(y, 1, 1).ok_or(ErrKind::Num)?;
        let offset = f64::from((weekday(jan1) + 7 - start) % 7);
        ok(((d - jan1 + offset) / 7.0).floor() + 1.0)
    }),
    func("ISOWEEKNUM", 1, 1, ALL, |cx, a| {
        let d = day(cx, &a[0])?;
        if d + date::later() < 2.0 {
            // The first Sunday belongs to the year before all.
            return ok(52.0);
        }
        ok(iso_week(d)?)
    }),
    func("EDATE", 2, 2, ALL, |cx, a| {
        ok(add_months(
            day(cx, &a[0])?,
            cx.int_cut(&a[1])?.clamp(-200_000, 200_000),
            false,
        )?)
    }),
    func("EOMONTH", 2, 2, ALL, |cx, a| {
        ok(add_months(
            day(cx, &a[0])?,
            cx.int_cut(&a[1])?.clamp(-200_000, 200_000),
            true,
        )?)
    }),
    func("DAYS", 2, 2, ALL, |cx, a| {
        ok(day(cx, &a[0])? - day(cx, &a[1])?)
    }),
    func("DAYS360", 2, 3, ALL, |cx, a| {
        let european = match a.get(2) {
            Some(v) => cx.boolean(v)?,
            None => false,
        };
        ok(days360(
            near_day(cx, &a[0])?,
            near_day(cx, &a[1])?,
            european,
        )?)
    }),
    func("DATEDIF", 3, 3, ALL, |cx, a| {
        let (s, e) = (day(cx, &a[0])?, day(cx, &a[1])?);
        if s > e {
            return Err(ErrKind::Num.into());
        }
        let unit = cx.text(&a[2])?.to_ascii_uppercase();
        let (y1, m1, d1) = ymd_from_serial(s).ok_or(ErrKind::Num)?;
        let (y2, m2, d2) = ymd_from_serial(e).ok_or(ErrKind::Num)?;
        let months = (y2 - y1) * 12 + i64::from(m2) - i64::from(m1) - i64::from(d2 < d1);
        ok(match unit.as_str() {
            "D" => e - s,
            "M" => months as f64,
            "Y" => (months / 12) as f64,
            "YM" => (months % 12) as f64,
            "MD" => {
                if d2 >= d1 {
                    f64::from(d2 - d1)
                } else {
                    // Days since the same day of the month before.
                    let (py, pm) = if m2 == 1 { (y2 - 1, 12) } else { (y2, m2 - 1) };
                    f64::from(days_in_month(py, pm)) - f64::from(d1) + f64::from(d2)
                }
            }
            "YD" => {
                // Excel puts the end into the year of the start, or the next.
                let year = y1 + i64::from((m2, d2) < (m1, d1));
                // A 29 February becomes the day after the 28th.
                serial_from_ymd(year, m2, 1).ok_or(ErrKind::Num)? + f64::from(d2) - 1.0 - s
            }
            _ => return Err(ErrKind::Num.into()),
        })
    }),
    func("YEARFRAC", 2, 3, ALL, |cx, a| {
        let basis = match a.get(2) {
            Some(Value::Empty) | None => 0,
            Some(v) => cx.int_below(v)?,
        };
        ok(year_frac(day(cx, &a[0])?, day(cx, &a[1])?, basis)?)
    }),
    func("NETWORKDAYS", 2, 3, 0b011, |cx, a| {
        let free = weekend(cx, None)?;
        ok(network_days(
            day(cx, &a[0])?,
            day(cx, &a[1])?,
            &free,
            &holidays(cx, a.get(2))?,
            false,
        ))
    }),
    func("NETWORKDAYS.INTL", 2, 4, 0b0111, |cx, a| {
        let free = weekend(cx, a.get(2))?;
        ok(network_days(
            day(cx, &a[0])?,
            day(cx, &a[1])?,
            &free,
            &holidays(cx, a.get(3))?,
            !matches!(
                a.get(3),
                Some(Value::Ref(_) | Value::Refs(_) | Value::Array(_))
            ),
        ))
    }),
    func("WORKDAY", 2, 3, 0b011, |cx, a| {
        let free = weekend(cx, None)?;
        ok(work_day(
            cx,
            day(cx, &a[0])?,
            cx.int_below(&a[1])?,
            &free,
            &holidays(cx, a.get(2))?,
        )?)
    }),
    func("WORKDAY.INTL", 2, 4, 0b0111, |cx, a| {
        let free = weekend(cx, a.get(2))?;
        ok(work_day(
            cx,
            day(cx, &a[0])?,
            cx.int_below(&a[1])?,
            &free,
            &holidays(cx, a.get(3))?,
        )?)
    }),
    func("DATEVALUE", 1, 1, ALL, |cx, a| {
        let s = cx.text(&a[0])?;
        ok(written(&s)?.floor())
    }),
    func("TIMEVALUE", 1, 1, ALL, |cx, a| {
        let s = cx.text(&a[0])?;
        let n = written(&s)?;
        ok(n - n.floor())
    }),
];
