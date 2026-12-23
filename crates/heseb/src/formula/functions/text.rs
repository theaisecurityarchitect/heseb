//! Functions on text. Lengths and positions count as Excel counts them, in
//! UTF-16 units: a letter is one, most emoji are two.

use std::borrow::Cow;

use super::criteria::Wild;
use super::math::round_half;
use super::{ALL, FuncDef, MANY, NONE, filled, func, func_a, func_e, given, open_question};
use crate::formula::ast::ErrKind;
use crate::formula::engine::{MAX_ARRAY_CELLS, R, Stop};
use crate::formula::eval::{Cx, to_text};
use crate::formula::letters;
use crate::formula::order;
use crate::formula::value::{Array, Value, cut, general, length, parse_number, whole};
use crate::numfmt::NotShown;

/// The longest text a cell holds, in UTF-16 units.
pub const MAX_TEXT: usize = 32_767;

/// The large form of a letter.
fn large(c: char) -> R<char> {
    letters::upper(c)
        .ok_or_else(|| open_question("for Greek letters with signs above them in capitals"))
}

/// The small form of a letter, for a Greek sigma the one at the end of a word
/// if it is the last of one.
fn small(c: char, last: bool) -> char {
    if c == 'Σ' && last {
        'ς'
    } else {
        letters::lower(c)
    }
}

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// A part of a text. Excel keeps halves of signs that take two places, such
/// as those of most emoji; here there are none.
fn from_units(u: &[u16]) -> R<String> {
    String::from_utf16(u).map_err(|_| open_question("for one half of a sign that takes two places"))
}

/// A function that counts bytes. A letter of ASCII is one everywhere; how
/// many others are depends on the language the system is set to.
fn in_bytes(cx: &mut Cx<'_>, name: &str, a: &[Value]) -> R<Value> {
    for v in a {
        if matches!(v, Value::Text(t) if !t.is_ascii()) {
            return Err(open_question(
                "when it counts bytes of letters beyond ASCII, which depends on the language of the system",
            ));
        }
    }
    cx.call_function(name, a)
}

/// A whole number below a million in Thai words. `more` tells that there are
/// millions in front of it.
fn thai(n: u64, more: bool, out: &mut String) {
    const DIGITS: [&str; 10] = [
        "ศูนย์",
        "หนึ่ง",
        "สอง",
        "สาม",
        "สี่",
        "ห้า",
        "หก",
        "เจ็ด",
        "แปด",
        "เก้า",
    ];
    const PLACES: [&str; 6] = ["", "สิบ", "ร้อย", "พัน", "หมื่น", "แสน"];
    for place in (0..6).rev() {
        let digit = n / 10u64.pow(place) % 10;
        match (place, digit) {
            (_, 0) => continue,
            (1, 1) => {}
            (1, 2) => out.push_str("ยี่"),
            (0, 1) if more || n > 1 => out.push_str("เอ็ด"),
            _ => out.push_str(DIGITS[digit as usize]),
        }
        out.push_str(PLACES[place as usize]);
    }
}

/// An amount of money in Thai words.
fn baht(x: f64) -> R<String> {
    let amount = round_half(x.abs(), 2);
    if amount > 1e15 {
        return Err(open_question("for so large an amount"));
    }
    // Excel knows 15 digits of it.
    let digits = format!("{amount:.14e}");
    let (digits, power) = digits.split_once('e').unwrap_or((&digits, "0"));
    let digits: u128 = digits.replace('.', "").parse().unwrap_or(0);
    let power: i32 = power.parse().unwrap_or(0);
    let cents = match power - 12 {
        up @ 0.. => digits * 10u128.pow(up as u32),
        down => digits / 10u128.checked_pow(down.unsigned_abs()).unwrap_or(u128::MAX),
    };
    let (whole, part) = ((cents / 100) as u64, (cents % 100) as u64);
    let mut out = String::new();
    if x < 0.0 {
        out.push_str("ลบ");
    }
    if whole > 0 {
        let mut groups = vec![whole % 1_000_000];
        let mut rest = whole / 1_000_000;
        while rest > 0 {
            groups.push(rest % 1_000_000);
            rest /= 1_000_000;
        }
        for (i, n) in groups.iter().enumerate().rev() {
            thai(*n, i + 1 < groups.len(), &mut out);
            if i > 0 {
                out.push_str("ล้าน");
            }
        }
        out.push_str("บาท");
    } else if part == 0 {
        out.push_str("ศูนย์บาท");
    }
    if part == 0 {
        out.push_str("ถ้วน");
    } else {
        thai(part, false, &mut out);
        out.push_str("สตางค์");
    }
    Ok(out)
}

/// A text as a result, refused if a cell could not hold it.
pub fn txt(s: String) -> R<Value> {
    if s.len() > MAX_TEXT && s.encode_utf16().count() > MAX_TEXT {
        return Err(ErrKind::Value.into());
    }
    Ok(Value::from(s))
}

/// Whether a part of a format has places for both a text and digits, which
/// Excel refuses.
fn mixes_text(code: &str) -> bool {
    let (mut at, mut digits) = (false, false);
    let mut chars = code.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => while chars.next().is_some_and(|c| c != '"') {},
            '[' => while chars.next().is_some_and(|c| c != ']') {},
            '\\' | '_' | '*' => {
                chars.next();
            }
            '@' => at = true,
            '0' | '#' | '?' => digits = true,
            ';' => (at, digits) = (false, false),
            _ => {}
        }
        if at && digits {
            return true;
        }
    }
    false
}

fn count_arg(cx: &Cx, v: Option<&Value>, default: i64) -> R<usize> {
    let n = match v {
        Some(v) if cx.num(v)? < 0.0 => return Err(ErrKind::Value.into()),
        Some(v) => cx.int(&Value::Num(cx.num(v)?.min(1e15)))?,
        None => default,
    };
    Ok(n.min(MAX_TEXT as i64 * 2) as usize)
}

/// The position of `needle` in `hay` from `start`, both as UTF-16 units.
fn find_units(hay: &[u16], needle: &[u16], start: usize) -> Option<usize> {
    if needle.is_empty() {
        return (start <= hay.len()).then_some(start);
    }
    if needle.len() > hay.len() {
        return None;
    }
    // Both as bytes of a text, where the search is quick whatever they hold.
    let code = |u: &[u16]| -> String {
        let one = |u: &u16| char::from_u32(0x1_0000 + u32::from(*u)).unwrap_or(' ');
        u.iter().map(one).collect()
    };
    code(&hay[start.min(hay.len())..])
        .find(&code(needle))
        .map(|i| start + i / 4)
}

/// A text in which is searched with or without regard to case. Places are
/// those of the text searched, which in lower case may be longer.
struct Hay<'a> {
    text: &'a str,
    /// In lower case, if that counts the same.
    low: Cow<'a, str>,
    /// For each byte of it the character in `text` it comes from, where the
    /// two differ in length.
    from: Option<Vec<usize>>,
}

/// Each character in lower case by itself, so that none depends on where it
/// stands, as the last sigma of a Greek word does.
fn lower(s: &str) -> String {
    s.chars().flat_map(char::to_lowercase).collect()
}

/// Excel finds a capital sigma also in the small one that ends a word, though
/// it does not take the two small ones for the same.
fn last_sigma(text: &str, capital: bool) {
    if capital && text.contains('ς') {
        order::note();
    }
}

impl<'a> Hay<'a> {
    fn new(text: &'a str, insensitive: bool) -> Self {
        if !insensitive {
            return Self {
                text,
                low: text.into(),
                from: None,
            };
        }
        let low = lower(text);
        let same = |c: char| c.to_lowercase().map(char::len_utf8).sum::<usize>() == c.len_utf8();
        let from = (!text.chars().all(same)).then(|| {
            let mut from = Vec::with_capacity(low.len());
            for (i, c) in text.char_indices() {
                let len: usize = c.to_lowercase().map(char::len_utf8).sum();
                from.extend(std::iter::repeat_n(i, len));
            }
            from
        });
        Self {
            text,
            low: low.into(),
            from,
        }
    }

    /// The place in the text as written. `None` inside of a character.
    fn place(&self, at: usize) -> Option<usize> {
        match &self.from {
            None => Some(at),
            Some(_) if at >= self.low.len() => Some(self.text.len()),
            Some(from) => (at == 0 || from[at] != from[at - 1]).then(|| from[at]),
        }
    }

    /// The place searched that stands for a place in the text as written.
    fn place_of(&self, at: usize) -> usize {
        match &self.from {
            None => at,
            Some(from) => from.partition_point(|f| *f < at),
        }
    }

    /// The first place from `at` on where `needle`, in lower case if that
    /// counts the same, stands as whole characters.
    fn find(&self, needle: &str, at: usize) -> Option<usize> {
        let rest = self.low.get(at..)?;
        if needle.len() > rest.len() {
            return None;
        }
        if self.from.is_none() || needle.is_empty() {
            return rest.find(needle).map(|i| at + i);
        }
        // Hits that begin or end inside of a character do not count. To go
        // on behind them without starting anew, the text is read once, and
        // `back` says how much of the needle still fits after each of its
        // beginnings.
        let word = needle.as_bytes();
        let mut back = vec![0usize; word.len()];
        let mut k = 0;
        for i in 1..word.len() {
            while k > 0 && word[i] != word[k] {
                k = back[k - 1];
            }
            k += usize::from(word[i] == word[k]);
            back[i] = k;
        }
        k = 0;
        for (i, b) in rest.bytes().enumerate() {
            while k > 0 && (k == word.len() || b != word[k]) {
                k = back[k - 1];
            }
            k += usize::from(b == word[k]);
            if k == word.len() {
                let end = at + i + 1;
                let start = end - word.len();
                if self.place(start).is_some() && self.place(end).is_some() {
                    return Some(start);
                }
            }
        }
        None
    }

    /// The text as written between two places.
    fn part(&self, from: usize, to: usize) -> &'a str {
        let place = |at| self.place(at).unwrap_or(self.text.len());
        self.text.get(place(from)..place(to)).unwrap_or_default()
    }
}

fn group_thousands(int: &str) -> String {
    let mut out = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// A number with so many decimals, of which Excel knows the first fifteen
/// digits only and writes zeros behind them.
fn fifteen(n: f64, decimals: usize) -> String {
    let s = format!("{n:.14e}");
    let (digits, exponent) = s.split_once('e').unwrap_or((&s, "0"));
    let digits: String = digits.chars().filter(|c| *c != '.').collect();
    // How many digits stand before the point.
    let whole = exponent.parse::<i64>().unwrap_or(0) + 1;
    let at = |i: i64| {
        usize::try_from(i)
            .ok()
            .and_then(|i| digits.as_bytes().get(i))
            .map_or('0', |b| char::from(*b))
    };
    let mut out: String = if whole < 1 {
        "0".into()
    } else {
        (0..whole).map(at).collect()
    };
    if decimals > 0 {
        out.push('.');
        out.extend((whole..whole + decimals as i64).map(at));
    }
    out
}

fn fixed(n: f64, decimals: i32, commas: bool) -> String {
    let r = round_half(n, decimals);
    let s = fifteen(r.abs(), decimals.max(0) as usize);
    let (int, frac) = match s.split_once('.') {
        Some((i, f)) => (i.to_owned(), Some(f.to_owned())),
        None => (s, None),
    };
    let int = if commas { group_thousands(&int) } else { int };
    let mut out = String::new();
    if r < 0.0 {
        out.push('-');
    }
    out.push_str(&int);
    if let Some(f) = frac {
        out.push('.');
        out.push_str(&f);
    }
    out
}

/// The characters Windows shows for the codes 128 to 159.
const CP1252: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}',
    '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
];

fn join_all(cx: &mut Cx, a: &[Value], delims: &[String], ignore_empty: bool) -> R<Value> {
    let mut out = String::new();
    let mut first = true;
    let mut turns = delims.iter().cycle();
    for arg in a {
        // In reading order, row by row.
        let grid = cx.long(arg)?;
        cx.eng.tick(grid.data.len() as u64 + 1)?;
        // Rows without text add nothing but what stands between them.
        let silent = (ignore_empty || delims.iter().all(String::is_empty))
            && grid
                .last_row()
                .iter()
                .all(|v| to_text(v).is_ok_and(|s| s.is_empty()));
        let more = if silent { 0 } else { grid.more };
        cx.eng.tick((more * grid.cols) as u64)?;
        let repeated = (0..more).flat_map(|_| grid.last_row());
        for v in grid.data.iter().chain(repeated) {
            let s = to_text(v)?;
            if ignore_empty && s.is_empty() {
                continue;
            }
            if !first {
                out.push_str(turns.next().map_or("", String::as_str));
            }
            first = false;
            out.push_str(&s);
            if out.len() > MAX_TEXT * 4 {
                return Err(ErrKind::Value.into());
            }
        }
    }
    txt(out)
}

/// A place or a length inside of a text, which Excel takes with 32 bits.
fn place_arg(cx: &Cx, v: &Value) -> R<usize> {
    let n = cx.num(v)?;
    if !(0.0..2_147_483_648.0).contains(&n) {
        return Err(ErrKind::Value.into());
    }
    Ok(n.trunc() as usize)
}

/// The same for functions that take what nearly is the next number for it.
fn near_place_arg(cx: &Cx, v: &Value) -> R<usize> {
    let n = cx.num(v)?;
    place_arg(cx, &Value::Num(if n < 0.0 { n } else { whole(n) }))
}

/// A 0 or a 1, the only numbers that some arguments take.
fn either(cx: &Cx, v: Option<&Value>) -> R<bool> {
    match v {
        None => Ok(false),
        Some(v) => match cx.int(v)? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(ErrKind::Value.into()),
        },
    }
}

/// The delimiters in an argument: one, or all of a list.
fn delimiters(cx: &Cx, v: &Value) -> R<Vec<String>> {
    let mut out = Vec::new();
    cx.each(v, &mut |x, _| {
        // Read here, put into lower case and compared. A number is written
        // out first.
        let written = if matches!(x, Value::Num(_)) { 12 } else { 1 };
        cx.eng.tick(length(x) + written)?;
        out.push(to_text(x)?);
        Ok(())
    })?;
    Ok(out)
}

/// The places of delimiters in a text, one after the other: where each
/// begins and how long it is. Of several at one place the longest counts.
fn cuts(cx: &Cx, hay: &Hay, delims: &[String]) -> R<Vec<(usize, usize)>> {
    let mut out = Vec::new();
    let mut at = 0;
    // Where each delimiter stands next. It is looked for again only when
    // that is passed.
    let mut next: Vec<Option<usize>> = Vec::with_capacity(delims.len());
    for d in delims {
        next.push(hay.find(d, 0));
        // A delimiter longer than the text is not looked for.
        let long = if d.len() > hay.low.len() { 0 } else { d.len() };
        cx.eng.tick((hay.low.len() + long) as u64 / 8 + 1)?;
    }
    while out.len() <= MAX_TEXT {
        let mut best: Option<(usize, usize)> = None;
        cx.eng.tick(delims.len() as u64)?;
        for (d, next) in delims.iter().zip(&mut next) {
            if next.is_some_and(|p| p < at) {
                *next = hay.find(d, at);
                let seen = next.unwrap_or(hay.low.len()).saturating_sub(at);
                cx.eng.tick((seen + d.len()) as u64 / 8 + 1)?;
            }
            if let Some(i) = *next {
                if best.is_none_or(|(bi, bl)| i < bi || (i == bi && d.len() > bl)) {
                    best = Some((i, d.len()));
                }
            }
        }
        let Some((i, l)) = best else { break };
        out.push((i, l));
        at = i + l;
    }
    Ok(out)
}

fn before_after(cx: &mut Cx, a: &[Value], before: bool) -> R<Value> {
    let text = cx.text(&a[0])?;
    let delims = delimiters(cx, &a[1])?;
    let instance = match a.get(2) {
        Some(Value::Empty) | None => 1,
        Some(v) => cx.int(v)?,
    };
    let (insensitive, match_end) = (either(cx, a.get(3))?, either(cx, a.get(4))?);
    if matches!(a.get(5), Some(Value::Array(_))) {
        // One written out is gone through in another way than one calculated.
        return Err(open_question("for an array in place of what is not found"));
    }
    let not_found = || match a.get(5) {
        Some(v) => Ok(v.clone()),
        None => Err(ErrKind::NA.into()),
    };
    let long = |s: &str| s.encode_utf16().count() as u64;
    let size = long(&text);
    if text.is_empty()
        || instance == 0
        || instance.unsigned_abs() > size
        || delims.iter().any(|d| long(d) > size)
    {
        return Err(ErrKind::Value.into());
    }
    if delims.len() > 1 && delims.iter().any(String::is_empty) {
        return Err(open_question("for nothing among several delimiters"));
    }
    if delims.iter().all(String::is_empty) {
        return txt(if before == (instance > 0) {
            String::new()
        } else {
            text
        });
    }
    let hay = Hay::new(&text, insensitive);
    let capital = insensitive && delims.iter().any(|d| d.contains('Σ'));
    let delims: Vec<String> = delims
        .into_iter()
        .map(|d| if insensitive { lower(&d) } else { d })
        .collect();
    let hits = cuts(cx, &hay, &delims)?;
    last_sigma(&text, capital);
    let n = instance.unsigned_abs() as usize;
    let pos = if n <= hits.len() {
        Some(if instance > 0 {
            hits[n - 1]
        } else {
            hits[hits.len() - n]
        })
    } else if match_end && n == hits.len() + 1 {
        None
    } else {
        return not_found();
    };
    let out = match pos {
        Some((p, len)) => {
            if before {
                hay.part(0, p)
            } else {
                hay.part(p + len, hay.low.len())
            }
        }
        // The end of the text counts as one more delimiter.
        None => {
            if before == (instance > 0) {
                &text[..]
            } else {
                ""
            }
        }
    };
    txt(out.to_owned())
}

pub const FUNCS: &[FuncDef] = &[
    func("LENB", 1, 1, ALL, |cx, a| in_bytes(cx, "LEN", a)),
    func("LEFTB", 1, 2, ALL, |cx, a| in_bytes(cx, "LEFT", a)),
    func("RIGHTB", 1, 2, ALL, |cx, a| in_bytes(cx, "RIGHT", a)),
    func("MIDB", 3, 3, ALL, |cx, a| in_bytes(cx, "MID", a)),
    func("FINDB", 2, 3, ALL, |cx, a| in_bytes(cx, "FIND", a)),
    func("SEARCHB", 2, 3, ALL, |cx, a| in_bytes(cx, "SEARCH", a)),
    func("REPLACEB", 4, 4, ALL, |cx, a| in_bytes(cx, "REPLACE", a)),
    func("BAHTTEXT", 1, 1, ALL, |cx, a| {
        let x = cx.num(&a[0])?;
        txt(baht(x)?)
    }),
    func("LEN", 1, 1, ALL, |cx, a| {
        Ok(Value::Num(cx.text(&a[0])?.encode_utf16().count() as f64))
    }),
    func("LOWER", 1, 1, ALL, |cx, a| {
        let s = cx.text(&a[0])?;
        let mut out = String::with_capacity(s.len());
        let mut chars = s.chars().peekable();
        while let Some(c) = chars.next() {
            let last = !chars.peek().is_some_and(|c| c.is_alphabetic());
            out.push(small(c, last));
        }
        txt(out)
    }),
    func("UPPER", 1, 1, ALL, |cx, a| {
        let s = cx.text(&a[0])?;
        let mut out = String::with_capacity(s.len());
        for c in s.chars() {
            out.push(large(c)?);
        }
        txt(out)
    }),
    func("PROPER", 1, 1, ALL, |cx, a| {
        let s = cx.text(&a[0])?;
        let mut out = String::with_capacity(s.len());
        let mut start = true;
        let mut chars = s.chars().peekable();
        while let Some(c) = chars.next() {
            if c.is_alphabetic() {
                if start {
                    out.push(large(small(c, false))?);
                } else {
                    let last = !chars.peek().is_some_and(|c| c.is_alphabetic());
                    out.push(small(c, last));
                }
                start = false;
            } else {
                out.push(c);
                start = true;
            }
        }
        txt(out)
    }),
    func("TRIM", 1, 1, ALL, |cx, a| {
        let s = cx.text(&a[0])?;
        txt(s
            .split(' ')
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join(" "))
    }),
    func("CLEAN", 1, 1, ALL, |cx, a| {
        txt(cx.text(&a[0])?.chars().filter(|c| *c >= ' ').collect())
    }),
    func("LEFT", 1, 2, ALL, |cx, a| {
        // Signs are counted whole here, unlike in MID.
        let s = cx.text(&a[0])?;
        let n = count_arg(cx, a.get(1), 1)?;
        let end = s.char_indices().nth(n).map_or(s.len(), |c| c.0);
        txt(s[..end].to_owned())
    }),
    func("RIGHT", 1, 2, ALL, |cx, a| {
        let s = cx.text(&a[0])?;
        let start = match count_arg(cx, a.get(1), 1)? {
            0 => s.len(),
            n => s.char_indices().rev().nth(n - 1).map_or(0, |c| c.0),
        };
        txt(s[start..].to_owned())
    }),
    func("MID", 3, 3, ALL, |cx, a| {
        let u = units(&cx.text(&a[0])?);
        let (start, n) = (place_arg(cx, &a[1])?, place_arg(cx, &a[2])?);
        if start < 1 {
            return Err(ErrKind::Value.into());
        }
        let s = (start - 1).min(u.len());
        let e = s.saturating_add(n).min(u.len());
        txt(from_units(&u[s..e])?)
    }),
    func("CONCATENATE", 1, MANY, ALL, |cx, a| {
        let mut out = String::new();
        for v in a {
            out.push_str(&cx.text(v)?);
            if out.len() > MAX_TEXT * 4 {
                return Err(ErrKind::Value.into());
            }
        }
        txt(out)
    }),
    func("CONCAT", 1, MANY, NONE, |cx, a| {
        join_all(cx, a, &[String::new()], false)
    }),
    func("TEXTJOIN", 3, MANY, 0b10, |cx, a| {
        // Several delimiters take turns.
        let delims = delimiters(cx, &a[0])?;
        let ignore = cx.boolean(&a[1])?;
        join_all(cx, &a[2..], &delims, ignore)
    }),
    func("REPT", 2, 2, ALL, |cx, a| {
        let s = cx.text(&a[0])?;
        let n = cx.num(&a[1])?.min(1e9);
        if n < 0.0 {
            return Err(ErrKind::Value.into());
        }
        let n = n.trunc() as usize;
        if s.encode_utf16().count().saturating_mul(n) > MAX_TEXT {
            return Err(ErrKind::Value.into());
        }
        txt(s.repeat(n))
    }),
    func("EXACT", 2, 2, ALL, |cx, a| {
        Ok(Value::Bool(cx.text(&a[0])? == cx.text(&a[1])?))
    }),
    func("FIND", 2, 3, ALL, |cx, a| {
        let needle = units(&cx.text(&a[0])?);
        let hay = units(&cx.text(&a[1])?);
        let start = match a.get(2) {
            Some(v) => cx.int(v)?,
            None => 1,
        };
        if start < 1 || start as usize > hay.len() + 1 {
            return Err(ErrKind::Value.into());
        }
        cx.eng.tick(hay.len() as u64 / 8 + 1)?;
        match find_units(&hay, &needle, start as usize - 1) {
            Some(i) => Ok(Value::Num(i as f64 + 1.0)),
            None => Err(ErrKind::Value.into()),
        }
    }),
    func("SEARCH", 2, 3, ALL, |cx, a| {
        let needle = lower(&cx.text(&a[0])?);
        let text = cx.text(&a[1])?;
        let start = match a.get(2) {
            Some(v) => cx.int(v)?,
            None => 1,
        };
        if start < 1 || start as usize > text.encode_utf16().count() + 1 {
            return Err(ErrKind::Value.into());
        }
        let start = start as usize - 1;
        // The first character that begins there or later.
        let mut begin = text.len();
        let mut unit = 0;
        for (i, c) in text.char_indices() {
            if unit >= start {
                begin = i;
                break;
            }
            unit += c.len_utf16();
        }
        let found = |place: usize| -> R<Value> {
            let before = text.get(..place).unwrap_or_default().encode_utf16().count();
            Ok(Value::Num(before as f64 + 1.0))
        };
        let hay = Hay::new(&text, true);
        if !(text.is_ascii() && needle.is_ascii()) {
            // Whether Excel may find it where it is not written so.
            let rest = text.get(begin..).unwrap_or_default();
            let wild = needle.contains(['*', '?', '~']);
            let signs: String = order::folded(rest, false).collect();
            let wanted: String = order::folded(&needle, false).collect();
            cx.eng.tick(text.len() as u64 / 2 + 1)?;
            let low = lower(rest);
            if wild && (signs != low || wanted != needle)
                || rest.contains(order::is_radical)
                || needle.contains(order::is_radical)
                || !wild && signs.matches(&wanted).count() != low.matches(&needle).count()
            {
                order::note();
            }
        }
        if !needle.contains(['*', '?', '~']) {
            let at = hay.find(&needle, hay.place_of(begin));
            return match at.and_then(|at| hay.place(at)) {
                Some(place) => found(place),
                None => Err(ErrKind::Value.into()),
            };
        }
        // With wildcards: the first place from which the pattern fits.
        let mut pattern: Vec<char> = needle.chars().take(255).collect();
        pattern.push('*');
        let pattern = Wild::new(&pattern);
        let rest = text.get(begin..).unwrap_or_default();
        let low: Vec<char> = lower(rest).chars().collect();
        let mut at = 0;
        for (i, c) in rest.char_indices() {
            let (fits, turns) = pattern.fits(&low[at..]);
            cx.eng.tick(1 + turns as u64 / 2)?;
            if fits {
                return found(begin + i);
            }
            at += c.to_lowercase().count();
        }
        Err(ErrKind::Value.into())
    }),
    func("SUBSTITUTE", 3, 4, ALL, |cx, a| {
        let text = cx.text(&a[0])?;
        let old = cx.text(&a[1])?;
        let new = cx.text(&a[2])?;
        if old.is_empty() {
            return txt(text);
        }
        match a.get(3) {
            None => {
                let count = text.matches(&old).count();
                if text.len() + count.saturating_mul(new.len()) > MAX_TEXT * 4 {
                    return Err(ErrKind::Value.into());
                }
                txt(text.replace(&old, &new))
            }
            Some(v) => {
                let n = near_place_arg(cx, v)?;
                if n < 1 || matches!(v, Value::Bool(_)) {
                    return Err(ErrKind::Value.into());
                }
                match text.match_indices(&old).nth(n - 1) {
                    Some((i, _)) => txt(format!("{}{}{}", &text[..i], new, &text[i + old.len()..])),
                    None => txt(text),
                }
            }
        }
    }),
    func("REPLACE", 4, 4, ALL, |cx, a| {
        let u = units(&cx.text(&a[0])?);
        let (start, n) = (near_place_arg(cx, &a[1])?, near_place_arg(cx, &a[2])?);
        let new = cx.text(&a[3])?;
        if start < 1 {
            return Err(ErrKind::Value.into());
        }
        let s = (start - 1).min(u.len());
        let e = s.saturating_add(n).min(u.len());
        txt(format!(
            "{}{}{}",
            from_units(&u[..s])?,
            new,
            from_units(&u[e..])?
        ))
    }),
    func("TEXT", 2, 2, ALL, |cx, a| {
        let code = cx.text(&a[1])?;
        let v = cx.scalar(&a[0])?;
        // Hundreds of digits take their time.
        let digits = matches!(&v, Value::Num(n) if n.abs() > 1e21);
        cx.eng
            .tick(code.len() as u64 + if digits { 300 } else { 0 })?;
        if mixes_text(&code) {
            return Err(ErrKind::Value.into());
        }
        // So long that no cell could hold it.
        if let Value::Text(s) = &v {
            let marks = code.matches('@').count() as u64;
            cx.eng.tick(marks.min(4) * s.len() as u64 / 4)?;
            if marks > 4 && marks * s.len() as u64 > 4 * 4 * MAX_TEXT as u64 {
                return Err(open_question("for so long a text in this format"));
            }
        }
        let show = |v: &Value| crate::numfmt::text_value(&code, v, cx.eng.from_1904);
        // A text that says a number is shown as that number.
        let said = match &v {
            Value::Text(s) => parse_number(s).map(Value::Num),
            _ => None,
        };
        let shown = match &said {
            Some(n) => show(n),
            None => show(&v),
        };
        match shown {
            Ok(s) => txt(s),
            Err(NotShown::Never) => Err(ErrKind::Value.into()),
            Err(NotShown::Unsure) => Err(open_question("for this number in this format")),
        }
    }),
    func("VALUE", 1, 1, ALL, |cx, a| match cx.scalar(&a[0])? {
        Value::Num(n) => Ok(Value::Num(n)),
        Value::Text(s) => parse_number(&s)
            .map(Value::Num)
            .ok_or_else(|| ErrKind::Value.into()),
        Value::Empty => Ok(Value::Num(0.0)),
        _ => Err(ErrKind::Value.into()),
    }),
    func("NUMBERVALUE", 1, 3, ALL, |cx, a| {
        let text = cx.text(&a[0])?;
        let dec = match a.get(1) {
            Some(v) => cx.text(v)?.chars().next().unwrap_or('.'),
            None => '.',
        };
        let group = match a.get(2) {
            Some(v) => cx.text(v)?.chars().next().unwrap_or(','),
            None => ',',
        };
        if dec == group {
            if a.len() < 3 {
                return Err(open_question(
                    "for a separator that is not named, which depends on the language of the system",
                ));
            }
            return Err(ErrKind::Value.into());
        }
        let named = |c: char| c == dec || c == group;
        if text.contains(|c| matches!(c, ',' | '.') && !named(c)) {
            return Err(open_question(
                "for a separator that is not named, which depends on the language of the system",
            ));
        }
        let mut s = String::new();
        let mut percents = 0;
        let mut seen_dec = false;
        for c in text.chars().filter(|c| !c.is_whitespace()) {
            if c == dec {
                if seen_dec {
                    return Err(ErrKind::Value.into());
                }
                seen_dec = true;
                s.push('.');
            } else if c == group {
                if seen_dec {
                    return Err(ErrKind::Value.into());
                }
            } else if c == '%' {
                percents += 1;
            } else {
                s.push(c);
            }
        }
        if s.is_empty() {
            return Ok(Value::Num(0.0));
        }
        let n = parse_number(&s).ok_or(ErrKind::Value)?;
        Ok(Value::Num(n / 100f64.powi(percents.min(100))))
    }),
    func("CHAR", 1, 1, ALL, |cx, a| {
        let n = cx.int(&a[0])?;
        let c = match n {
            1..=127 => char::from(n as u8),
            128..=159 => CP1252[(n - 128) as usize],
            160..=255 => char::from(n as u8),
            _ => return Err(ErrKind::Value.into()),
        };
        txt(c.to_string())
    }),
    func("CODE", 1, 1, ALL, |cx, a| {
        let s = cx.text(&a[0])?;
        let c = s.chars().next().ok_or(ErrKind::Value)?;
        let n = match CP1252.iter().position(|x| *x == c) {
            Some(i) => i as u32 + 128,
            None if (c as u32) < 256 => c as u32,
            // What Windows cannot show in its own code page reads as "?".
            None => 63,
        };
        Ok(Value::Num(f64::from(n)))
    }),
    func("UNICHAR", 1, 1, ALL, |cx, a| {
        let n = cx.int_cut(&a[0])?;
        match u32::try_from(n)
            .ok()
            .filter(|n| *n > 0)
            .and_then(char::from_u32)
        {
            Some(c) => txt(c.to_string()),
            None => Err(ErrKind::Value.into()),
        }
    }),
    func("UNICODE", 1, 1, ALL, |cx, a| {
        let s = cx.text(&a[0])?;
        let c = s.chars().next().ok_or(ErrKind::Value)?;
        Ok(Value::Num(f64::from(c as u32)))
    }),
    func("FIXED", 1, 3, ALL, |cx, a| {
        let n = cx.num(&a[0])?;
        let d = match a.get(1) {
            Some(v) => cut(cx.num(v)?).clamp(-1e3, 1e3) as i64,
            None => 2,
        };
        let no_commas = match a.get(2) {
            Some(v) => cx.boolean(v)?,
            None => false,
        };
        if d > 127 {
            return Err(ErrKind::Value.into());
        }
        txt(fixed(n, d.max(-127) as i32, !no_commas))
    }),
    func("DOLLAR", 1, 2, ALL, |cx, a| {
        let n = cx.num(&a[0])?;
        let d = match a.get(1) {
            Some(v) => cut(cx.num(v)?).clamp(-1e3, 1e3) as i64,
            None => 2,
        };
        if d > 127 {
            return Err(ErrKind::Value.into());
        }
        let body = fixed(n.abs(), d.max(-127) as i32, true);
        txt(if round_half(n, d.max(-127) as i32) < 0.0 {
            format!("(${body})")
        } else {
            format!("${body}")
        })
    }),
    func_e("T", 1, 1, ALL, |cx, a| match cx.scalar(&a[0])? {
        Value::Text(s) => Ok(Value::Text(s)),
        Value::Err(e) => Ok(Value::Err(e)),
        _ => Ok(Value::text("")),
    }),
    func_e("VALUETOTEXT", 1, 2, ALL, |cx, a| {
        let strict = either(cx, a.get(1))?;
        match cx.scalar(&a[0])? {
            Value::Err(e) => Ok(Value::text(e.as_str())),
            Value::Text(s) if strict => txt(format!("\"{}\"", s.replace('"', "\"\""))),
            Value::Num(n) => txt(general(n)),
            other => txt(to_text(&other)?),
        }
    }),
    func("ARRAYTOTEXT", 1, 2, 0b10, |cx, a| {
        let strict = either(cx, a.get(1))?;
        given(&a[..1])?;
        filled(cx, &a[..1])?;
        let arr = cx.array(&a[0])?;
        cx.eng.tick(arr.data.len() as u64 / 4 + 1)?;
        let mut out = String::new();
        if strict {
            out.push('{');
        }
        for (i, v) in arr.data.iter().enumerate() {
            if i > 0 {
                out.push_str(match (strict, i % arr.cols) {
                    (false, _) => ", ",
                    (true, 0) => ";",
                    (true, _) => ",",
                });
            }
            match v {
                Value::Text(s) if strict => {
                    out.push('"');
                    out.push_str(&s.replace('"', "\"\""));
                    out.push('"');
                }
                Value::Err(e) => out.push_str(e.as_str()),
                v => out.push_str(&to_text(v)?),
            }
            if out.len() > MAX_TEXT * 4 {
                return Err(ErrKind::Value.into());
            }
        }
        if strict {
            out.push('}');
        }
        txt(out)
    }),
    func("ENCODEURL", 1, 1, ALL, |cx, a| {
        let mut out = String::new();
        for b in cx.text(&a[0])?.bytes() {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                out.push(char::from(b));
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        txt(out)
    }),
    func("TEXTBEFORE", 2, 6, 0b01_1101, |cx, a| {
        before_after(cx, a, true)
    }),
    func("TEXTAFTER", 2, 6, 0b01_1101, |cx, a| {
        before_after(cx, a, false)
    }),
    func_a("TEXTSPLIT", 2, 6, 0b01_1001, |cx, a| {
        if matches!(a.get(5), Some(Value::Array(_))) {
            return Err(ErrKind::Value.into());
        }
        let text = cx.text(&a[0])?;
        if text.is_empty() {
            return Err(ErrKind::Calc.into());
        }
        let delims = |v: Option<&Value>| -> R<Vec<String>> {
            match v {
                Some(Value::Empty) | None => Ok(Vec::new()),
                Some(v) => {
                    filled(cx, std::slice::from_ref(v))?;
                    let all = delimiters(cx, v)?;
                    if all.iter().any(String::is_empty) {
                        return Err(ErrKind::Value.into());
                    }
                    Ok(all)
                }
            }
        };
        let col_delims = delims(a.get(1))?;
        let row_delims = delims(a.get(2))?;
        let ignore_empty = match a.get(3) {
            Some(v) => cx.boolean(v)?,
            None => false,
        };
        let insensitive = either(cx, a.get(4))?;
        let pad = match a.get(5) {
            Some(v) => cx.scalar(v)?,
            None => Value::Err(ErrKind::NA),
        };
        let split = |s: &str, ds: &[String]| -> R<Vec<String>> {
            let hay = Hay::new(s, insensitive);
            last_sigma(s, insensitive && ds.iter().any(|d| d.contains('Σ')));
            let ds: Vec<String> = ds
                .iter()
                .map(|d| if insensitive { lower(d) } else { d.clone() })
                .collect();
            let mut parts = Vec::new();
            let mut at = 0;
            for (i, l) in cuts(cx, &hay, &ds)? {
                parts.push(hay.part(at, i).to_owned());
                at = i + l;
            }
            if parts.len() <= MAX_TEXT {
                parts.push(hay.part(at, hay.low.len()).to_owned());
            }
            if ignore_empty {
                parts.retain(|p| !p.is_empty());
            }
            Ok(parts)
        };
        cx.eng
            .tick(text.len() as u64 + (col_delims.len() + row_delims.len()) as u64)?;
        let rows = split(&text, &row_delims)?
            .iter()
            .map(|r| split(r, &col_delims))
            .collect::<R<Vec<Vec<String>>>>()?;
        let width = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
        let height = rows.len().max(1);
        if width.saturating_mul(height) > MAX_ARRAY_CELLS {
            return Err(Stop::Unknown(
                "the array is larger than Heseb calculates with".into(),
            ));
        }
        let mut data = Vec::with_capacity(width * height);
        for r in 0..height {
            for c in 0..width {
                data.push(match rows.get(r).and_then(|row| row.get(c)) {
                    Some(s) => Value::text(s),
                    None if rows.get(r).is_none_or(Vec::is_empty) && c == 0 => Value::text(""),
                    None => pad.clone(),
                });
            }
        }
        Ok(Array {
            rows: height,
            cols: width,
            data,
            more: 0,
        }
        .into_value())
    }),
];
