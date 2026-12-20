//! Letters and other signs beyond ASCII as Excel takes them: which are
//! letters, and how they are written large and small.
//!
//! The answers were compared with those of Excel. Where a sign belongs to a
//! writing that was not looked at, there is none.

use std::sync::LazyLock;

/// What a character is, as far as regular expressions ask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Upper,
    Lower,
    Letter,
    /// A sign above or below a letter.
    Mark,
    Digit,
    Number,
    /// Punctuation that joins words, such as `_`.
    Joiner,
    Punctuation,
    Symbol,
    Space,
    Control,
}

/// What a character is, if that is certain.
pub fn class(c: char) -> Option<Class> {
    if c.is_ascii() {
        return Some(match c {
            'a'..='z' => Class::Lower,
            'A'..='Z' => Class::Upper,
            '0'..='9' => Class::Digit,
            '_' => Class::Joiner,
            ' ' => Class::Space,
            '$' | '+' | '<' | '=' | '>' | '^' | '`' | '|' | '~' => Class::Symbol,
            c if c.is_ascii_punctuation() => Class::Punctuation,
            _ => Class::Control,
        });
    }
    let letter = || {
        if !c.is_alphabetic() {
            None
        } else if c.is_uppercase() {
            Some(Class::Upper)
        } else if c.is_lowercase() {
            Some(Class::Lower)
        } else {
            Some(Class::Letter)
        }
    };
    match c {
        '\u{80}'..='\u{9f}' => Some(Class::Control),
        '\u{a0}'
        | '\u{1680}'
        | '\u{2000}'..='\u{200a}'
        | '\u{2028}'
        | '\u{2029}'
        | '\u{202f}'
        | '\u{205f}'
        | '\u{3000}' => Some(Class::Space),
        '²' | '³' | '¹' | '¼'..='¾' | '\u{2460}'..='\u{249b}' => Some(Class::Number),
        '¡' | '§' | '«' | '¶' | '·' | '»' | '¿' => Some(Class::Punctuation),
        '¢'..='¦' | '¨' | '©' | '¬' | '®'..='±' | '´' | '¸' | '×' | '÷' => {
            Some(Class::Symbol)
        }
        'ª' | 'º' => Some(Class::Letter),
        'µ' | 'À'..='\u{24f}' => letter(),
        // Small letters set high, which are neither large nor small.
        '\u{2b0}'..='\u{2b8}' | 'ˆ' => Some(Class::Letter),
        '\u{250}'..='\u{2af}' => letter(),
        '˘'..='˝' => Some(Class::Symbol),
        '\u{300}'..='\u{344}' | '\u{346}'..='\u{36f}' | '\u{64b}'..='\u{65f}' => Some(Class::Mark),
        '\u{37a}' => None,
        '\u{370}'..='\u{3ff}'
        | '\u{400}'..='\u{481}'
        | '\u{48a}'..='\u{52f}'
        | '\u{531}'..='\u{556}'
        | '\u{561}'..='\u{586}'
        | '\u{5d0}'..='\u{5ea}'
        | '\u{620}'..='\u{64a}'
        | '\u{1e00}'..='\u{1fff}'
        | '\u{3041}'..='\u{3096}'
        | '\u{309d}'..='\u{309f}'
        | '\u{30a1}'..='\u{30fa}'
        | '\u{30fc}'..='\u{30ff}'
        | '\u{3400}'..='\u{4dbf}'
        | '\u{4e00}'..='\u{9fff}'
        | '\u{ac00}'..='\u{d7a3}'
        | '\u{ff21}'..='\u{ff3a}'
        | '\u{ff41}'..='\u{ff5a}'
        | '\u{ff66}'..='\u{ff9d}' => letter(),
        '\u{660}'..='\u{669}'
        | '\u{6f0}'..='\u{6f9}'
        | '\u{966}'..='\u{96f}'
        | '\u{ff10}'..='\u{ff19}' => Some(Class::Digit),
        '\u{2160}'..='\u{2182}' => Some(Class::Number),
        '\u{203f}' | '\u{2040}' | '\u{2054}' => Some(Class::Joiner),
        '\u{2044}' | '\u{2052}' => Some(Class::Symbol),
        '\u{2010}'..='\u{2027}'
        | '\u{2030}'..='\u{205e}'
        | '\u{3001}'..='\u{3003}'
        | '\u{3008}'..='\u{3011}' => Some(Class::Punctuation),
        '\u{20a0}'..='\u{20bf}'
        | '№'
        | '℃'
        | '℠'
        | '™'
        | '\u{2190}'..='\u{2307}'
        | '\u{230c}'..='\u{2328}'
        | '\u{232b}'..='\u{23ff}'
        | '\u{2500}'..='\u{2767}'
        | '\u{2794}'..='\u{27bf}'
        | '\u{1f300}'..='\u{1f64f}'
        | '\u{1f680}'..='\u{1f6c5}'
        | '\u{1f900}'..='\u{1f9ff}' => Some(Class::Symbol),
        _ => None,
    }
}

fn one(mut of: impl Iterator<Item = char>) -> Option<char> {
    of.next().filter(|_| of.next().is_none())
}

/// Greek letters with signs above them, of which Excel leaves some away in
/// capitals.
const fn accented(c: char) -> bool {
    matches!(
        c,
        '\u{386}' | '\u{388}'..='\u{390}' | '\u{3aa}'..='\u{3b0}' | '\u{3ca}'..='\u{3ce}'
            | '\u{3d3}' | '\u{3d4}' | '\u{1f00}'..='\u{1fff}'
    )
}

/// The large form of a letter, where Excel is known to write one. A letter
/// whose large form would be two stays as it is.
pub fn upper(c: char) -> Option<char> {
    match c {
        'µ' | 'ſ' => Some(c),
        c if c.is_ascii() => Some(c.to_ascii_uppercase()),
        c if accented(c) => None,
        c => Some(one(c.to_uppercase()).unwrap_or(c)),
    }
}

/// The small form of a letter.
pub fn lower(c: char) -> char {
    match c {
        'ẞ' => c,
        'İ' => 'i',
        c => one(c.to_lowercase()).unwrap_or(c),
    }
}

/// One spelling that stands for all of a letter where the case does not
/// count.
pub fn folded(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    // Neither the i without a dot nor the I with one is an i.
    if matches!(c, 'ı' | 'İ') {
        return c;
    }
    let up = one(c.to_uppercase()).unwrap_or(c);
    one(up.to_lowercase()).unwrap_or(up)
}

/// Letters that are another one where the case does not count, besides its
/// large and its small form.
const ODD: &str = "ẞſ\u{212a}\u{212b}\u{2126}µςϐϵϑ\u{3f4}ϰϖϱϕẛ\u{1fbe}ǅǈǋǲ\u{345}\u{1c80}\u{1c81}\u{1c82}\u{1c83}\u{1c84}\u{1c85}\u{1c86}\u{1c87}\u{1c88}ᾈᾉᾊᾋᾌᾍᾎᾏᾘᾙᾚᾛᾜᾝᾞᾟᾨᾩᾪᾫᾬᾭᾮᾯᾼῌῼ";

/// The same with what they are.
static ODD_ONES: LazyLock<Vec<(char, char)>> =
    LazyLock::new(|| ODD.chars().map(|c| (folded(c), c)).collect());

/// Whether something holds for one of the spellings of a letter.
pub fn any_spelling(c: char, mut holds: impl FnMut(char) -> bool) -> bool {
    let same = folded(c);
    holds(same)
        || one(same.to_uppercase()).is_some_and(|up| folded(up) == same && holds(up))
        || ODD_ONES.iter().any(|(f, odd)| *f == same && holds(*odd))
}

/// Whether a letter is a large and a small one in one sign, with the large
/// one first.
pub const fn title(c: char) -> bool {
    matches!(
        c,
        'ǅ' | 'ǈ' | 'ǋ' | 'ǲ' | '\u{1f88}'..='\u{1f8f}' | '\u{1f98}'..='\u{1f9f}'
            | '\u{1fa8}'..='\u{1faf}' | '\u{1fbc}' | '\u{1fcc}' | '\u{1ffc}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_spelling_is_missing() {
        let mut missing = Vec::new();
        for c in '\0'..=char::MAX {
            let f = folded(c);
            let usual = c == f || one(f.to_uppercase()) == Some(c);
            if !usual && !ODD.contains(c) {
                missing.push(format!("{:04x}", c as u32));
            }
        }
        assert!(missing.is_empty(), "{}", missing.join(" "));
    }

    #[test]
    fn letters() {
        assert_eq!(upper('ß'), Some('ß'));
        assert_eq!(upper('ä'), Some('Ä'));
        assert_eq!(upper('ÿ'), Some('Ÿ'));
        assert_eq!(upper('ı'), Some('I'));
        assert_eq!(upper('ά'), None);
        assert_eq!(lower('İ'), 'i');
        let all = |c: char| {
            let mut out = Vec::new();
            any_spelling(c, |x| {
                out.push(x);
                false
            });
            out
        };
        assert_eq!(all('ß'), ['ß', 'ẞ']);
        assert_eq!(all('ı'), ['ı']);
        assert_eq!(all('k'), ['k', 'K', '\u{212a}']);
        assert_eq!(all('Σ'), ['σ', 'Σ', 'ς']);
        assert_eq!(class('Ä'), Some(Class::Upper));
        assert_eq!(class('×'), Some(Class::Symbol));
    }
}
