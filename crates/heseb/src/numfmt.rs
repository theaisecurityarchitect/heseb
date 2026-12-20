//! Number formats: `#,##0.00`, `0%`, `yyyy-mm-dd`, `[h]:mm`, `# ?/?`.
//!
//! A format code is always written the English way, with a point for the
//! decimals and a comma for the thousands; that is how files store it. The
//! [`Locale`] says how the result is shown.

use crate::date::{FROM_1904, MAX_SERIAL, shown_day, shown_weekday};
use crate::formula::value::{Value, general};

/// The longest format code Excel accepts.
pub const MAX_CODE_LEN: usize = 255;

/// How numbers and dates are shown in a language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Locale {
    /// The language code.
    pub lang: &'static str,
    /// The decimal separator.
    pub decimal: &'static str,
    /// The thousands separator.
    pub group: &'static str,
    /// The names of the months.
    pub months: [&'static str; 12],
    /// The names of the days, from Sunday.
    pub days: [&'static str; 7],
    /// The short names of the months.
    pub short_months: [&'static str; 12],
    /// The short names of the days, from Sunday.
    pub short_days: [&'static str; 7],
    /// The usual format of a date.
    pub date: &'static str,
    /// The usual format of a time.
    pub time: &'static str,
    /// Whether the currency sign stands after the number.
    pub currency_after: bool,
}

impl Locale {
    /// English, as in the United States.
    pub const EN: Self = Self {
        lang: "en",
        decimal: ".",
        group: ",",
        months: [
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ],
        days: [
            "Sunday",
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
        ],
        short_months: [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ],
        short_days: ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"],
        date: "yyyy-mm-dd",
        time: "hh:mm",
        currency_after: false,
    };

    /// German.
    pub const DE: Self = Self {
        lang: "de",
        decimal: ",",
        group: ".",
        months: [
            "Januar",
            "Februar",
            "März",
            "April",
            "Mai",
            "Juni",
            "Juli",
            "August",
            "September",
            "Oktober",
            "November",
            "Dezember",
        ],
        days: [
            "Sonntag",
            "Montag",
            "Dienstag",
            "Mittwoch",
            "Donnerstag",
            "Freitag",
            "Samstag",
        ],
        short_months: [
            "Jan", "Feb", "Mrz", "Apr", "Mai", "Jun", "Jul", "Aug", "Sep", "Okt", "Nov", "Dez",
        ],
        short_days: ["So", "Mo", "Di", "Mi", "Do", "Fr", "Sa"],
        date: "dd.mm.yyyy",
        time: "hh:mm",
        currency_after: true,
    };

    /// French.
    pub const FR: Self = Self {
        lang: "fr",
        decimal: ",",
        group: "\u{202f}",
        months: [
            "janvier",
            "février",
            "mars",
            "avril",
            "mai",
            "juin",
            "juillet",
            "août",
            "septembre",
            "octobre",
            "novembre",
            "décembre",
        ],
        days: [
            "dimanche", "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi",
        ],
        short_months: [
            "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.",
            "nov.", "déc.",
        ],
        short_days: ["dim.", "lun.", "mar.", "mer.", "jeu.", "ven.", "sam."],
        date: "dd/mm/yyyy",
        time: "hh:mm",
        currency_after: true,
    };

    /// Spanish.
    pub const ES: Self = Self {
        lang: "es",
        decimal: ",",
        group: ".",
        months: [
            "enero",
            "febrero",
            "marzo",
            "abril",
            "mayo",
            "junio",
            "julio",
            "agosto",
            "septiembre",
            "octubre",
            "noviembre",
            "diciembre",
        ],
        days: [
            "domingo",
            "lunes",
            "martes",
            "miércoles",
            "jueves",
            "viernes",
            "sábado",
        ],
        short_months: [
            "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sept", "oct", "nov", "dic",
        ],
        short_days: ["dom", "lun", "mar", "mié", "jue", "vie", "sáb"],
        date: "dd/mm/yyyy",
        time: "hh:mm",
        currency_after: true,
    };

    /// Italian.
    pub const IT: Self = Self {
        lang: "it",
        decimal: ",",
        group: ".",
        months: [
            "gennaio",
            "febbraio",
            "marzo",
            "aprile",
            "maggio",
            "giugno",
            "luglio",
            "agosto",
            "settembre",
            "ottobre",
            "novembre",
            "dicembre",
        ],
        days: [
            "domenica",
            "lunedì",
            "martedì",
            "mercoledì",
            "giovedì",
            "venerdì",
            "sabato",
        ],
        short_months: [
            "gen", "feb", "mar", "apr", "mag", "giu", "lug", "ago", "set", "ott", "nov", "dic",
        ],
        short_days: ["dom", "lun", "mar", "mer", "gio", "ven", "sab"],
        date: "dd/mm/yyyy",
        time: "hh:mm",
        currency_after: true,
    };

    /// Dutch.
    pub const NL: Self = Self {
        lang: "nl",
        decimal: ",",
        group: ".",
        months: [
            "januari",
            "februari",
            "maart",
            "april",
            "mei",
            "juni",
            "juli",
            "augustus",
            "september",
            "oktober",
            "november",
            "december",
        ],
        days: [
            "zondag",
            "maandag",
            "dinsdag",
            "woensdag",
            "donderdag",
            "vrijdag",
            "zaterdag",
        ],
        short_months: [
            "jan", "feb", "mrt", "apr", "mei", "jun", "jul", "aug", "sep", "okt", "nov", "dec",
        ],
        short_days: ["zo", "ma", "di", "wo", "do", "vr", "za"],
        date: "dd-mm-yyyy",
        time: "hh:mm",
        currency_after: false,
    };

    /// Portuguese.
    pub const PT: Self = Self {
        lang: "pt",
        decimal: ",",
        group: ".",
        months: [
            "janeiro",
            "fevereiro",
            "março",
            "abril",
            "maio",
            "junho",
            "julho",
            "agosto",
            "setembro",
            "outubro",
            "novembro",
            "dezembro",
        ],
        days: [
            "domingo",
            "segunda-feira",
            "terça-feira",
            "quarta-feira",
            "quinta-feira",
            "sexta-feira",
            "sábado",
        ],
        short_months: [
            "jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez",
        ],
        short_days: ["dom", "seg", "ter", "qua", "qui", "sex", "sáb"],
        date: "dd/mm/yyyy",
        time: "hh:mm",
        currency_after: true,
    };

    /// The languages Heseb has conventions for.
    pub const ALL: [Self; 7] = [
        Self::EN,
        Self::DE,
        Self::FR,
        Self::ES,
        Self::IT,
        Self::NL,
        Self::PT,
    ];

    /// The conventions of a language and a region, such as `de` and `CH`.
    /// Unknown languages get the English ones with ISO dates.
    pub fn find(lang: &str, region: Option<&str>) -> Self {
        let lang = lang.to_ascii_lowercase();
        let (lang, tag_region) = match lang.split_once(['-', '_']) {
            Some((l, r)) => (l.to_owned(), Some(r.to_ascii_uppercase())),
            None => (lang, None),
        };
        let region = region.map(str::to_ascii_uppercase).or(tag_region);
        let mut loc = Self::ALL
            .into_iter()
            .find(|l| l.lang == lang)
            .unwrap_or(Self::EN);
        match (loc.lang, region.as_deref()) {
            ("en", Some("US")) => loc.date = "m/d/yyyy",
            ("en", Some("GB" | "IE" | "AU" | "NZ" | "IN")) => loc.date = "dd/mm/yyyy",
            ("de" | "fr" | "it", Some("CH")) => {
                loc.decimal = ".";
                loc.group = "\u{2019}";
                loc.date = "dd.mm.yyyy";
                loc.currency_after = false;
            }
            ("pt", Some("BR")) => loc.currency_after = false,
            _ => {}
        }
        loc
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Lit(String),
    /// `0`, `#` or `?`.
    Digit(char),
    Point,
    /// A comma between digits.
    Group,
    Percent,
    /// `E+` or `E-`: the letter, and whether a plus is shown.
    Exp(char, bool),
    /// One of the figures 1 to 9 without quotes: the 8 of `# ?/8`.
    Figure(char),
    Slash,
    /// `_x`: a space as wide as a character.
    Pad,
    /// `*x`: fill the cell; nothing in plain text.
    Fill,
    At,
    General,
    Year(usize),
    /// Month or minute, decided later.
    M(usize),
    Month(usize),
    Minute(usize),
    Day(usize),
    Hour(usize),
    Second(usize),
    /// `[h]`, `[m]`, `[s]`: time passed, not time of day.
    Elapsed(char, usize),
    /// What stands for the morning and for the afternoon.
    AmPm(String, String),
}

impl Tok {
    /// Adds what stands for itself, whatever the number is.
    fn plain(&self, out: &mut String) {
        match self {
            Self::Lit(l) => out.push_str(l),
            Self::Figure(c) => out.push(*c),
            Self::Pad => out.push(' '),
            Self::Percent => out.push('%'),
            _ => {}
        }
    }

    /// How many spaces stand for this where a fraction is left out.
    fn width(&self) -> usize {
        match self {
            Self::Lit(l) => l.chars().count(),
            Self::Digit(_) | Self::Figure(_) | Self::Pad | Self::Slash => 1,
            _ => 0,
        }
    }
}

/// Why a number is not shown in a format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotShown {
    /// Excel does not show it either: a date before 1900.
    Never,
    /// What Excel shows is not known for certain.
    Unsure,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Cond {
    Lt(f64),
    Le(f64),
    Gt(f64),
    Ge(f64),
    Eq(f64),
    Ne(f64),
}

impl Cond {
    fn limit(self) -> f64 {
        match self {
            Self::Lt(n) | Self::Le(n) | Self::Gt(n) | Self::Ge(n) | Self::Eq(n) | Self::Ne(n) => n,
        }
    }

    fn holds(self, x: f64) -> bool {
        match self {
            Self::Lt(n) => x < n,
            Self::Le(n) => x <= n,
            Self::Gt(n) => x > n,
            Self::Ge(n) => x >= n,
            Self::Eq(n) => x == n,
            Self::Ne(n) => x != n,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
struct Section {
    toks: Vec<Tok>,
    cond: Option<Cond>,
    names: Names,
}

/// The language a section asks for with `[$-407]`, for its names of months
/// and days.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Names {
    /// None: that of the workbook.
    #[default]
    Own,
    /// What is set in the system, for dates and times alike.
    System,
    /// Other figures or another calendar, or something nobody knows here.
    Other,
    /// One that Heseb has names for.
    In(&'static Locale),
    Unknown,
}

/// The languages with names of their own.
const NAMED: [&Locale; 7] = [
    &Locale::EN,
    &Locale::DE,
    &Locale::FR,
    &Locale::ES,
    &Locale::IT,
    &Locale::NL,
    &Locale::PT,
];

impl Names {
    /// Reads what follows `[$-`: the number of a language or its name.
    fn read(tag: &str) -> Self {
        let tag = tag.to_ascii_lowercase();
        if tag.is_empty() {
            return Self::Own;
        }
        if let Ok(code) = u32::from_str_radix(&tag, 16) {
            // The long date and the time of the system.
            if matches!(code, 0xf800 | 0xf400) {
                return Self::System;
            }
            // Above the language stand a calendar and the figures. 1 is the
            // usual one for both.
            if (code >> 16) & 0xff > 1 || code >> 24 > 1 {
                return Self::Other;
            }
            let code = code & 0xffff;
            if code == 0 {
                return Self::Own;
            }
            // The lower ten bits are the language, the next six the region.
            let lang: &Locale = match (code & 0x3ff, code >> 10) {
                (0x09, 0..=0x3f) => &Locale::EN,
                // Austria has another January.
                (0x07, 1 | 2 | 4 | 5) => &Locale::DE,
                (0x0c, 0..=0x3f) => &Locale::FR,
                (0x0a, 0..=0x3f) => &Locale::ES,
                (0x10, 0..=0x3f) => &Locale::IT,
                (0x13, 0..=0x3f) => &Locale::NL,
                (0x16, 1) => &Locale::PT,
                _ => return Self::Unknown,
            };
            return Self::In(lang);
        }
        if tag.starts_with("x-sys") {
            return Self::System;
        }
        if tag.contains(',') || tag.starts_with("x-") || tag.contains('@') {
            return Self::Other;
        }
        let mut parts = tag.split('-');
        let (lang, region) = (parts.next(), parts.next());
        if parts.next().is_some() || matches!((lang, region), (Some("de"), Some("at"))) {
            return Self::Unknown;
        }
        if matches!((lang, region), (Some("pt"), r) if r != Some("br")) {
            return Self::Unknown;
        }
        // A region is two letters; what else may follow is not known.
        if region.is_some_and(|r| r.len() != 2 || !r.bytes().all(|b| b.is_ascii_lowercase())) {
            return Self::Unknown;
        }
        NAMED
            .into_iter()
            .find(|l| Some(l.lang) == lang)
            .map_or(Self::Unknown, Self::In)
    }
}

impl Section {
    fn is_date(&self) -> bool {
        self.toks.iter().any(|t| {
            matches!(
                t,
                Tok::Year(_)
                    | Tok::Month(_)
                    | Tok::Minute(_)
                    | Tok::Day(_)
                    | Tok::Hour(_)
                    | Tok::Second(_)
                    | Tok::Elapsed(..)
                    | Tok::AmPm(..)
            )
        })
    }

    fn is_number(&self) -> bool {
        self.toks
            .iter()
            .any(|t| matches!(t, Tok::Digit(_) | Tok::Percent | Tok::Exp(..)))
    }

    fn has_text(&self) -> bool {
        self.toks.contains(&Tok::At)
    }

    fn is_general(&self) -> bool {
        self.toks.contains(&Tok::General)
    }
}

/// A format code read into its sections.
#[derive(Debug, Clone, PartialEq)]
pub struct Format {
    sections: Vec<Section>,
}

const COLORS: [&str; 8] = [
    "black", "blue", "cyan", "green", "magenta", "red", "white", "yellow",
];

/// The one fault of a code that Excel surely does not take either.
const OPEN_QUOTE: &str = "a quote is not closed";

fn parse_section(src: &[char]) -> Result<Section, String> {
    let mut sec = Section::default();
    let mut i = 0;
    let lit = |sec: &mut Section, c: char| match sec.toks.last_mut() {
        Some(Tok::Lit(s)) => s.push(c),
        _ => sec.toks.push(Tok::Lit(c.to_string())),
    };
    while i < src.len() {
        let c = src[i];
        let run = |ch: char| {
            src[i..]
                .iter()
                .take_while(|x| x.eq_ignore_ascii_case(&ch))
                .count()
        };
        match c {
            '"' => {
                i += 1;
                let mut closed = false;
                while i < src.len() {
                    if src[i] == '"' {
                        closed = true;
                        break;
                    }
                    lit(&mut sec, src[i]);
                    i += 1;
                }
                if !closed {
                    return Err(OPEN_QUOTE.into());
                }
                if !matches!(sec.toks.last(), Some(Tok::Lit(_))) {
                    sec.toks.push(Tok::Lit(String::new()));
                }
                i += 1;
            }
            '\\' => {
                match src.get(i + 1) {
                    Some(n) => lit(&mut sec, *n),
                    None => return Err("a backslash stands at the end".into()),
                }
                i += 2;
            }
            '_' => {
                if src.get(i + 1).is_none() {
                    return Err("an underscore stands at the end".into());
                }
                sec.toks.push(Tok::Pad);
                i += 2;
            }
            '*' => {
                if src.get(i + 1).is_none() {
                    return Err("an asterisk stands at the end".into());
                }
                sec.toks.push(Tok::Fill);
                i += 2;
            }
            '[' => {
                let end = src[i..]
                    .iter()
                    .position(|x| *x == ']')
                    .ok_or("a [ is not closed")?
                    + i;
                let inner: String = src[i + 1..end].iter().collect();
                let lower = inner.to_ascii_lowercase();
                i = end + 1;
                if let Some(rest) = inner.strip_prefix('$') {
                    // A currency sign with a language: `[$€-407]`.
                    let (sign, tag) = rest.split_once('-').unwrap_or((rest, ""));
                    if !sign.is_empty() {
                        sec.toks.push(Tok::Lit(sign.to_owned()));
                    }
                    if !tag.is_empty() {
                        sec.names = Names::read(tag);
                    }
                } else if !lower.is_empty() && lower.chars().all(|x| x == 'h') {
                    sec.toks.push(Tok::Elapsed('h', lower.len()));
                } else if !lower.is_empty() && lower.chars().all(|x| x == 'm') {
                    sec.toks.push(Tok::Elapsed('m', lower.len()));
                } else if !lower.is_empty() && lower.chars().all(|x| x == 's') {
                    sec.toks.push(Tok::Elapsed('s', lower.len()));
                } else if COLORS.contains(&lower.as_str())
                    || lower.strip_prefix("color").is_some_and(|n| {
                        n.trim().parse::<u8>().is_ok_and(|n| (1..=56).contains(&n))
                    })
                {
                    // A colour: nothing to show in plain text.
                } else if let Some(cond) = parse_cond(&inner) {
                    if sec.cond.is_some() {
                        return Err("a section has two conditions".into());
                    }
                    sec.cond = Some(cond);
                } else if lower.starts_with("dbnum")
                    || lower.starts_with("natnum")
                    || lower.starts_with("$-")
                    || lower.starts_with('~')
                {
                    // Hints for other number systems and calendars: ignored.
                } else {
                    return Err(format!("[{inner}] is not understood"));
                }
            }
            '0' | '#' | '?' => {
                sec.toks.push(Tok::Digit(c));
                i += 1;
            }
            '.' => {
                sec.toks.push(Tok::Point);
                i += 1;
            }
            ',' => {
                sec.toks.push(Tok::Group);
                i += 1;
            }
            '%' => {
                sec.toks.push(Tok::Percent);
                i += 1;
            }
            '1'..='9' => {
                sec.toks.push(Tok::Figure(c));
                i += 1;
            }
            '/' => {
                sec.toks.push(Tok::Slash);
                i += 1;
            }
            '@' => {
                sec.toks.push(Tok::At);
                i += 1;
            }
            'E' | 'e' if matches!(src.get(i + 1), Some('+' | '-')) => {
                sec.toks.push(Tok::Exp(c, src[i + 1] == '+'));
                i += 2;
            }
            'G' | 'g'
                if src[i..]
                    .iter()
                    .collect::<String>()
                    .to_ascii_lowercase()
                    .starts_with("general") =>
            {
                sec.toks.push(Tok::General);
                i += 7;
            }
            'A' | 'a' => {
                let code: String = src[i..].iter().take(5).collect();
                let upper = code.to_ascii_uppercase();
                if upper.starts_with("AM/PM") {
                    sec.toks.push(Tok::AmPm("AM".into(), "PM".into()));
                    i += 5;
                } else if upper.starts_with("A/P") {
                    // One letter is shown as it is written.
                    let pm = src[i + 2].to_string();
                    sec.toks.push(Tok::AmPm(c.to_string(), pm));
                    i += 3;
                } else {
                    return Err(format!("the letter {c} must stand in quotes"));
                }
            }
            'y' | 'Y' => {
                let n = run('y');
                sec.toks.push(Tok::Year(n));
                i += n;
            }
            'm' | 'M' => {
                let n = run('m');
                sec.toks.push(Tok::M(n));
                i += n;
            }
            'd' | 'D' => {
                let n = run('d');
                sec.toks.push(Tok::Day(n));
                i += n;
            }
            'h' | 'H' => {
                let n = run('h');
                sec.toks.push(Tok::Hour(n));
                i += n;
            }
            's' | 'S' => {
                let n = run('s');
                sec.toks.push(Tok::Second(n));
                i += n;
            }
            // For a multiple: `0.0x`.
            'x' | 'X' => {
                lit(&mut sec, c);
                i += 1;
            }
            c if c.is_ascii_alphabetic() => {
                return Err(format!("the letter {c} must stand in quotes"));
            }
            c => {
                lit(&mut sec, c);
                i += 1;
            }
        }
    }
    // Decide whether each `m` is a month or a minute: a minute stands right
    // after hours, right before seconds or between seconds and hours.
    let date_toks: Vec<usize> = sec
        .toks
        .iter()
        .enumerate()
        .filter(|(_, t)| {
            matches!(
                t,
                Tok::Year(_)
                    | Tok::M(_)
                    | Tok::Day(_)
                    | Tok::Hour(_)
                    | Tok::Second(_)
                    | Tok::Elapsed(..)
            )
        })
        .map(|(i, _)| i)
        .collect();
    for (k, &idx) in date_toks.iter().enumerate() {
        if let Tok::M(n) = sec.toks[idx] {
            let prev = k.checked_sub(1).map(|p| &sec.toks[date_toks[p]]);
            let next = date_toks.get(k + 1).map(|p| &sec.toks[*p]);
            let minute = n <= 2
                && (matches!(prev, Some(Tok::Hour(_) | Tok::Elapsed('h', _)))
                    || matches!(next, Some(Tok::Second(_) | Tok::Elapsed('s', _)))
                    || matches!(
                        (prev, next),
                        (
                            Some(Tok::Second(_)),
                            Some(Tok::Hour(_) | Tok::Elapsed('h', _))
                        )
                    ));
            sec.toks[idx] = if minute {
                Tok::Minute(n)
            } else {
                Tok::Month(n)
            };
        }
    }
    if sec.is_date()
        && sec
            .toks
            .iter()
            .any(|t| matches!(t, Tok::Digit('#' | '?') | Tok::Percent | Tok::Exp(..)))
    {
        return Err("a format is either for dates or for numbers, not both".into());
    }
    Ok(sec)
}

fn parse_cond(s: &str) -> Option<Cond> {
    let s = s.trim();
    let (make, rest): (fn(f64) -> Cond, &str) = if let Some(r) = s.strip_prefix("<=") {
        (Cond::Le, r)
    } else if let Some(r) = s.strip_prefix(">=") {
        (Cond::Ge, r)
    } else if let Some(r) = s.strip_prefix("<>") {
        (Cond::Ne, r)
    } else if let Some(r) = s.strip_prefix('<') {
        (Cond::Lt, r)
    } else if let Some(r) = s.strip_prefix('>') {
        (Cond::Gt, r)
    } else {
        (Cond::Eq, s.strip_prefix('=')?)
    };
    let n: f64 = rest.trim().parse().ok()?;
    n.is_finite().then(|| make(n))
}

impl Format {
    /// Reads a format code.
    pub fn parse(code: &str) -> Result<Self, String> {
        if code.chars().count() > MAX_CODE_LEN {
            return Err(format!(
                "a number format has at most {MAX_CODE_LEN} characters"
            ));
        }
        let chars: Vec<char> = code.chars().collect();
        // Split at semicolons outside quotes and brackets.
        let mut parts: Vec<Vec<char>> = vec![Vec::new()];
        let mut i = 0;
        let mut quoted = false;
        let mut bracket = false;
        while i < chars.len() {
            let c = chars[i];
            match c {
                '"' if !bracket => quoted = !quoted,
                '[' if !quoted => bracket = true,
                ']' if !quoted => bracket = false,
                '\\' | '_' | '*' if !quoted && !bracket => {
                    if let (Some(part), Some(n)) = (parts.last_mut(), chars.get(i + 1)) {
                        part.push(c);
                        part.push(*n);
                        i += 2;
                        continue;
                    }
                }
                ';' if !quoted && !bracket => {
                    parts.push(Vec::new());
                    i += 1;
                    continue;
                }
                _ => {}
            }
            if let Some(part) = parts.last_mut() {
                part.push(c);
            }
            i += 1;
        }
        if parts.len() > 4 {
            return Err("a number format has at most four sections".into());
        }
        let mut sections = Vec::new();
        for p in &parts {
            sections.push(parse_section(p)?);
        }
        Ok(Self { sections })
    }

    /// Whether numbers in this format are shown as dates or times.
    pub fn is_date(&self) -> bool {
        self.sections.first().is_some_and(Section::is_date)
    }

    /// Whether numbers in this format are shown as times without a date.
    fn is_time(&self) -> bool {
        self.is_date()
            && self.sections.first().is_some_and(|s| {
                !s.toks
                    .iter()
                    .any(|t| matches!(t, Tok::Year(_) | Tok::Month(_) | Tok::Day(_)))
            })
    }

    /// Whether a section depends on the system, or asks in another language
    /// than English for what is not certain there: short names, which
    /// changed over time, and the words for morning and afternoon.
    fn depends(&self) -> bool {
        self.sections.iter().any(|s| match s.names {
            Names::Own | Names::In(&Locale::EN) => false,
            Names::System | Names::Other => true,
            Names::In(_) | Names::Unknown => s
                .toks
                .iter()
                .any(|t| matches!(t, Tok::Month(3 | 5..) | Tok::Day(3) | Tok::AmPm(..))),
        })
    }

    /// Shows a value.
    fn render(&self, v: &Value, loc: &Locale, from_1904: bool) -> Result<String, NotShown> {
        match v {
            Value::Num(n) => self.render_num(*n, loc, from_1904),
            Value::Text(s) => Ok(self.render_text(s)),
            // A truth value is shown like a text.
            Value::Bool(b) => Ok(self.render_text(if *b { "TRUE" } else { "FALSE" })),
            Value::Empty => self.render_num(0.0, loc, from_1904),
            Value::Err(e) => Ok(e.as_str().into()),
            _ => Err(NotShown::Never),
        }
    }

    fn render_text(&self, s: &str) -> String {
        let sec = match self.sections.len() {
            4 => Some(&self.sections[3]),
            _ => self.sections.iter().find(|x| x.has_text()),
        };
        let Some(sec) = sec else {
            return s.to_owned();
        };
        let mut out = String::new();
        for t in &sec.toks {
            match t {
                Tok::At | Tok::General => out.push_str(s),
                t => t.plain(&mut out),
            }
        }
        out
    }

    /// The section for a number, and whether that section shows it without
    /// its sign.
    fn section_for(&self, n: f64) -> Result<Option<(&Section, bool)>, NotShown> {
        let s = &self.sections;
        let numeric: Vec<&Section> = if s.len() == 4 {
            s[..3].iter().collect()
        } else {
            s.iter().filter(|x| !x.has_text() || s.len() == 1).collect()
        };
        if numeric.iter().all(|x| x.cond.is_none()) {
            return Ok(match numeric.len() {
                0 => None,
                1 => Some((numeric[0], false)),
                _ if n < 0.0 => Some((numeric[1], true)),
                2 => Some((numeric[0], false)),
                _ => Some((numeric[if n > 0.0 { 0 } else { 2 }], false)),
            });
        }
        let pick = |x: f64| {
            numeric
                .iter()
                .position(|s| s.cond.is_none_or(|c| c.holds(x)))
        };
        let Some(i) = pick(n) else {
            return match numeric[0].cond {
                // One section, and the number is not for it.
                Some(c) if numeric.len() == 1 && (n >= 0.0 || matches!(c, Cond::Eq(_))) => Ok(None),
                _ => Err(NotShown::Unsure),
            };
        };
        if numeric.len() > 2 && i == 1 && numeric[1].cond.is_none() && n >= 0.0 {
            // Whether the second section is for all others or for those below
            // zero is told both ways.
            return Err(NotShown::Unsure);
        }
        // A section that no number above zero comes to leaves the sign out.
        let above = numeric.iter().filter_map(|s| s.cond).map(Cond::limit);
        let positive = above
            .filter(|l| *l > 0.0)
            .flat_map(|l| [l, l * (1.0 - 1e-12), l * (1.0 + 1e-12)])
            .chain([1e-300, 1e300])
            .any(|x| pick(x) == Some(i));
        // Nor is it known for a limit below zero.
        if n < 0.0 && !positive && numeric[i].cond.is_some_and(|c| c.limit() < 0.0) {
            return Err(NotShown::Unsure);
        }
        Ok(Some((numeric[i], n < 0.0 && !positive)))
    }

    fn render_num(&self, n: f64, loc: &Locale, from_1904: bool) -> Result<String, NotShown> {
        let Some((sec, abs)) = self.section_for(n)? else {
            return Ok(general_shown(n, loc));
        };
        if sec.has_text() && !sec.is_number() && !sec.is_date() && !sec.is_general() {
            // A text format on a number shows the number as it is. Whether
            // all its digits are shown is not known.
            let shown = general_shown(n, loc);
            let whole = general(n).replace('.', loc.decimal);
            return if shown == whole && sec.toks == [Tok::At] {
                Ok(shown)
            } else {
                Err(NotShown::Unsure)
            };
        }
        let shown = if abs { n.abs() } else { n };
        if sec.is_date() {
            return if abs || n < 0.0 && self.sections.len() > 1 {
                Err(NotShown::Unsure)
            } else {
                render_date(sec, shown, loc, from_1904)
            };
        }
        render_number(sec, shown, loc)
    }
}

/// A number in the format `General`, as wide as a cell shows it: at most
/// eleven characters and the sign.
fn general_shown(n: f64, loc: &Locale) -> String {
    const WIDTH: usize = 11;
    let d = Decimal::of(n);
    if d.digits.is_empty() {
        return "0".into();
    }
    let mut out = String::new();
    if n < 0.0 {
        out.push('-');
    }
    // The places after the point that the width leaves.
    let before = d.point.max(1) as usize;
    let places = WIDTH.saturating_sub(before + 1);
    let (mut int, frac) = d.fixed(places);
    let frac = frac.trim_end_matches('0');
    if int.is_empty() {
        int.push('0');
    }
    // Small numbers are written out only if no digit is lost.
    let lost = d.digits.len() as i32 - d.point > places as i32;
    if int.len() <= WIDTH && before <= WIDTH && !(d.point < -3 && lost) {
        out.push_str(&int);
        if !frac.is_empty() {
            out.push_str(loc.decimal);
            out.push_str(frac);
        }
        return out;
    }
    let (mantissa, exponent) = d.scientific(1, 5);
    let (int, frac) = mantissa.fixed(5);
    out.push_str(&int);
    let frac = frac.trim_end_matches('0');
    if !frac.is_empty() {
        out.push_str(loc.decimal);
        out.push_str(frac);
    }
    out.push_str(if exponent < 0 { "E-" } else { "E+" });
    out.push_str(&format!("{:02}", exponent.abs()));
    out
}

/// The size of a number in decimal digits, fifteen at most, as Excel shows
/// numbers: `0.d1d2d3…` times ten to the power of `point`.
struct Decimal {
    digits: Vec<u8>,
    point: i32,
}

impl Decimal {
    fn of(n: f64) -> Self {
        let sci = format!("{:.14e}", n.abs());
        let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
        let mut digits: Vec<u8> = mantissa
            .bytes()
            .filter(u8::is_ascii_digit)
            .map(|b| b - b'0')
            .collect();
        while digits.last() == Some(&0) {
            digits.pop();
        }
        let point = exp.parse::<i32>().map_or(0, |e| e + 1);
        let point = if digits.is_empty() { 0 } else { point };
        Self { digits, point }
    }

    /// The digits before the point, without zeros in front, and as many
    /// after it as asked for, rounded half up.
    fn fixed(&self, places: usize) -> (String, String) {
        let keep = self.point + places as i32;
        let mut digits = self.digits.clone();
        let mut point = self.point;
        if keep < 0 {
            digits.clear();
        } else if (keep as usize) < digits.len() {
            let up = digits[keep as usize] >= 5;
            digits.truncate(keep as usize);
            if up {
                let mut i = digits.len();
                loop {
                    if i == 0 {
                        digits.insert(0, 1);
                        point += 1;
                        break;
                    }
                    i -= 1;
                    if digits[i] < 9 {
                        digits[i] += 1;
                        break;
                    }
                    digits[i] = 0;
                }
            }
        }
        let at = |i: i32| -> char {
            let d = usize::try_from(i).ok().and_then(|i| digits.get(i));
            char::from(b'0' + d.copied().unwrap_or(0))
        };
        if digits.is_empty() {
            return (String::new(), "0".repeat(places));
        }
        let int: String = (0..point).map(at).collect();
        let frac = (point..point + places as i32).map(at).collect();
        (int, frac)
    }

    /// Splits off a power of ten that is a multiple of `step`, so that at
    /// most `step` digits stand before the point once it is rounded.
    fn scientific(self, step: i32, places: usize) -> (Self, i32) {
        if self.digits.is_empty() {
            return (self, 0);
        }
        let exponent = (self.point - 1).div_euclid(step) * step;
        let mut m = Self {
            point: self.point - exponent,
            digits: self.digits,
        };
        if m.fixed(places).0.len() as i32 > step {
            m.point -= step;
            return (m, exponent + step);
        }
        (m, exponent)
    }
}

fn render_date(
    sec: &Section,
    serial: f64,
    loc: &Locale,
    from_1904: bool,
) -> Result<String, NotShown> {
    let has_day = sec
        .toks
        .iter()
        .any(|t| matches!(t, Tok::Year(_) | Tok::Month(_) | Tok::Day(_)));
    let loc = match sec.names {
        Names::Own | Names::System | Names::Other => loc,
        Names::In(names) => &Locale {
            months: names.months,
            days: names.days,
            short_months: names.short_months,
            short_days: names.short_days,
            ..*loc
        },
        Names::Unknown
            if sec
                .toks
                .iter()
                .any(|t| matches!(t, Tok::Month(3..) | Tok::Day(3..))) =>
        {
            return Err(NotShown::Unsure);
        }
        Names::Unknown => loc,
    };
    let passed = |unit: char| {
        sec.toks
            .iter()
            .any(|t| matches!(t, Tok::Elapsed(u, _) if *u == unit))
    };
    let (in_hours, in_minutes, in_seconds) = (passed('h'), passed('m'), passed('s'));
    let mut out = String::new();
    if serial < 0.0 {
        if !from_1904 {
            return Err(NotShown::Never);
        }
        if has_day || !(in_hours || in_minutes || in_seconds) {
            return Err(NotShown::Unsure);
        }
        // Where days are counted from 1904 time that passed may be negative.
        out.push('-');
    }
    // Days count on from 1904, time that passed does not.
    let later = if has_day && from_1904 { FROM_1904 } else { 0.0 };
    // Parts of a second shown twice.
    let parts = |w: &&[Tok]| w[0] == Tok::Point && is_digit(&w[1]);
    if sec.toks.windows(2).filter(parts).count() > 1 {
        return Err(NotShown::Unsure);
    }
    if later > 0.0 && (in_hours || in_minutes || in_seconds) {
        return Err(NotShown::Unsure);
    }
    let serial = serial.abs() + later;
    if serial >= MAX_SERIAL + 1.0 {
        return Err(NotShown::Never);
    }
    let frac_digits = {
        // Digits after a point that follows seconds are parts of a second.
        let mut n = 0;
        let mut after_point = false;
        for t in &sec.toks {
            match t {
                Tok::Point => after_point = true,
                Tok::Digit('0') if after_point => n += 1,
                _ => after_point = false,
            }
        }
        if n > 3 {
            return Err(NotShown::Unsure);
        }
        n
    };
    let scale = 10f64.powi(frac_digits as i32);
    // Round once, to what the format shows, and carry into the days.
    let total_units = (serial * 86_400.0 * scale).round();
    let day_units = 86_400.0 * scale;
    let days = (total_units / day_units).floor();
    let in_day = total_units - days * day_units;
    let secs_in_day = (in_day / scale).floor();
    let sub = in_day - secs_in_day * scale;
    let (y, mo, d) = if has_day {
        shown_day(days).ok_or(NotShown::Never)?
    } else {
        (1900, 1, 0)
    };
    let (h, mi, s) = (
        (secs_in_day / 3600.0) as u32,
        (secs_in_day / 60.0) as u32 % 60,
        secs_in_day as u32 % 60,
    );
    let twelve = sec.toks.iter().any(|t| matches!(t, Tok::AmPm(..)));
    let total_secs = days * 86_400.0 + secs_in_day;
    let wide = |v: u64, n: usize| format!("{v:0width$}", width = n);
    let hours_passed = (total_secs / 3600.0).floor() as u64;
    let minutes_passed = (total_secs / 60.0).floor() as u64;
    let mut after_point = false;
    let mut sub_done = false;
    for t in &sec.toks {
        let was_point = after_point;
        after_point = false;
        match t {
            Tok::Year(n) => {
                if *n <= 2 {
                    out.push_str(&format!("{:02}", y % 100));
                } else {
                    out.push_str(&format!("{y:04}"));
                }
            }
            Tok::Month(n) => match n {
                1 => out.push_str(&mo.to_string()),
                2 => out.push_str(&format!("{mo:02}")),
                3 => out.push_str(loc.short_months[mo as usize - 1]),
                4 => out.push_str(loc.months[mo as usize - 1]),
                _ => out.extend(loc.months[mo as usize - 1].chars().next()),
            },
            Tok::Day(n) => match n {
                1 => out.push_str(&d.to_string()),
                2 => out.push_str(&format!("{d:02}")),
                3 => out.push_str(loc.short_days[shown_weekday(days) as usize]),
                _ => out.push_str(loc.days[shown_weekday(days) as usize]),
            },
            // Next to `[h]` a plain `h` shows the hours passed, too.
            Tok::Hour(n) if in_hours => out.push_str(&wide(hours_passed, *n)),
            Tok::Minute(n) if in_minutes => out.push_str(&wide(minutes_passed, *n)),
            Tok::Second(n) if in_seconds => out.push_str(&wide(total_secs as u64, *n)),
            Tok::Hour(n) => {
                let hh = if twelve { (h + 11) % 12 + 1 } else { h };
                out.push_str(&wide(u64::from(hh), (*n).min(2)));
            }
            Tok::Minute(n) => out.push_str(&wide(u64::from(mi), (*n).min(2))),
            Tok::Second(n) => out.push_str(&wide(u64::from(s), (*n).min(2))),
            Tok::Elapsed(unit, n) => {
                let v = match unit {
                    'h' => hours_passed,
                    'm' => minutes_passed,
                    _ => total_secs as u64,
                };
                out.push_str(&wide(v, *n));
            }
            Tok::AmPm(am, pm) => out.push_str(if h < 12 { am } else { pm }),
            Tok::Point => {
                out.push_str(if frac_digits > 0 { loc.decimal } else { "." });
                after_point = true;
            }
            Tok::Digit('0') => {
                if (was_point || sub_done) && frac_digits > 0 {
                    if !sub_done {
                        out.push_str(&wide(sub as u64, frac_digits));
                        sub_done = true;
                    }
                    after_point = was_point;
                } else {
                    out.push('0');
                }
            }
            Tok::Group => out.push(','),
            Tok::Slash => out.push('/'),
            t => t.plain(&mut out),
        }
    }
    Ok(out)
}

/// Puts digits on the places of a part of a format, from the right. What is
/// not a digit comes out empty. Digits that find no place stand at the first
/// one; places without a digit show `0`, a space or nothing.
fn place(toks: &[Tok], digits: &str, group: Option<&str>, zeros: bool) -> Vec<String> {
    let mut left: Vec<char> = digits.chars().collect();
    let first = toks.iter().position(|t| matches!(t, Tok::Digit(_)));
    let mut count = 0usize;
    let mut out = vec![String::new(); toks.len()];
    for (i, t) in toks.iter().enumerate().rev() {
        let Tok::Digit(kind) = t else { continue };
        // What stands here, from the right.
        let mut here: Vec<char> = Vec::new();
        if Some(i) == first && !left.is_empty() {
            here.extend(left.drain(..).rev());
        } else {
            match left.pop() {
                Some(c) => here.push(c),
                None if *kind == '0' || zeros => here.push('0'),
                None if *kind == '?' => here.push(' '),
                None => {}
            }
        }
        let mut pieces: Vec<String> = Vec::new();
        for c in here {
            if let Some(g) = group.filter(|_| count > 0 && count % 3 == 0) {
                pieces.push(if c == ' ' { " ".into() } else { g.to_owned() });
            }
            pieces.push(c.to_string());
            count += 1;
        }
        out[i] = pieces.into_iter().rev().collect();
    }
    out
}

fn is_digit(t: &Tok) -> bool {
    matches!(t, Tok::Digit(_))
}

fn render_number(sec: &Section, n: f64, loc: &Locale) -> Result<String, NotShown> {
    let toks = &sec.toks;
    let mut out = String::new();
    // Words alone show no sign.
    let words = toks
        .iter()
        .all(|t| matches!(t, Tok::Lit(_) | Tok::Pad | Tok::Fill));
    if n < 0.0 && !words {
        out.push('-');
    }
    if sec.is_general() {
        if sec.is_number() {
            return Err(NotShown::Unsure);
        }
        for t in toks {
            match t {
                Tok::General => out.push_str(&general_shown(n.abs(), loc)),
                t => t.plain(&mut out),
            }
        }
        return Ok(out);
    }
    let count = |kind: fn(&Tok) -> bool| toks.iter().filter(|t| kind(t)).count();
    let points = count(|t| *t == Tok::Point);
    let exponents = count(|t| matches!(t, Tok::Exp(..)));
    let slashes = count(|t| *t == Tok::Slash);
    let point = toks.iter().position(|t| *t == Tok::Point);
    let exp = toks.iter().position(|t| matches!(t, Tok::Exp(..)));
    if points > 1 || exponents > 1 || matches!((point, exp), (Some(p), Some(e)) if p > e) {
        return Err(NotShown::Unsure);
    }
    let mut d = Decimal::of(n);
    if exp.is_none() {
        // Percent signs scale by a hundred each.
        d.point += 2 * count(|t| *t == Tok::Percent) as i32;
    }
    if slashes > 0 && toks.iter().any(is_digit) {
        if slashes > 1 || points + exponents > 0 {
            return Err(NotShown::Unsure);
        }
        out.push_str(&render_fraction(toks, n.abs(), loc)?);
        return Ok(out);
    }
    let frac_end = exp.unwrap_or(toks.len());
    let int_end = point.unwrap_or(frac_end);
    let int_toks = &toks[..int_end];
    let frac_toks = &toks[int_end..frac_end];
    // Commas right after the last digit of a part divide by a thousand each;
    // a comma between two digits before the point groups the thousands.
    let trailing = |part: &[Tok]| {
        let last = part.iter().rposition(is_digit).map_or(0, |l| l + 1);
        let commas = part[last..].iter().take_while(|t| **t == Tok::Group);
        if last == 0 { 0 } else { commas.count() }
    };
    if exp.is_none() {
        d.point -= 3 * (trailing(int_toks) + trailing(frac_toks)) as i32;
    }
    let first = int_toks.iter().position(is_digit);
    let last = int_toks.iter().rposition(is_digit);
    let grouping =
        matches!((first, last), (Some(a), Some(b)) if int_toks[a..b].contains(&Tok::Group));
    let places = frac_toks.iter().filter(|t| is_digit(t)).count();
    if places > 15 && frac_toks.contains(&Tok::Digit('#')) {
        return Err(NotShown::Unsure);
    }
    let mut exponent = 0;
    if exp.is_some() {
        let step = int_toks.iter().filter(|t| is_digit(t)).count().max(1);
        (d, exponent) = d.scientific(step as i32, places);
    }
    let (int, frac) = d.fixed(places);
    // Without a place before the point the whole part stands right at it.
    let loose = if first.is_some() || point.is_none() {
        String::new()
    } else if exp.is_some() || places == 0 {
        return Err(NotShown::Unsure);
    } else {
        int.clone()
    };
    // Zero with an exponent stands on all its places.
    let zeros = exp.is_some() && d.digits.is_empty();
    let shown = place(int_toks, &int, grouping.then_some(loc.group), zeros);
    for (i, t) in int_toks.iter().enumerate() {
        match t {
            Tok::Digit(_) => out.push_str(&shown[i]),
            // A comma before the first digit is only a comma.
            Tok::Group if first.is_none_or(|f| i < f) => out.push(','),
            t => t.plain(&mut out),
        }
    }
    out.push_str(&loose);
    // Zeros at the end are dropped where the format does not ask for them.
    let mut keep = frac.len();
    for t in frac_toks.iter().rev().filter(|t| is_digit(t)) {
        if *t == Tok::Digit('0') || !frac[..keep].ends_with('0') {
            break;
        }
        keep -= 1;
    }
    let mut digits = frac[..keep].chars();
    for t in frac_toks {
        match t {
            Tok::Digit(kind) => match digits.next() {
                Some(c) => out.push(c),
                None if *kind == '?' => out.push(' '),
                None => {}
            },
            // The point stays even when no digit follows.
            Tok::Point => out.push_str(loc.decimal),
            t => t.plain(&mut out),
        }
    }
    if let Some(e) = exp {
        let Tok::Exp(letter, plus) = toks[e] else {
            return Err(NotShown::Unsure);
        };
        out.push(letter);
        let sign = match exponent {
            ..=-1 => "-",
            _ if plus => "+",
            _ => "",
        };
        let rest = &toks[e + 1..];
        let mut sign = Some(sign);
        let shown = place(rest, &exponent.abs().to_string(), None, false);
        for (i, t) in rest.iter().enumerate() {
            if is_digit(t) {
                // The sign stands right before the first place.
                out.push_str(sign.take().unwrap_or(""));
                out.push_str(&shown[i]);
            } else {
                t.plain(&mut out);
            }
        }
        if sign.is_some() {
            return Err(NotShown::Unsure);
        }
    }
    Ok(out)
}

/// Shows a number that is not negative as a fraction, with or without its
/// whole part in front.
fn render_fraction(toks: &[Tok], v: f64, loc: &Locale) -> Result<String, NotShown> {
    let wild = |part: &[Tok]| part.contains(&Tok::Digit('?'));
    let forced = |part: &[Tok]| part.contains(&Tok::Digit('0'));
    if toks.contains(&Tok::Percent) || v >= 1e15 {
        return Err(NotShown::Unsure);
    }
    let slash = toks.iter().position(|t| *t == Tok::Slash).unwrap_or(0);
    // The places right before the slash are the numerator, those before them
    // the whole part.
    let num_end = toks[..slash].iter().rposition(is_digit);
    let num_end = num_end.ok_or(NotShown::Unsure)? + 1;
    let num_start = toks[..num_end]
        .iter()
        .rposition(|t| !is_digit(t))
        .map_or(0, |i| i + 1);
    let whole_end = toks[..num_start].iter().rposition(is_digit).map(|i| i + 1);
    // The denominator: places, or a number such as 8 or 100.
    let den_start = toks[slash..]
        .iter()
        .position(|t| matches!(t, Tok::Digit(_) | Tok::Figure(_)))
        .ok_or(NotShown::Unsure)?
        + slash;
    let fixed = matches!(toks[den_start], Tok::Figure(_));
    let den_end = toks[den_start..]
        .iter()
        .position(|t| match t {
            Tok::Digit('0') => false,
            Tok::Digit(_) => fixed,
            Tok::Figure(_) => !fixed,
            _ => true,
        })
        .map_or(toks.len(), |i| i + den_start);
    let den_toks = &toks[den_start..den_end];
    if toks[den_end..]
        .iter()
        .any(|t| matches!(t, Tok::Digit(_) | Tok::Figure(_)))
        || !fixed && wild(den_toks) && den_toks.iter().any(|t| *t != Tok::Digit('?'))
        || toks[..slash].contains(&Tok::Group) && whole_end.is_none()
    {
        return Err(NotShown::Unsure);
    }
    let mut whole = if whole_end.is_some() { v.floor() } else { 0.0 };
    let part = v - whole;
    let (mut num, mut den) = if fixed {
        let text: String = den_toks
            .iter()
            .map(|t| if let Tok::Figure(c) = t { *c } else { '0' })
            .collect();
        let den: u32 = text.parse().map_err(|_| NotShown::Unsure)?;
        ((part * f64::from(den)).round() as u64, u64::from(den))
    } else {
        let most = 10u64.pow(den_toks.len().min(7) as u32) - 1;
        best_fraction(part, most)
    };
    if num > 1_000_000_000_000_000 {
        return Err(NotShown::Unsure);
    }
    if whole_end.is_some() && num >= den {
        whole += 1.0;
        num = 0;
    }
    if num == 0 && !fixed {
        den = 1;
    }
    let num_toks = &toks[num_start..num_end];
    // How wide a numerator is with fewer places than the denominator.
    if wild(num_toks) && wild(den_toks) && num_toks.len() < den_toks.len() {
        return Err(NotShown::Unsure);
    }
    let mut out = String::new();
    let figures = |n: u64| if n == 0 { String::new() } else { n.to_string() };
    let mut gone = false;
    if let Some(end) = whole_end {
        let part = &toks[..end];
        let between = &toks[end..num_start];
        let shows_part = num != 0 || forced(num_toks);
        // A whole part of zero is shown where nothing else is.
        let shows_zero = !shows_part || num == 0 && wild(part) || forced(part);
        let digits = if whole == 0.0 && shows_zero {
            "0".to_owned()
        } else {
            figures(whole as u64)
        };
        let grouping = part
            .iter()
            .position(is_digit)
            .is_some_and(|a| part[a..].contains(&Tok::Group));
        let shown = place(part, &digits, grouping.then_some(loc.group), false);
        for (i, t) in part.iter().enumerate() {
            match t {
                Tok::Digit(_) => out.push_str(&shown[i]),
                t => t.plain(&mut out),
            }
        }
        if !shows_part {
            // Where places are kept with `?`, spaces stand for the fraction.
            if wild(&toks[..den_end]) {
                for t in &toks[end..den_end] {
                    out.push_str(&" ".repeat(t.width()));
                }
            }
            gone = true;
        } else if digits.is_empty() {
            if wild(part) || wild(num_toks) {
                for t in between {
                    out.push_str(&" ".repeat(t.width()));
                }
            }
        } else {
            for t in between {
                t.plain(&mut out);
            }
        }
    } else {
        for t in &toks[..num_start] {
            t.plain(&mut out);
        }
    }
    if !gone {
        let digits = num.to_string();
        out.push_str(&place(num_toks, &digits, None, false).concat());
        for t in &toks[num_end..den_start] {
            match t {
                Tok::Slash => out.push('/'),
                t => t.plain(&mut out),
            }
        }
        let digits = den.to_string();
        if wild(den_toks) {
            // A short denominator stands to the left.
            out.push_str(&format!("{digits:<width$}", width = den_toks.len()));
        } else if fixed {
            out.push_str(&digits);
        } else {
            out.push_str(&place(den_toks, &digits, None, false).concat());
        }
    }
    for t in &toks[den_end..] {
        t.plain(&mut out);
    }
    Ok(out)
}

/// The last convergent of `x` whose denominator is at most `max_den`. Excel
/// does not look for closer ones in between: 0.3 is `1/3` with one place.
fn best_fraction(x: f64, max_den: u64) -> (u64, u64) {
    // Walk the continued fraction and keep the last one that fits.
    let (mut h0, mut k0, mut h1, mut k1) = (0u64, 1u64, 1u64, 0u64);
    let mut r = x;
    for _ in 0..40 {
        let a = r.floor();
        if a > 1e15 {
            break;
        }
        let a = a as u64;
        let h2 = a.saturating_mul(h1).saturating_add(h0);
        let k2 = a.saturating_mul(k1).saturating_add(k0);
        if k2 > max_den {
            break;
        }
        (h0, k0, h1, k1) = (h1, k1, h2, k2);
        let f = r - a as f64;
        if f < 5e-8 {
            break;
        }
        r = 1.0 / f;
    }
    if k1 == 0 { (0, 1) } else { (h1, k1) }
}

/// Shows a value in a format, or `None` if the code is not a format or the
/// value cannot be shown in it, as a date before 1900.
pub fn format_value(code: &str, v: &Value, loc: &Locale, from_1904: bool) -> Option<String> {
    show(code, v, loc, from_1904).ok()
}

/// What the function `TEXT` gives. Days may be counted from 1904.
pub fn text_value(code: &str, v: &Value, from_1904: bool) -> Result<String, NotShown> {
    if Format::parse(code).is_ok_and(|f| f.depends()) {
        return Err(NotShown::Unsure);
    }
    show(code, v, &Locale::EN, from_1904)
}

fn show(code: &str, v: &Value, loc: &Locale, from_1904: bool) -> Result<String, NotShown> {
    if code.is_empty() {
        return Ok(match v {
            Value::Text(s) => s.to_string(),
            _ => String::new(),
        });
    }
    let format = Format::parse(code).map_err(|e| match e.as_str() {
        OPEN_QUOTE => NotShown::Never,
        _ => NotShown::Unsure,
    })?;
    format.render(v, loc, from_1904)
}

/// Checks a format code and says what is wrong with it.
pub fn validate(code: &str) -> Result<(), String> {
    if code.trim().is_empty() {
        return Err("the number format is empty".into());
    }
    Format::parse(code).map(|_| ())
}

/// Whether a format code shows numbers as dates or times.
pub fn is_date_format(code: &str) -> bool {
    Format::parse(code).is_ok_and(|f| f.is_date())
}

/// Whether a format code shows numbers as times without a date.
pub fn is_time_format(code: &str) -> bool {
    Format::parse(code).is_ok_and(|f| f.is_time())
}

/// A format code as Excel puts it into a file: a minus that is only a sign to
/// show is marked with a backslash. Excel reads both alike; Numbers shows the
/// minus twice without it. Dates keep theirs, except for one in front.
pub(crate) fn as_stored(code: &str) -> String {
    let mut out = String::with_capacity(code.len() + 4);
    // Where the minus signs of the section are in the result, and whether
    // each stands in front of everything that shows a value.
    let mut signs: Vec<(usize, bool)> = Vec::new();
    let (mut dates, mut begun) = (false, false);
    let mut before = ' ';
    let mut chars = code.chars();
    let finish = |out: &mut String, signs: &mut Vec<(usize, bool)>, dates: bool| {
        let mut marked = String::with_capacity(out.len() + signs.len());
        let mut from = 0;
        for (at, front) in signs.drain(..) {
            if front || !dates {
                marked.push_str(&out[from..at]);
                marked.push('\\');
                from = at;
            }
        }
        marked.push_str(&out[from..]);
        marked
    };
    let mut done = String::with_capacity(code.len() + 4);
    while let Some(c) = chars.next() {
        match c {
            '"' | '[' => {
                let close = if c == '"' { '"' } else { ']' };
                let mut inside = String::new();
                out.push(c);
                for d in chars.by_ref() {
                    out.push(d);
                    if d == close {
                        break;
                    }
                    inside.push(d);
                }
                // Hours, minutes and seconds that count on: [h].
                if c == '[' && inside.chars().all(|d| "hmsHMS".contains(d)) {
                    (dates, begun) = (true, true);
                }
            }
            '\\' | '_' | '*' => {
                out.push(c);
                out.extend(chars.next());
            }
            ';' => {
                done.push_str(&finish(&mut out, &mut signs, dates));
                done.push(';');
                out.clear();
                (dates, begun) = (false, false);
            }
            // The sign of an exponent belongs to the number.
            '-' if matches!(before, 'E' | 'e') => out.push(c),
            '-' => {
                signs.push((out.len(), !begun));
                out.push(c);
            }
            _ => {
                dates |= "ymdhsYMDHS".contains(c);
                begun |= "0#?@".contains(c) || c.is_alphabetic();
                out.push(c);
            }
        }
        before = c;
    }
    done.push_str(&finish(&mut out, &mut signs, dates));
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(code: &str, n: f64) -> String {
        format_value(code, &Value::Num(n), &Locale::EN, false).unwrap_or_else(|| panic!("{code}"))
    }

    #[test]
    fn a_minus_is_stored_as_excel_stores_it() {
        for (code, stored) in [
            ("#,##0;[Red]-#,##0", "#,##0;[Red]\\-#,##0"),
            ("#,##0;[Red]\\-#,##0", "#,##0;[Red]\\-#,##0"),
            ("0;-0;\"-\"??;_-@_-", "0;\\-0;\"-\"??;_-@_-"),
            ("_-* #,##0_-;-* #,##0_-", "_-* #,##0_-;\\-* #,##0_-"),
            ("000-0000", "000\\-0000"),
            ("0.00E-00;-0.00E-00", "0.00E-00;\\-0.00E-00"),
            ("yyyy-mm-dd", "yyyy-mm-dd"),
            ("[h]:mm;-[h]:mm", "[h]:mm;\\-[h]:mm"),
            ("[$-409]d-mmm", "[$-409]d-mmm"),
            ("General;-General", "General;\\-General"),
            ("0\"a-b", "0\"a-b"),
            ("", ""),
        ] {
            assert_eq!(as_stored(code), stored);
            let same = |x: f64| f(code, x) == f(stored, x);
            let number = !code.contains("\"a-b") && !code.contains(['m', 'd']);
            assert!(!number || [1234.5, -1234.5, 0.0].into_iter().all(same));
        }
    }

    #[test]
    fn exponents() {
        assert_eq!(f("0.0e+0", 5200.0), "5.2e+3");
        assert_eq!(f("0.0E-00", 5200.0), "5.2E03");
        assert_eq!(f("(#.#)E+(#)", 5200.0), "(5.2)E(+3)");
        assert_eq!(f("??0.0e+0", 5200.0), "  5.2e+3");
        assert_eq!(f("0.0e+???", 5200.0), "5.2e+  3");
        assert_eq!(f("##0.0e+0", 0.0), "000.0e+0");
        assert_eq!(f("#.#e+0", 0.0), "0.e+0");
        assert_eq!(f("0e+0%", 5200.0), "5e+3%");
        assert_eq!(f("0.0e+0", 9.96), "1.0e+1");
    }

    #[test]
    fn places_and_commas() {
        assert_eq!(f("?,???,??0", 4321.0), "    4,321");
        assert_eq!(f("?,???,??0", -4321.0), "-    4,321");
        assert_eq!(f(",0", 4321.0), ",4321");
        assert_eq!(f("0,.0,", 4_321_000.0), "4.3");
        assert_eq!(f("\"no. \"0", -4.0), "-no. 4");
        // Fifteen digits, then zeros.
        assert_eq!(f("0", 2f64.powi(60)), "1152921504606850000");
        assert_eq!(f("0.0%", 0.0005), "0.1%");
    }

    #[test]
    fn general_in_a_cell() {
        assert_eq!(f("General", 2.0 / 3.0), "0.666666667");
        assert_eq!(f("General", -2.0 / 3.0), "-0.666666667");
        assert_eq!(f("General", 98_765_432_109.0), "98765432109");
        assert_eq!(f("General", 987_654_321_098.0), "9.87654E+11");
        assert_eq!(f("General", 0.000_023_456_789), "2.34568E-05");
        assert_eq!(f("General", 0.000_02), "0.00002");
        assert_eq!(f("General\" m\"", -1.5), "-1.5 m");
    }

    #[test]
    fn one_condition() {
        assert_eq!(f("[>5]0\" many\"", 7.0), "7 many");
        assert_eq!(f("[>5]0\" many\"", 3.5), "3.5");
        assert_eq!(f("[>-5]0\" many\"", -3.0), "-3 many");
        let unsure = text_value("[>5]0", &Value::Num(-3.0), false);
        assert_eq!(unsure, Err(NotShown::Unsure));
    }

    #[test]
    fn as_excel_shows_them() {
        // No place before the point: the whole part stands there all the same.
        assert_eq!(f(".00", 7.14159), "7.14");
        assert_eq!(f(".00", 0.5), ".50");
        assert_eq!(f("$.00", 7.14159), "$7.14");
        assert_eq!(f(".00%", 0.5), "50.00%");
        assert_eq!(f(".00;(.00)", -7.14), "(7.14)");
        assert_eq!(f("0.0x", 5.0), "5.0x");
        assert_eq!(f("\\r", -1.0), "r");
        // Fractions are convergents, not the closest ones.
        assert_eq!(f("# ?/?", 12.3), "12 1/3");
        assert_eq!(f("# ?/?", -123.456), "-123 1/2");
        assert_eq!(f("# ??/??", 0.55631), "  5/9 ");
        assert_eq!(f("# ???/???", 1.11047), "1  19/172");
        let t = |c: &str, n: f64| text_value(c, &Value::Num(n), false);
        for c in [
            ".00E+00",
            "0\" \"e",
            "bbbb",
            "[<=-25]0;[>=25]0;0",
            "# ?/??",
            ".",
        ] {
            assert_eq!(t(c, -25.0), Err(NotShown::Unsure), "{c}");
        }
        assert_eq!(t("0\"", 1.0), Err(NotShown::Never));
        assert_eq!(t("ss.0 .0", 0.5), Err(NotShown::Unsure));
    }

    #[test]
    fn names_in_the_language_of_the_format() {
        let t = |c: &str| text_value(c, &Value::Num(45_366.0), false);
        assert_eq!(t("[$-407]d. mmmm yyyy").unwrap(), "15. März 2024");
        assert_eq!(t("[$-de-DE]dddd").unwrap(), "Freitag");
        assert_eq!(t("[$-40C]dddd d mmmm").unwrap(), "vendredi 15 mars");
        assert_eq!(t("[$-409]mmm d").unwrap(), "Mar 15");
        assert_eq!(t("[$-10409]d/m/yyyy").unwrap(), "15/3/2024");
        for c in [
            "[$-F800]dddd",
            "[$-x-systime]h:mm",
            "[$-2000401]0",
            "[$-1070000]d/m/yyyy",
            "[$-en-US,200]0",
            "[$-411]AM/PM h:mm",
        ] {
            assert_eq!(t(c), Err(NotShown::Unsure), "{c}");
        }
        assert_eq!(t("[$-41D]yyyy-mm-dd").unwrap(), "2024-03-15");
        for c in [
            "[$-41D]mmmm",
            "[$-C07]mmmm",
            "[$-407]mmm",
            "[$-816]mmmm",
            "[$-2010407]mmmm",
        ] {
            assert_eq!(t(c), Err(NotShown::Unsure), "{c}");
        }
        let cell = format_value("[$-409]mmmm", &Value::Num(45_366.0), &Locale::DE, false);
        assert_eq!(cell.unwrap(), "March");
    }

    #[test]
    fn truth_values_are_texts() {
        let t = |c: &str| text_value(c, &Value::Bool(true), false).unwrap();
        assert_eq!(t("0.00"), "TRUE");
        assert_eq!(t("0;0;0;<@>"), "<TRUE>");
    }

    #[test]
    fn counted_from_1904() {
        let t = |c: &str, n: f64| text_value(c, &Value::Num(n), true);
        assert_eq!(t("yyyy-mm-dd", 0.0).unwrap(), "1904-01-01");
        assert_eq!(t("[h]:mm", -1.25).unwrap(), "-30:00");
        assert_eq!(t("h:mm", -0.25), Err(NotShown::Unsure));
        let t = |c: &str, n: f64| text_value(c, &Value::Num(n), false);
        assert_eq!(t("[h]:mm", -1.25), Err(NotShown::Never));
    }

    #[test]
    fn numbers() {
        assert_eq!(f("0", 3.7), "4");
        assert_eq!(f("0.00", 3.14659), "3.15");
        assert_eq!(f("0.00", 1.005), "1.01");
        assert_eq!(f("#,##0", 1234567.0), "1,234,567");
        assert_eq!(f("#,##0.00", -1234.5), "-1,234.50");
        assert_eq!(f("#,##0.00", 0.5), "0.50");
        assert_eq!(f("#.##", 0.5), ".5");
        assert_eq!(f("#.##", 2.0), "2.");
        assert_eq!(f("0.0#", 2.0), "2.0");
        assert_eq!(f("000", 7.0), "007");
        assert_eq!(f("0%", 0.256), "26%");
        assert_eq!(f("0.0%", 0.256), "25.6%");
        assert_eq!(f("0,", 1234567.0), "1235");
        assert_eq!(f("0.0,,\"M\"", 1234567.0), "1.2M");
        assert_eq!(f("0.00E+00", 12345.0), "1.23E+04");
        assert_eq!(f("0.00E+00", 0.00012345), "1.23E-04");
        assert_eq!(f("##0.0E+0", 12345.0), "12.3E+3");
        assert_eq!(f("\"$\"#,##0.00", 1234.5), "$1,234.50");
        assert_eq!(f("#,##0.00 \"€\"", 1234.5), "1,234.50 €");
        assert_eq!(f("[$€-407] #,##0.00", 5.0), "€ 5.00");
        assert_eq!(f("000-00-0000", 123456789.0), "123-45-6789");
        assert_eq!(f("0000", 12345.0), "12345");
        assert_eq!(f("General", 0.1 + 0.2), "0.3");
        assert_eq!(f("0.00", -0.001), "-0.00");
    }

    #[test]
    fn sections() {
        assert_eq!(f("#,##0;(#,##0)", -1234.0), "(1,234)");
        assert_eq!(f("#,##0;(#,##0)", 1234.0), "1,234");
        assert_eq!(f("0;-0;\"zero\"", 0.0), "zero");
        assert_eq!(f("[Red]0;[Blue]-0", -5.0), "-5");
        assert_eq!(f("[>=100]\"high\";[<0]\"neg\";\"mid\"", 150.0), "high");
        assert_eq!(f("[>=100]\"high\";[<0]\"neg\";\"mid\"", -1.0), "neg");
        assert_eq!(f("[>=100]\"high\";[<0]\"neg\";\"mid\"", 50.0), "mid");
        assert_eq!(
            f("_(* #,##0.00_);_(* (#,##0.00);_(* \"-\"??_);_(@_)", 12.5),
            " 12.50 "
        );
        assert_eq!(
            f("_(* #,##0.00_);_(* (#,##0.00);_(* \"-\"??_);_(@_)", -12.5),
            " (12.50)"
        );
        let t = format_value("0;-0;0;\"<\"@\">\"", &Value::text("hi"), &Locale::EN, false).unwrap();
        assert_eq!(t, "<hi>");
        assert_eq!(
            format_value("0.00", &Value::text("abc"), &Locale::EN, false).unwrap(),
            "abc"
        );
    }

    #[test]
    fn dates() {
        let d = 46_374.0 + (18.0 * 3600.0 + 5.0 * 60.0 + 9.0) / 86_400.0;
        assert_eq!(f("yyyy-mm-dd", d), "2026-12-18");
        assert_eq!(f("d/m/yy", d), "18/12/26");
        assert_eq!(f("dddd, d mmmm yyyy", d), "Friday, 18 December 2026");
        assert_eq!(f("ddd d mmm", d), "Fri 18 Dec");
        assert_eq!(f("hh:mm:ss", d), "18:05:09");
        assert_eq!(f("h a/p", d), "6 p");
        assert_eq!(f("[h]\" = \"h", 1.5), "36 = 36");
        assert_eq!(f("h:mm AM/PM", d), "6:05 PM");
        assert_eq!(f("yyyy-mm-dd hh:mm", d), "2026-12-18 18:05");
        assert_eq!(f("[h]:mm", 1.5), "36:00");
        assert_eq!(f("[m]", 1.0 / 24.0), "60");
        assert_eq!(f("mm:ss.00", 0.5 / 86_400.0), "00:00.50");
        assert_eq!(f("hh:mm:ss", 0.999_999_9), "00:00:00");
        assert_eq!(f("yyyy-mm-dd", 60.0), "1900-02-29");
        assert!(format_value("yyyy-mm-dd", &Value::Num(-1.0), &Locale::EN, false).is_none());
        let de = format_value("dddd, d. mmmm yyyy", &Value::Num(d), &Locale::DE, false).unwrap();
        assert_eq!(de, "Freitag, 18. Dezember 2026");
        assert_eq!(
            format_value("#,##0.00", &Value::Num(1234.5), &Locale::DE, false).unwrap(),
            "1.234,50"
        );
        assert!(is_date_format("dd.mm.yyyy"));
        assert!(!is_date_format("0.00"));
        assert!(!is_date_format("\"day\" 0"));
    }

    #[test]
    fn fractions() {
        assert_eq!(f("# ?/?", 2.5), "2 1/2");
        assert_eq!(f("# ??/??", 0.3125), "  5/16");
        assert_eq!(f("# ?/8", 2.375), "2 3/8");
        assert_eq!(f("?/?", 0.75), "3/4");
        assert_eq!(f("# ?/?", 3.0), "3    ");
        assert_eq!(f("# #/#", 3.0), "3");
        assert_eq!(f("# #/#", 0.4), "2/5");
        assert_eq!(f("0 #/#", 0.4), "0 2/5");
        assert_eq!(f("# 0/0", 3.0), "3 0/1");
        assert_eq!(f("# ??/??", 6.25), "6  1/4 ");
        assert_eq!(f("# 00/000", 6.25), "6 01/004");
        assert_eq!(f("# ??/100", 6.25), "6 25/100");
        assert_eq!(f("# ?/8 \"in\"", 6.25), "6 2/8 in");
        assert_eq!(f("#/#", -2.5), "-5/2");
        assert_eq!(f("# #/#", 4.999), "5");
        assert_eq!(f("# ?/?", 0.0), "0    ");
    }

    #[test]
    fn bad_codes() {
        assert!(validate("0.00").is_ok());
        assert!(validate("\"abc").is_err());
        assert!(validate("[Red").is_err());
        assert!(validate("0;0;0;0;0").is_err());
        assert!(validate("abc").is_err());
        assert!(validate("yyyy #").is_err());
        assert!(validate("").is_err());
        assert!(validate(&"0".repeat(300)).is_err());
        assert!(validate("[Nonsense]0").is_err());
    }

    #[test]
    fn locales() {
        assert_eq!(Locale::find("de", None).decimal, ",");
        assert_eq!(Locale::find("de-CH", None).group, "\u{2019}");
        assert_eq!(Locale::find("en", Some("US")).date, "m/d/yyyy");
        assert_eq!(Locale::find("xx", None).lang, "en");
    }
}
