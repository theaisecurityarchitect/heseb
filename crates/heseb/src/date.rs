//! Dates as Excel counts them: days since the end of 1899, with the time of
//! day as the fraction.
//!
//! Excel takes 1900 for a leap year, which it was not. Day 60 is the
//! 29 February 1900 that never was, and every later day is one further on
//! than a plain count would give. Heseb keeps that, because files do.

/// The last day Excel knows, 31 December 9999.
pub const MAX_SERIAL: f64 = 2_958_465.0;

/// Days from 1970-01-01 to a date in the Gregorian calendar.
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (i64::from(m) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The date of a day count from 1970-01-01.
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// How many days later a count from 1904 begins.
pub const FROM_1904: f64 = 1462.0;

const EPOCH_1900: i64 = -25_569; // 1899-12-30 as days from 1970-01-01

/// Whether a year is a leap year.
pub const fn is_leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

/// The number of days of a month.
pub const fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if is_leap(y) {
                29
            } else {
                28
            }
        }
    }
}

thread_local! {
    /// How many days later than usual the count begins.
    static LATER: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
}

/// Days are counted from 1904 as long as this lives.
#[derive(Debug)]
pub struct Since1904(f64);

impl Since1904 {
    /// Begins it, if the workbook counts that way.
    pub fn when(it_does: bool) -> Self {
        Self(LATER.replace(if it_does { FROM_1904 } else { 0.0 }))
    }
}

impl Drop for Since1904 {
    fn drop(&mut self) {
        LATER.set(self.0);
    }
}

/// How many days later than usual the count begins.
pub fn later() -> f64 {
    LATER.get()
}

/// The number of the last day as days are counted now.
pub fn last_day() -> f64 {
    MAX_SERIAL - LATER.get()
}

/// The number of the first day there is: 1 January of 1900 or of 1904.
pub fn first_day() -> f64 {
    if LATER.get() > 0.0 { 0.0 } else { 1.0 }
}

/// The number of the first day after those that Excel counts wrongly, as if
/// 1900 had been a leap year.
pub fn first_sure_day() -> f64 {
    (61.0 - LATER.get()).max(0.0)
}

/// The serial number of a real date. `None` before 1900 or after 9999.
pub fn serial_from_ymd(y: i64, m: u32, d: u32) -> Option<f64> {
    if !(1900..=9999).contains(&y) || !(1..=12).contains(&m) || d < 1 || d > days_in_month(y, m) {
        return None;
    }
    let days = days_from_civil(y, m, d) - EPOCH_1900;
    // Before 1 March 1900 the count is one short of the plain one.
    let serial = if days < 61 { days - 1 } else { days };
    // Where days are counted from 1904 those before have numbers below 0.
    Some(serial as f64 - LATER.get())
}

/// The serial number of a year, a month and a day that may overflow, as the
/// `DATE` function takes them: month 14 is February of the next year.
pub fn serial_from_loose(y: i64, m: i64, d: i64) -> Option<f64> {
    let y = if (0..1900).contains(&y) { y + 1900 } else { y };
    let months = y.checked_mul(12)?.checked_add(m - 1)?;
    let (y, m) = (months.div_euclid(12), months.rem_euclid(12) as u32 + 1);
    if !(1900..=9999).contains(&y) {
        return None;
    }
    let first = serial_from_ymd(y, m, 1)?;
    // Serial numbers already count the day that never was, so plain
    // addition gives what Excel gives.
    let serial = first + (d - 1) as f64;
    (serial >= 0.0 && serial <= last_day()).then_some(serial)
}

/// The year, month and day of a serial number. Day 60 gives 29 February
/// 1900, as Excel shows it, and day 0 gives 0 January 1900.
pub fn ymd_from_serial(serial: f64) -> Option<(i64, u32, u32)> {
    shown_day(serial + LATER.get())
}

/// The same for showing a day, when the caller minds from where days are
/// counted.
pub fn shown_day(serial: f64) -> Option<(i64, u32, u32)> {
    if !(0.0..MAX_SERIAL + 1.0).contains(&serial) {
        return None;
    }
    let n = serial.floor() as i64;
    if n == 60 {
        return Some((1900, 2, 29));
    }
    if n == 0 {
        return Some((1900, 1, 0));
    }
    let days = if n < 60 { n + 1 } else { n };
    Some(civil_from_days(days + EPOCH_1900))
}

/// The day of the week of a serial number: 0 is Sunday.
pub fn weekday(serial: f64) -> u32 {
    shown_weekday(serial + LATER.get())
}

/// The same for showing a day.
pub fn shown_weekday(serial: f64) -> u32 {
    // Serial 1 is shown as a Sunday, as Excel does.
    ((serial.floor() as i64 + 6).rem_euclid(7)) as u32
}

/// The hour, minute and second of a serial number, rounded to the second.
/// Also says whether rounding went over midnight.
pub fn hms_from_serial(serial: f64) -> (u32, u32, u32, bool) {
    let frac = serial - serial.floor();
    let secs = (frac * 86_400.0).round() as u32;
    if secs >= 86_400 {
        return (0, 0, 0, true);
    }
    (secs / 3600, secs / 60 % 60, secs % 60, false)
}

/// The year, month, day, hour, minute and second of a serial number, rounded
/// to the second. The last moment there is stays in the year 9999.
pub fn moment(serial: f64) -> Option<(i64, u32, u32, u32, u32, u32)> {
    let (h, min, s, next) = hms_from_serial(serial);
    let day = serial.floor();
    if next {
        if let Some((y, m, d)) = ymd_from_serial(day + 1.0) {
            return Some((y, m, d, 0, 0, 0));
        }
    }
    let (y, m, d) = ymd_from_serial(day)?;
    let (h, min, s) = if next { (23, 59, 59) } else { (h, min, s) };
    Some((y, m, d, h, min, s))
}

/// Reads `2026-01-31`, `2026-01-31T12:30`, `2026-01-31 12:30:15.5` or a
/// time alone, `12:30` and `12:30:15`. A trailing `Z` is allowed and ignored:
/// a workbook knows no time zones.
pub fn parse_iso(s: &str) -> Option<f64> {
    let s = s.trim();
    let s = s.strip_suffix('Z').unwrap_or(s);
    let (date, time) = match s.find(['T', ' ']) {
        Some(i) => (Some(&s[..i]), Some(&s[i + 1..])),
        None if s.contains(':') => (None, Some(s)),
        None => (Some(s), None),
    };
    let mut serial = 0.0;
    if let Some(date) = date {
        let mut it = date.split('-');
        let (y, m, d) = (it.next()?, it.next()?, it.next()?);
        if it.next().is_some() || y.len() != 4 || m.len() != 2 || d.len() != 2 {
            return None;
        }
        serial += serial_from_ymd(y.parse().ok()?, m.parse().ok()?, d.parse().ok()?)?;
    }
    if let Some(time) = time {
        serial += parse_time(time)?;
    }
    Some(serial)
}

/// Reads `12:30`, `12:30:15` or `12:30:15.25` as a fraction of a day.
pub fn parse_time(s: &str) -> Option<f64> {
    let mut it = s.trim().split(':');
    let (h, m) = (it.next()?, it.next()?);
    let sec = it.next();
    if it.next().is_some() || h.is_empty() || h.len() > 2 || m.len() != 2 {
        return None;
    }
    if !h.bytes().all(|b| b.is_ascii_digit()) || !m.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let h: f64 = h.parse().ok()?;
    let m: f64 = m.parse().ok()?;
    let sec: f64 = match sec {
        Some(x) => {
            if x.len() < 2 || !x.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
                return None;
            }
            x.parse().ok()?
        }
        None => 0.0,
    };
    if h >= 24.0 || m >= 60.0 || sec >= 60.0 {
        return None;
    }
    Some((h * 3600.0 + m * 60.0 + sec) / 86_400.0)
}

/// Reads a length of time: `1:30` (hours and minutes), `36:00:00`,
/// `PT1H30M`, `P2DT3H` or `90m`, `1.5h`, `45s`, `2d`. The result is in days.
pub fn parse_duration(s: &str) -> Option<f64> {
    let s = s.trim();
    let (neg, s) = match s.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, s),
    };
    let days = if let Some(rest) = s.strip_prefix('P') {
        let mut total = 0.0;
        let mut in_time = false;
        let mut num = String::new();
        let mut any = false;
        for c in rest.chars() {
            match c {
                'T' => in_time = true,
                '0'..='9' | '.' => num.push(c),
                'D' | 'H' | 'M' | 'S' | 'W' => {
                    let n: f64 = num.parse().ok()?;
                    num.clear();
                    any = true;
                    total += match (c, in_time) {
                        ('W', false) => n * 7.0,
                        ('D', false) => n,
                        ('H', true) => n / 24.0,
                        ('M', true) => n / 1440.0,
                        ('S', true) => n / 86_400.0,
                        _ => return None,
                    };
                }
                _ => return None,
            }
        }
        if !num.is_empty() || !any {
            return None;
        }
        total
    } else if s.contains(':') {
        let parts: Vec<&str> = s.split(':').collect();
        if parts.len() > 3 || parts.iter().any(|p| p.is_empty()) {
            return None;
        }
        let mut nums = Vec::new();
        for p in &parts {
            if !p.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
                return None;
            }
            nums.push(p.parse::<f64>().ok()?);
        }
        let secs = match nums.as_slice() {
            [h, m] => h * 3600.0 + m * 60.0,
            [h, m, sec] => h * 3600.0 + m * 60.0 + sec,
            _ => return None,
        };
        secs / 86_400.0
    } else {
        let unit = s.chars().last()?;
        let n: f64 = s[..s.len() - unit.len_utf8()].trim().parse().ok()?;
        match unit {
            'd' => n,
            'h' => n / 24.0,
            'm' => n / 1440.0,
            's' => n / 86_400.0,
            _ => return None,
        }
    };
    (days.is_finite() && days.abs() < 1e7).then_some(if neg { -days } else { days })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_serials() {
        assert_eq!(serial_from_ymd(1900, 1, 1), Some(1.0));
        assert_eq!(serial_from_ymd(1900, 2, 28), Some(59.0));
        assert_eq!(serial_from_ymd(1900, 3, 1), Some(61.0));
        assert_eq!(serial_from_ymd(1970, 1, 1), Some(25_569.0));
        assert_eq!(serial_from_ymd(2026, 12, 18), Some(46_374.0));
        assert_eq!(serial_from_ymd(9999, 12, 31), Some(MAX_SERIAL));
        assert_eq!(serial_from_ymd(2026, 2, 29), None);
        assert_eq!(ymd_from_serial(60.0), Some((1900, 2, 29)));
        assert_eq!(ymd_from_serial(61.0), Some((1900, 3, 1)));
        assert_eq!(ymd_from_serial(46_374.75), Some((2026, 12, 18)));
        assert_eq!(ymd_from_serial(1.0), Some((1900, 1, 1)));
        // 18 December 2026 is a Friday.
        assert_eq!(weekday(46_374.0), 5);
    }

    #[test]
    fn every_day_round_trips() {
        let mut serial = 1.0;
        while serial < 80_000.0 {
            if serial != 60.0 {
                let (y, m, d) = ymd_from_serial(serial).unwrap();
                assert_eq!(serial_from_ymd(y, m, d), Some(serial));
            }
            serial += 1.0;
        }
    }

    #[test]
    fn loose_dates() {
        assert_eq!(serial_from_loose(2026, 14, 1), serial_from_ymd(2027, 2, 1));
        assert_eq!(serial_from_loose(2026, 1, 0), serial_from_ymd(2025, 12, 31));
        assert_eq!(serial_from_loose(2026, 0, 1), serial_from_ymd(2025, 12, 1));
        assert_eq!(serial_from_loose(1900, 3, 0), Some(60.0));
        assert_eq!(serial_from_loose(1900, 2, 30), Some(61.0));
        assert_eq!(serial_from_loose(126, 1, 1), serial_from_ymd(2026, 1, 1));
        assert_eq!(serial_from_loose(10_000, 1, 1), None);
    }

    #[test]
    fn iso_and_durations() {
        assert_eq!(parse_iso("2026-12-18"), Some(46_374.0));
        assert_eq!(parse_iso("2026-12-18T18:00"), Some(46_374.75));
        assert_eq!(parse_iso("06:00"), Some(0.25));
        assert_eq!(parse_iso("2026-13-01"), None);
        assert_eq!(parse_iso("18.12.2026"), None);
        assert_eq!(parse_duration("1:30"), Some(1.5 / 24.0));
        assert_eq!(parse_duration("36:00:00"), Some(1.5));
        assert_eq!(parse_duration("PT1H30M"), Some(1.5 / 24.0));
        assert_eq!(parse_duration("P2DT12H"), Some(2.5));
        assert_eq!(parse_duration("90m"), Some(0.0625));
        assert_eq!(parse_duration("-6h"), Some(-0.25));
        assert_eq!(parse_duration("soon"), None);
    }
}
