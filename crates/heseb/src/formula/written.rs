//! Dates, times and fractions written as text, as Excel in English reads
//! them where a formula needs a number.

use std::cell::Cell;

use crate::date::serial_from_ymd;

/// What a text says as a number.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Written {
    /// This number.
    Is(f64),
    /// None, also for Excel.
    No,
    /// Perhaps one: it looks like a date, and Excel may read it.
    Unsure,
}

thread_local! {
    /// Whether a text was read that Excel may read in another way.
    static UNSURE: Cell<bool> = const { Cell::new(false) };
}

/// Notes that a text was read that Excel may read in another way.
pub fn note_unsure() {
    UNSURE.set(true);
}

/// Whether one was read since the last time this was asked.
pub fn take_unsure() -> bool {
    UNSURE.replace(false)
}

const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

/// How months begin in other languages, where not as in English. A program
/// set to one of them may read them.
const ELSEWHERE: &[&str] = &[
    "jän", "fév", "fev", "feb", "mär", "mae", "mar", "mrz", "maa", "avr", "abr", "apr", "mai",
    "mei", "mag", "jui", "jun", "giu", "jul", "lug", "aoû", "aou", "ago", "aug", "sep", "set",
    "okt", "out", "oct", "ott", "nov", "dez", "déc", "dec", "dic", "ene", "gen", "jan",
];

#[derive(Debug, Clone, Copy, PartialEq)]
enum Token<'a> {
    /// Digits and the number they give.
    Num(&'a str, u32),
    Word(&'a str),
    Sep(char),
    Space,
}

/// The parts of a text of digits, letters and what stands between the parts
/// of a date, or `None` for any other.
fn tokens(s: &str) -> Option<Vec<Token<'_>>> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        let run = |f: fn(char) -> bool| rest.find(|c| !f(c)).unwrap_or(rest.len());
        let (token, len) = if c.is_ascii_digit() {
            let n = run(|c| c.is_ascii_digit());
            (Token::Num(&rest[..n], rest[..n].parse().ok()?), n)
        } else if c.is_alphabetic() {
            let n = run(char::is_alphabetic);
            (Token::Word(&rest[..n]), n)
        } else if matches!(c, '/' | '-' | '.' | ',' | ':') {
            (Token::Sep(c), 1)
        } else if c == ' ' {
            (Token::Space, run(|c| c == ' '))
        } else {
            return None;
        };
        out.push(token);
        rest = &rest[len..];
        if out.len() > 16 {
            return None;
        }
    }
    Some(out)
}

/// Which month an English word is, from 1.
fn month(word: &str) -> Option<u32> {
    MONTHS
        .iter()
        .position(|m| *m == word || m[..3] == *word)
        .map(|i| i as u32 + 1)
}

fn day(y: u32, digits: usize, m: u32, d: u32) -> Written {
    let y = match (digits, y) {
        (4, 1900..) => y,
        (1 | 2, 0..=29) => y + 2000,
        (1 | 2, 50..) => y + 1900,
        // Where the century changes is set in the system.
        _ => return Written::Unsure,
    };
    match serial_from_ymd(i64::from(y), m, d) {
        // A day before 1904 where days are counted from there.
        Some(n) if n < 0.0 => Written::No,
        Some(n) => Written::Is(n),
        None => Written::Unsure,
    }
}

/// The date that tokens say.
fn date(t: &[Token]) -> Written {
    use Token::{Num, Sep, Space, Word};
    match *t {
        [
            Num(a, x),
            Sep(s @ ('/' | '-')),
            Num(b, y),
            Sep(s2),
            Num(c, z),
        ] if s == s2 => match (a.len(), b.len(), c.len()) {
            (4, 1 | 2, 1 | 2) => day(x, 4, y, z),
            (1 | 2, 1 | 2, n @ (1 | 2 | 4)) => day(z, n, x, y),
            _ => Written::No,
        },
        [Word(m), Space, Num(d, x), Sep(','), Space, Num(y, z)] if d.len() < 3 => {
            month(m).map_or(Written::Unsure, |m| day(z, y.len(), m, x))
        }
        [Num(d, x), Space, Word(m), Space, Num(y, z)]
        | [Num(d, x), Sep('-'), Word(m), Sep('-'), Num(y, z)]
            if d.len() < 3 =>
        {
            month(m).map_or(Written::Unsure, |m| day(z, y.len(), m, x))
        }
        [Word(m), Space | Sep('-'), Num(y, z)] if y.len() == 4 => {
            month(m).map_or(Written::Unsure, |m| day(z, 4, m, 1))
        }
        _ => {
            // Anything else of the parts of a date: without its year, with
            // other signs, in another order.
            let numbers: Vec<usize> = t
                .iter()
                .filter_map(|t| match t {
                    Num(s, _) => Some(s.len()),
                    _ => None,
                })
                .collect();
            let words = t.iter().filter(|t| matches!(t, Word(_))).count();
            let separated = t
                .windows(2)
                .all(|w| !matches!(w, [Num(..) | Word(_), Num(..) | Word(_)]));
            let signs = t.iter().any(|t| matches!(t, Sep('/' | '-' | '.')));
            let small = numbers.iter().filter(|n| **n < 3).count();
            let fits = numbers.iter().all(|n| matches!(n, 1 | 2 | 4))
                && match words {
                    0 => signs && matches!(numbers.len(), 2 | 3) && small + 1 >= numbers.len(),
                    1 => matches!(numbers.len(), 1 | 2),
                    _ => false,
                };
            if fits && (separated || words == 1) {
                Written::Unsure
            } else {
                Written::No
            }
        }
    }
}

/// The time that tokens say, as a part of a day or more than one.
fn time(t: &[Token], alone: bool) -> Written {
    use Token::{Num, Sep, Space, Word};
    let (t, half) = match t {
        [rest @ .., Space, Word(w @ ("am" | "pm"))] => (rest, Some(*w == "pm")),
        [.., Word(_)] => return Written::Unsure,
        rest => (rest, None),
    };
    let (h, m, s) = match *t {
        [Num(_, h)] if half.is_some() => (h, 0, 0.0),
        [Num(_, h), Sep(':'), Num(_, m)] => (h, m, 0.0),
        [Num(_, h), Sep(':'), Num(_, m), Sep(':'), Num(_, s)] => (h, m, f64::from(s)),
        // With a fraction these are minutes and seconds.
        [Num(_, m), Sep(':'), Num(_, s), Sep('.'), Num(f, part)]
            if half.is_none() && f.len() < 4 =>
        {
            (
                0,
                m,
                f64::from(s) + f64::from(part) / 10f64.powi(f.len() as i32),
            )
        }
        [
            Num(_, h),
            Sep(':'),
            Num(_, m),
            Sep(':'),
            Num(_, s),
            Sep('.'),
            Num(f, part),
        ] => {
            let Ok(n) = i32::try_from(f.len()) else {
                return Written::No;
            };
            (h, m, f64::from(s) + f64::from(part) / 10f64.powi(n))
        }
        _ => return Written::Unsure,
    };
    if m > 59 || s >= 60.0 {
        return Written::Unsure;
    }
    let h = match half {
        Some(pm) if (1..=12).contains(&h) => h % 12 + if pm { 12 } else { 0 },
        None if h < 24 || (alone && h < 10_000) => h,
        _ => return Written::Unsure,
    };
    Written::Is((f64::from(h) * 3600.0 + f64::from(m) * 60.0 + s) / 86_400.0)
}

/// Reads a date, a time or both.
pub fn read(s: &str) -> Written {
    let s = s.trim();
    if s.len() > 60 || !s.bytes().any(|b| b.is_ascii_digit()) {
        return Written::No;
    }
    let lower = s.to_lowercase();
    let Some(t) = tokens(&lower) else {
        return Written::No;
    };
    let known = |w: &str| {
        matches!(w, "am" | "pm")
            || month(w).is_some()
            || (w.chars().count() > 2 && ELSEWHERE.iter().any(|m| w.starts_with(m)))
    };
    if t.iter().any(|t| matches!(t, Token::Word(w) if !known(w))) {
        return Written::No;
    }
    let half = matches!(t.last(), Some(Token::Word("am" | "pm")));
    let colon = t.iter().position(|t| *t == Token::Sep(':'));
    if colon.is_none() && !half {
        return date(&t);
    }
    // The time stands last, after a space if there is a date.
    let Some(first) = colon
        .or(t.len().checked_sub(2))
        .and_then(|i| i.checked_sub(1))
    else {
        return Written::Unsure;
    };
    let (before, after) = t.split_at(first);
    match before {
        [] => time(after, true),
        [d @ .., Token::Space] => match (date(d), time(after, false)) {
            (Written::Is(d), Written::Is(t)) => Written::Is(d + t),
            _ => Written::Unsure,
        },
        _ => Written::Unsure,
    }
}

/// The month and the day of a date without its year, such as `March 1`,
/// `1-Mar` or `Mar1`.
pub fn month_and_day(s: &str) -> Option<(u32, u32)> {
    let lower = s.trim().to_lowercase();
    let t = tokens(&lower)?;
    let (word, digits, d) = match *t {
        [Token::Word(w), Token::Num(n, d)]
        | [Token::Num(n, d), Token::Word(w)]
        | [
            Token::Word(w),
            Token::Space | Token::Sep('-'),
            Token::Num(n, d),
        ]
        | [
            Token::Num(n, d),
            Token::Space | Token::Sep('-'),
            Token::Word(w),
        ] => (w, n, d),
        _ => return None,
    };
    let m = month(word)?;
    // In any year, so not the 29th of February.
    (digits.len() < 3 && serial_from_ymd(2001, m, d).is_some()).then_some((m, d))
}

/// Reads a whole number with a fraction, such as `4 7/8`.
pub fn fraction(s: &str) -> Written {
    let Some(t) = tokens(s.trim()) else {
        return Written::No;
    };
    match *t {
        [
            Token::Num(_, whole),
            Token::Space,
            Token::Num(n, x),
            Token::Sep('/'),
            Token::Num(d, y),
        ] => {
            if x < y && n.len() < 3 && d.len() < 3 {
                Written::Is(f64::from(whole) + f64::from(x) / f64::from(y))
            } else {
                Written::Unsure
            }
        }
        _ => Written::No,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_times_as_text() {
        for (s, want) in [
            ("6/15/24", 45458.0),
            ("06/15/2024", 45458.0),
            ("6-15-2024", 45458.0),
            ("2024/6/15", 45458.0),
            ("2024-06-15", 45458.0),
            ("9/22/98", 36060.0),
            ("June 15, 2024", 45458.0),
            ("15 Jun 2024", 45458.0),
            ("15-JUN-24", 45458.0),
            ("Jun 2024", 45444.0),
            ("6/15/2024 6:00 PM", 45458.75),
            ("2024-06-15 18:00:00", 45458.75),
            ("6 am", 0.25),
            ("12:00 AM", 0.0),
            ("36:00", 1.5),
            ("0:00:43.2", 0.0005),
            ("0:43.2", 0.0005),
        ] {
            assert_eq!(read(s), Written::Is(want), "{s}");
        }
        for s in [
            "",
            "abc",
            "12 34",
            "INV-2024-001",
            "555-123-4567",
            "555-1234",
            "2024-06-15T10:00",
            "2024-06-15Z",
            "Room 12",
            "A1",
            "4711",
            "3x4",
        ] {
            assert_eq!(read(s), Written::No, "{s}");
        }
        for s in [
            "15/6/2024",
            "6/15",
            "6/15/35",
            "2/30/2024",
            "15.6.2024",
            "15. Juni 2024",
            "Jun 15",
            "1:75",
            "13:00 PM",
            "3 mai 2024",
            "10:00 6/15/2024",
        ] {
            assert_eq!(read(s), Written::Unsure, "{s}");
        }
        assert_eq!(month_and_day("March1"), Some((3, 1)));
        assert_eq!(month_and_day("31-Jan"), Some((1, 31)));
        assert_eq!(month_and_day("Feb 29"), None);
        assert_eq!(month_and_day("Feb 2024"), None);
        assert_eq!(fraction("4 7/8"), Written::Is(4.875));
        assert_eq!(fraction("4 9/8"), Written::Unsure);
        assert_eq!(fraction("4 7/8 x"), Written::No);
        assert_eq!(fraction("7/8"), Written::No);
    }
}
