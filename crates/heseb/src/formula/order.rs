//! Where Excel is not of one mind about the order of two texts, and about
//! whether they are the same.
//!
//! Excel for the Mac orders signs otherwise than Microsoft describes it for
//! Excel, and does not pass over hyphens and apostrophes. It also takes texts
//! for the same that are written with other characters: "ß" and "ss", a wide
//! letter and a plain one, a space that does not break and one that does. An
//! answer that hangs on that is left to the Excel that opens the workbook.

use std::cell::Cell;
use std::cmp::Ordering;
use std::sync::OnceLock;

use super::value::{Value, plain_letters, same_start};

thread_local! {
    static NOTED: Cell<bool> = const { Cell::new(false) };
}

/// Whether something was compared that Excel may see in another way, since
/// the last time this was asked.
pub fn take_noted() -> bool {
    NOTED.replace(false)
}

/// Notes that the result hangs on such a comparison.
pub fn note() {
    NOTED.set(true);
}

/// What two values were compared for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    /// Which comes first.
    First,
    /// Whether they are the same.
    Same,
    /// Whether they are the same character by character, as `MATCH` and
    /// `SEARCH` do: for them "ß" is not "ss".
    SameSigns,
}

/// Looks at a comparison that gave `order` and notes it if Excel may see it
/// in another way. Gives the steps it counts as.
pub fn check(a: &Value, b: &Value, order: Ordering, asked: Asked) -> u64 {
    match (a, b) {
        (Value::Text(a), Value::Text(b)) => check_texts(a, b, order, asked),
        _ => 0,
    }
}

/// The same for texts.
pub fn check_texts(a: &str, b: &str, order: Ordering, asked: Asked) -> u64 {
    if order == Ordering::Equal || NOTED.get() {
        return 0;
    }
    let start = same_start(a, b);
    let (a, b) = (&a[start..], &b[start..]);
    if asked == Asked::First {
        if let (Some(x), Some(y)) = (a.bytes().next(), b.bytes().next())
            && x.is_ascii_alphanumeric()
            && y.is_ascii_alphanumeric()
            && !x.eq_ignore_ascii_case(&y)
        {
            return 0;
        }
        let mut seen = 0;
        let mac = on_the_mac(a, b, &mut seen);
        if mac != Some(order) {
            note();
        }
        return match a.is_ascii() && b.is_ascii() {
            true => seen / 4,
            false => seen * 3,
        };
    }
    // Only upper and lower case may be what differs first.
    let (mut x, mut y) = (a.chars(), b.chars());
    let (mut p, mut q) = (a, b);
    let mut seen = 0;
    while let (Some(c), Some(d)) = (x.next(), y.next())
        && c.to_lowercase().eq(d.to_lowercase())
    {
        (p, q) = (x.as_str(), y.as_str());
        seen += 1;
    }
    if !perhaps(p, q) {
        return seen / 4;
    }
    if twins(p, q, asked == Asked::Same) {
        note();
    }
    (a.len() + b.len()) as u64 / 4
}

/// Whether the first characters, in which two texts differ, can be the same
/// for Excel at all.
fn perhaps(a: &str, b: &str) -> bool {
    let odd = |s: &str| {
        let mut two = s.chars().flat_map(char::to_lowercase);
        let odd = |c| c != small(c) || is_mark(c) || is_radical(c);
        two.next().is_some_and(odd) || two.next().is_some_and(is_mark)
    };
    let plain = |s: &str| s.bytes().take(8).all(|b| b.is_ascii());
    !(plain(a) && plain(b)) && (odd(a) || odd(b))
}

/// Accents, and the letters of Korean syllables, as characters of their own.
const fn is_mark(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{1100}'..='\u{11ff}')
}

/// The parts of Chinese characters, each the same as one that is a character
/// by itself.
pub const fn is_radical(c: char) -> bool {
    matches!(c, '\u{2e80}'..='\u{2fd5}')
}

/// The characters in lower case that a character is the same as: itself, or
/// those it is another way to write.
struct Signs([char; 4], usize);

impl Iterator for Signs {
    type Item = char;
    fn next(&mut self) -> Option<char> {
        let c = *self.0.get(self.1).filter(|c| **c != '\0')?;
        self.1 += 1;
        Some(c)
    }
}

const NARROW: &str = "ヲァィゥェォャュョッーアイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワン゙゚";
const VOICED: &str = "ガギグゲゴザジズゼゾダヂヅデドバビブベボ";
const HALF_VOICED: &str = "パピプペポ";

/// A character that Excel takes for another one, as that one.
fn small(c: char) -> char {
    let at = c as u32;
    let moved = |by: u32| char::from_u32(by).unwrap_or(c);
    match c {
        '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}' => {
            ' '
        }
        '！'..='～' => moved(at - 0xfee0).to_ascii_lowercase(),
        'ぁ'..='ゖ' => moved(at + 0x60),
        'ｦ'..='ﾟ' => NARROW.chars().nth((at - 0xff66) as usize).unwrap_or(c),
        '¹' => '1',
        '²' => '2',
        '³' => '3',
        '⁰' | '₀' | '⓪' => '0',
        '⁴'..='⁹' => moved(at - 0x2070 + 48),
        '₁'..='₉' => moved(at - 0x2080 + 48),
        '①'..='⑨' => moved(at - 0x2460 + 49),
        'ª' => 'a',
        'º' => 'o',
        'µ' => 'μ',
        'ς' => 'σ',
        'ſ' => 's',
        // Excel passes over them. This one stands for nothing.
        '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}' | '\u{fe00}'..='\u{fe0f}' => {
            '\0'
        }
        // These are the same as several characters.
        'ß' | 'ﬀ'..='ﬆ' | '™' | '…' | '№' | '℃' | 'ǆ' | 'ⅰ'..='ⅻ' => '\u{1}',
        _ => c,
    }
}

fn signs(c: char, several: bool) -> Signs {
    let one = small(c);
    if one != '\u{1}' {
        let base = |by: u32, mark: char| {
            let base = char::from_u32(one as u32 - by).unwrap_or(one);
            Signs([base, mark, '\0', '\0'], 0)
        };
        return match one {
            'ヴ' => Signs(['ウ', '゙', '\0', '\0'], 0),
            'ガ'..='ド' | 'バ'..='ポ' if VOICED.contains(one) => base(1, '゙'),
            'パ'..='ポ' if HALF_VOICED.contains(one) => base(2, '゚'),
            _ => Signs([one, '\0', '\0', '\0'], 0),
        };
    }
    let said = match c {
        _ if !several => "",
        'ß' => "ss",
        'ﬀ' => "ff",
        'ﬁ' => "fi",
        'ﬂ' => "fl",
        'ﬃ' => "ffi",
        'ﬄ' => "ffl",
        'ﬅ' | 'ﬆ' => "st",
        '™' => "tm",
        '…' => "...",
        '№' => "no",
        '℃' => "°c",
        'ǆ' => "dž",
        _ => *[
            "i", "ii", "iii", "iv", "v", "vi", "vii", "viii", "ix", "x", "xi", "xii",
        ]
        .get((c as u32).wrapping_sub(0x2170) as usize)
        .unwrap_or(&""),
    };
    let mut out = ['\0'; 4];
    for (to, from) in out.iter_mut().zip(said.chars()) {
        *to = from;
    }
    if said.is_empty() {
        out[0] = c;
    }
    Signs(out, 0)
}

/// A text with each character as the one Excel takes it for.
pub fn folded(s: &str, several: bool) -> impl Iterator<Item = char> + '_ {
    s.chars()
        .flat_map(char::to_lowercase)
        .flat_map(move |c| signs(c, several))
}

/// Whether Excel for the Mac takes two texts for the same that are not.
fn twins(a: &str, b: &str, several: bool) -> bool {
    if a.contains(is_mark) == b.contains(is_mark) {
        return alike(folded(a, several), folded(b, several));
    }
    several
        && alike(
            folded(a, several).flat_map(apart),
            folded(b, several).flat_map(apart),
        )
}

fn alike(mut a: impl Iterator<Item = char>, mut b: impl Iterator<Item = char>) -> bool {
    loop {
        match (a.next(), b.next()) {
            (None, None) => return true,
            (Some(p), Some(q))
                if p == q
                    || is_radical(p) && q.is_alphabetic()
                    || is_radical(q) && p.is_alphabetic() => {}
            _ => return false,
        }
    }
}

/// A character whose accent is a character of its own. Which accent it is is
/// not looked at.
fn apart(c: char) -> impl Iterator<Item = char> {
    let plain = if c.is_ascii() { "" } else { plain_letters(c) };
    let syllable = (c as u32).wrapping_sub(0xac00);
    let (first, rest) = match c {
        '가'..='힣' => {
            let part = |from: u32, n: u32| char::from_u32(from + n);
            let last = syllable % 28;
            let last = (last > 0).then(|| part(0x11a7, last)).flatten();
            let middle = part(0x1161, syllable % 588 / 28);
            (part(0x1100, syllable / 588), [middle, last])
        }
        '\u{300}'..='\u{36f}' => (Some('\u{301}'), [None; 2]),
        _ if plain.is_empty() => (Some(c), [None; 2]),
        _ => (None, [Some('\u{301}'), None]),
    };
    plain.chars().chain(first).chain(rest.into_iter().flatten())
}

/// Whether some of the texts are the same for Excel for the Mac and not for
/// others: then it is noted.
pub fn check_list<'a>(values: impl Iterator<Item = &'a Value>) {
    let mut seen: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut ascii: Vec<&str> = Vec::new();
    let values: Vec<&Value> = values.collect();
    if (values.iter()).all(|v| !matches!(v, Value::Text(t) if !t.is_ascii())) {
        return;
    }
    let radical = |v: &&Value| matches!(v, Value::Text(t) if t.contains(is_radical));
    if values.len() > 1 && values.iter().any(radical) {
        return note();
    }
    let marks = (values.iter()).any(|v| matches!(v, Value::Text(t) if t.contains(is_mark)));
    for v in values {
        let Value::Text(t) = v else { continue };
        if t.is_ascii() {
            ascii.push(t);
            continue;
        }
        let key: String = if marks {
            folded(t, true).flat_map(apart).collect()
        } else {
            folded(t, true).collect()
        };
        let low = t.to_lowercase();
        if seen.insert(key, low.clone()).is_some_and(|was| was != low) {
            return note();
        }
    }
    if seen.is_empty() {
        return;
    }
    let other = |t: &&str| {
        seen.get(&t.to_lowercase())
            .is_some_and(|was| !was.is_ascii())
    };
    if ascii.iter().any(other) {
        note();
    }
}

/// The signs in the order of Excel for the Mac, which it was asked for.
const SIGNS: &str =
    " _-–—,;:!¡?¿.·'‘’‚‹›\"“”„«»()[]{}§¶@*/\\&#%‰†‡•`´^¯¨¸°©®←→↑↓∑+±÷×<=≠>¬|¦~−√∞≤≥■▲●★✓¤¢$£¥€";
/// The signs in the order Microsoft describes for Excel.
const DESCRIBED: &str = " !\"#$%&()*,./:;?@[\\]^_`{|}~+<=>";

/// The place of a sign in the order that is described, if it is named there.
pub fn described(c: char) -> Option<u32> {
    let at = c.is_ascii().then(|| DESCRIBED.find(c)).flatten()?;
    Some(at as u32)
}

/// The place of a sign in the order of Excel for the Mac, if it is known.
fn sign(c: char) -> Option<u32> {
    // By character, one more than the place, so that none of them is looked
    // for in a long text.
    static PLACES: OnceLock<Vec<u8>> = OnceLock::new();
    let places = PLACES.get_or_init(|| {
        let most = SIGNS.chars().max().map_or(0, |c| c as usize);
        let mut places = vec![0; most + 1];
        for (i, c) in SIGNS.chars().enumerate() {
            places[c as usize] = i as u8 + 1;
        }
        places
    });
    let place = *places.get(c as usize)?;
    place.checked_sub(1).map(u32::from)
}

const DIGITS: u32 = 1000;
const LATIN: u32 = 2000;
const GREEK: u32 = 3000;
const CYRILLIC: u32 = 4000;
const HANGUL: u32 = 0x20_0000;
/// From here on the place is not known, only which characters are the same.
const OTHER: u32 = 0x40_0000;
/// And these come after all that are known.
const FOREIGN: u32 = 0x80_0000;

fn place(c: char) -> u32 {
    let at = c as u32;
    match c {
        '0'..='9' => DIGITS + at,
        'a'..='z' => LATIN + at,
        'α'..='ω' => GREEK + at - 0x3b1,
        'а'..='я' => CYRILLIC + at - 0x430,
        'ё' => CYRILLIC + 5,
        '가'..='힣' => HANGUL + at,
        _ => match sign(c) {
            Some(i) => i,
            None if at >= 0x590 && c.is_alphabetic() && !is_mark(c) => FOREIGN + at,
            None => OTHER + at,
        },
    }
}

/// The order of two texts in Excel for the Mac, if it is known and that of
/// the decisive signs is described for others at all.
fn on_the_mac(a: &str, b: &str, seen: &mut u64) -> Option<Ordering> {
    let places = |s| {
        folded(s, true)
            .flat_map(|c| {
                let plain = if c.is_ascii() || c == 'þ' {
                    ""
                } else {
                    plain_letters(c)
                };
                let own = (plain.is_empty() && !is_mark(c)).then_some(c);
                plain.chars().chain(own)
            })
            .map(|c| (c, place(c)))
    };
    let (mut x, mut y) = (places(a), places(b));
    loop {
        *seen += 1;
        let (p, q) = match (x.next(), y.next()) {
            (None, None) => break,
            (None, Some(_)) => return Some(Ordering::Less),
            (Some(_), None) => return Some(Ordering::Greater),
            (Some(p), Some(q)) => (p, q),
        };
        if p.1 == q.1 {
            continue;
        }
        let known = |p: u32| p < OTHER;
        let sure = match (known(p.1), known(q.1)) {
            // Two signs.
            (true, true) if p.1 < DIGITS && q.1 < DIGITS => {
                let named = |c| described(c).is_some() || matches!(c, '-' | '\'');
                named(p.0) && named(q.0)
            }
            (true, true) => true,
            (true, false) => q.1 >= FOREIGN,
            (false, true) => p.1 >= FOREIGN,
            (false, false) => false,
        };
        return sure.then(|| p.1.cmp(&q.1));
    }
    // Only accents are left, or other ways to write the same.
    if twins(a, b, true) {
        return None;
    }
    let low = |s| str::chars(s).flat_map(char::to_lowercase);
    let (p, q) = low(a).zip(low(b)).find(|(p, q)| p != q)?;
    match (p.is_ascii(), q.is_ascii()) {
        (true, false) => Some(Ordering::Less),
        (false, true) => Some(Ordering::Greater),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formula::value::text_cmp;

    fn noted(a: &str, b: &str, asked: Asked) -> bool {
        take_noted();
        check_texts(a, b, text_cmp(a, b), asked);
        take_noted()
    }

    #[test]
    fn what_hangs_on_the_order_of_signs() {
        for (a, b) in [
            ("co-op", "coop"),
            ("A-10", "A1"),
            ("-x", "x"),
            ("@x", "#x"),
            ("é", "è"),
            ("–x", "€x"),
            ("ß", "ss"),
            ("a b", "a\u{a0}b"),
            ("Äa", "åa"),
            ("²", "3"),
            ("中", "日"),
            ("þ", "z"),
        ] {
            let both = noted(a, b, Asked::First) && noted(b, a, Asked::First);
            assert!(both, "{a} {b}");
        }
        for (a, b) in [
            ("A-10", "A-9"),
            ("coop", "corn"),
            ("Ä", "B"),
            ("Ärger", "Arger"),
            ("x", "x y"),
            ("x y", "xa"),
            ("!x", "?x"),
            ("#x", "1"),
            ("€5", "a"),
            ("straße", "stratum"),
            ("ёж", "жук"),
            ("z", "α"),
            ("z", "中"),
            ("a", "A"),
            ("가", "나"),
        ] {
            let one = noted(a, b, Asked::First) || noted(b, a, Asked::First);
            assert!(!one, "{a} {b}");
        }
    }

    #[test]
    fn what_is_the_same_on_the_mac() {
        for (a, b) in [
            ("Ａ", "a"),
            ("ｶﾞ", "が"),
            ("xﬁy", "xfiy"),
            ("Straße", "STRASSE"),
            ("é", "e\u{301}"),
            ("a b", "a\u{a0}b"),
            ("x²", "x2"),
            ("™", "TM"),
            ("ς", "Σ"),
            ("a\u{200b}b", "ab"),
            ("Ⅷ", "viii"),
            ("①", "1"),
            ("각가", "\u{1100}\u{1161}\u{11a8}\u{1100}\u{1161}"),
            ("日本", "\u{2f47}本"),
        ] {
            assert!(noted(a, b, Asked::Same), "{a} {b}");
        }
        assert!(!noted("ß", "ss", Asked::SameSigns));
        assert!(noted("a b", "a\u{a0}b", Asked::SameSigns));
        for (a, b) in [
            ("près", "prés"),
            ("Ä", "A"),
            ("が", "か"),
            ("½", "1/2"),
            ("æ", "ae"),
            ("a", "b"),
            ("a\u{a0}b", "a c"),
            ("ß", "s"),
            ("e\u{301}", "e"),
        ] {
            assert!(!noted(a, b, Asked::Same), "{a} {b}");
        }
    }
}
