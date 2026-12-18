//! Number formats: `#,##0.00`, `0%`, `yyyy-mm-dd`, `[h]:mm`, `# ?/?`.
//!
//! A format code is always written the English way, with a point for the
//! decimals and a comma for the thousands; that is how files store it. The
//! [`Locale`] says how the result is shown.

use crate::date::{weekday, ymd_from_serial};
use crate::formula::functions::round_half;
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
    /// `E+` or `E-`: whether a plus is shown.
    Exp(bool),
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
    AmPm(bool),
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
                    | Tok::AmPm(_)
            )
        })
    }

    fn is_number(&self) -> bool {
        self.toks
            .iter()
            .any(|t| matches!(t, Tok::Digit(_) | Tok::Percent | Tok::Exp(_)))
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
                    return Err("a quote is not closed".into());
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
                    let sign = rest.split('-').next().unwrap_or("");
                    if !sign.is_empty() {
                        sec.toks.push(Tok::Lit(sign.to_owned()));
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
            '/' => {
                sec.toks.push(Tok::Slash);
                i += 1;
            }
            '@' => {
                sec.toks.push(Tok::At);
                i += 1;
            }
            'E' | 'e' if matches!(src.get(i + 1), Some('+' | '-')) => {
                sec.toks.push(Tok::Exp(src[i + 1] == '+'));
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
                let rest: String = src[i..]
                    .iter()
                    .take(5)
                    .collect::<String>()
                    .to_ascii_uppercase();
                if rest.starts_with("AM/PM") {
                    sec.toks.push(Tok::AmPm(true));
                    i += 5;
                } else if rest.starts_with("A/P") {
                    sec.toks.push(Tok::AmPm(false));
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
    // after hours or right before seconds.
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
                    || matches!(next, Some(Tok::Second(_) | Tok::Elapsed('s', _))));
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
            .any(|t| matches!(t, Tok::Digit('#' | '?') | Tok::Percent | Tok::Exp(_)))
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

    /// Shows a value.
    pub fn render(&self, v: &Value, loc: &Locale) -> Option<String> {
        match v {
            Value::Num(n) => self.render_num(*n, loc),
            Value::Text(s) => Some(self.render_text(s)),
            Value::Bool(b) => Some(if *b { "TRUE" } else { "FALSE" }.into()),
            Value::Empty => self.render_num(0.0, loc),
            Value::Err(e) => Some(e.as_str().into()),
            _ => None,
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
                Tok::Lit(l) => out.push_str(l),
                Tok::At => out.push_str(s),
                Tok::Pad => out.push(' '),
                _ => {}
            }
        }
        out
    }

    fn render_num(&self, n: f64, loc: &Locale) -> Option<String> {
        let s = &self.sections;
        let numeric: Vec<&Section> = if s.len() == 4 {
            s[..3].iter().collect()
        } else {
            s.iter().filter(|x| !x.has_text() || s.len() == 1).collect()
        };
        if numeric.is_empty() {
            return Some(general_loc(n, loc));
        }
        // Which section applies, and whether it shows the sign itself.
        let (sec, abs) = if numeric.iter().any(|x| x.cond.is_some()) {
            let mut chosen = None;
            for (i, x) in numeric.iter().enumerate() {
                let fits = match x.cond {
                    Some(c) => c.holds(n),
                    None => true,
                };
                if fits {
                    chosen = Some((
                        *x,
                        i > 0 && n < 0.0 && x.cond.is_none()
                            || matches!(x.cond, Some(Cond::Lt(_) | Cond::Le(_))) && n < 0.0,
                    ));
                    break;
                }
            }
            chosen?
        } else {
            match numeric.len() {
                1 => (numeric[0], false),
                2 => {
                    if n < 0.0 {
                        (numeric[1], true)
                    } else {
                        (numeric[0], false)
                    }
                }
                _ => {
                    if n > 0.0 {
                        (numeric[0], false)
                    } else if n < 0.0 {
                        (numeric[1], true)
                    } else {
                        (numeric[2], false)
                    }
                }
            }
        };
        if sec.has_text() && !sec.is_number() && !sec.is_date() && !sec.is_general() {
            // A text format on a number shows the number as it is.
            return Some(general_loc(n, loc));
        }
        if sec.is_date() {
            return render_date(sec, n, loc);
        }
        let shown = if abs { n.abs() } else { n };
        Some(render_number(sec, shown, loc))
    }
}

fn general_loc(n: f64, loc: &Locale) -> String {
    let s = general(n);
    if loc.decimal == "." {
        s
    } else {
        s.replace('.', loc.decimal)
    }
}

fn render_date(sec: &Section, serial: f64, loc: &Locale) -> Option<String> {
    if serial < 0.0 {
        return None;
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
        n.min(3)
    };
    let scale = 10f64.powi(frac_digits as i32);
    // Round once, to what the format shows, and carry into the days.
    let total_units = (serial * 86_400.0 * scale).round();
    let day_units = 86_400.0 * scale;
    let days = (total_units / day_units).floor();
    let in_day = total_units - days * day_units;
    let secs_in_day = (in_day / scale).floor();
    let sub = in_day - secs_in_day * scale;
    let (y, mo, d) = ymd_from_serial(days)?;
    let (h, mi, s) = (
        (secs_in_day / 3600.0) as u32,
        (secs_in_day / 60.0) as u32 % 60,
        secs_in_day as u32 % 60,
    );
    let twelve = sec.toks.iter().any(|t| matches!(t, Tok::AmPm(_)));
    let total_secs = days * 86_400.0 + secs_in_day;
    let mut out = String::new();
    let mut after_point = false;
    let mut sub_done = false;
    for t in &sec.toks {
        let was_point = after_point;
        after_point = false;
        match t {
            Tok::Lit(l) => out.push_str(l),
            Tok::Pad => out.push(' '),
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
                3 => out.push_str(loc.short_days[weekday(days) as usize]),
                _ => out.push_str(loc.days[weekday(days) as usize]),
            },
            Tok::Hour(n) => {
                let hh = if twelve { (h + 11) % 12 + 1 } else { h };
                out.push_str(&if *n >= 2 {
                    format!("{hh:02}")
                } else {
                    hh.to_string()
                });
            }
            Tok::Minute(n) => out.push_str(&if *n >= 2 {
                format!("{mi:02}")
            } else {
                mi.to_string()
            }),
            Tok::Second(n) => out.push_str(&if *n >= 2 {
                format!("{s:02}")
            } else {
                s.to_string()
            }),
            Tok::Elapsed(unit, n) => {
                let v = match unit {
                    'h' => (total_secs / 3600.0).floor(),
                    'm' => (total_secs / 60.0).floor(),
                    _ => total_secs,
                };
                out.push_str(&format!("{:0width$}", v as u64, width = *n));
            }
            Tok::AmPm(long) => out.push_str(match (h < 12, long) {
                (true, true) => "AM",
                (false, true) => "PM",
                (true, false) => "A",
                (false, false) => "P",
            }),
            Tok::Point => {
                out.push_str(if frac_digits > 0 { loc.decimal } else { "." });
                after_point = true;
            }
            Tok::Digit('0') => {
                if (was_point || sub_done) && frac_digits > 0 {
                    if !sub_done {
                        out.push_str(&format!("{:0width$}", sub as u64, width = frac_digits));
                        sub_done = true;
                    }
                    after_point = was_point;
                } else {
                    out.push('0');
                }
            }
            Tok::Group => out.push(','),
            Tok::Slash => out.push('/'),
            _ => {}
        }
    }
    Some(out)
}

fn render_number(sec: &Section, n: f64, loc: &Locale) -> String {
    if sec.is_general() && !sec.is_number() {
        let mut out = String::new();
        for t in &sec.toks {
            match t {
                Tok::Lit(l) => out.push_str(l),
                Tok::General => out.push_str(&general_loc(n, loc)),
                Tok::Pad => out.push(' '),
                _ => {}
            }
        }
        return out;
    }
    let toks = &sec.toks;
    let negative = n < 0.0;
    let mut v = n.abs();
    // Percent signs scale by a hundred each.
    for t in toks {
        if *t == Tok::Percent {
            v *= 100.0;
        }
    }
    let point = toks.iter().position(|t| *t == Tok::Point);
    let exp = toks.iter().position(|t| matches!(t, Tok::Exp(_)));
    let slash = toks.iter().position(|t| *t == Tok::Slash);
    let int_end = point.or(exp).unwrap_or(toks.len());
    let frac_end = exp.unwrap_or(toks.len());
    // Commas right after the last digit divide by a thousand each; commas
    // between the digits before the point group the thousands.
    let last_int_digit = toks[..int_end]
        .iter()
        .rposition(|t| matches!(t, Tok::Digit(_)));
    let mut grouping = false;
    for (i, t) in toks[..int_end].iter().enumerate() {
        if *t == Tok::Group
            && last_int_digit.is_some_and(|l| i < l)
            && toks[..i].iter().any(|t| matches!(t, Tok::Digit(_)))
        {
            grouping = true;
        }
    }
    if let Some(l) = toks[..frac_end]
        .iter()
        .rposition(|t| matches!(t, Tok::Digit(_)))
    {
        for t in &toks[l + 1..frac_end] {
            if *t != Tok::Group {
                break;
            }
            v /= 1000.0;
        }
    }
    let int_places = toks[..int_end]
        .iter()
        .filter(|t| matches!(t, Tok::Digit(_)))
        .count();
    let frac_places = match point {
        Some(p) => toks[p..frac_end]
            .iter()
            .filter(|t| matches!(t, Tok::Digit(_)))
            .count(),
        None => 0,
    };
    if let (Some(sl), None) = (slash, exp) {
        if point.is_none() {
            return render_fraction(sec, sl, v, negative);
        }
    }
    // The exponent, if the format has one.
    let mut exponent = 0i32;
    if exp.is_some() && v != 0.0 {
        let step = int_places.max(1) as i32;
        let e = v.log10().floor() as i32;
        exponent = e.div_euclid(step) * step;
        v /= 10f64.powi(exponent);
        let rounded = round_half(v, frac_places as i32);
        if rounded >= 10f64.powi(step) {
            exponent += step;
            v /= 10f64.powi(step);
        }
    }
    let rounded = round_half(v, frac_places as i32);
    let text = format!("{:.*}", frac_places, rounded);
    let (int_digits, frac_digits) = match text.split_once('.') {
        Some((i, f)) => (i.to_owned(), f.to_owned()),
        None => (text, String::new()),
    };
    // No digit before the point when the number is below one: `#` shows
    // nothing then, `0` shows a zero.
    let int_digits: Vec<char> = if int_digits == "0" {
        Vec::new()
    } else {
        int_digits.chars().collect()
    };
    let frac_digits: Vec<char> = frac_digits.chars().collect();

    // The whole part, from the right.
    let mut int_out: Vec<String> = Vec::new();
    let mut di = int_digits.len();
    let mut emitted = 0usize;
    let first_digit_tok = toks[..int_end]
        .iter()
        .position(|t| matches!(t, Tok::Digit(_)));
    let push_digit = |out: &mut Vec<String>, c: char, emitted: &mut usize| {
        if grouping && *emitted > 0 && *emitted % 3 == 0 {
            out.push(loc.group.to_owned());
        }
        out.push(c.to_string());
        *emitted += 1;
    };
    for (i, t) in toks[..int_end].iter().enumerate().rev() {
        match t {
            Tok::Digit(kind) => {
                if di > 0 {
                    di -= 1;
                    push_digit(&mut int_out, int_digits[di], &mut emitted);
                } else {
                    match kind {
                        '0' => push_digit(&mut int_out, '0', &mut emitted),
                        '?' => int_out.push(" ".into()),
                        _ => {}
                    }
                }
                if Some(i) == first_digit_tok {
                    while di > 0 {
                        di -= 1;
                        push_digit(&mut int_out, int_digits[di], &mut emitted);
                    }
                }
            }
            Tok::Lit(l) => int_out.push(l.clone()),
            Tok::Pad => int_out.push(" ".into()),
            Tok::Percent => int_out.push("%".into()),
            _ => {}
        }
    }
    let mut out = String::new();
    // A sign of its own only when no section took care of it.
    if negative && (rounded != 0.0 || frac_places > 0 || int_places > 0) && n != 0.0 {
        out.push('-');
    }
    for piece in int_out.iter().rev() {
        out.push_str(piece);
    }
    // The decimals, from the left.
    if let Some(p) = point {
        let mut fi = 0;
        // Zeros at the end are dropped where the format has `#`.
        let mut keep = frac_digits.len();
        let kinds: Vec<char> = toks[p..frac_end]
            .iter()
            .filter_map(|t| match t {
                Tok::Digit(k) => Some(*k),
                _ => None,
            })
            .collect();
        while keep > 0 && frac_digits[keep - 1] == '0' && kinds.get(keep - 1) != Some(&'0') {
            keep -= 1;
        }
        let mut frac_out = String::new();
        let mut any = false;
        for t in &toks[p + 1..frac_end] {
            match t {
                Tok::Digit(kind) => {
                    if fi < keep {
                        frac_out.push(frac_digits[fi]);
                        any = true;
                    } else if *kind == '?' {
                        frac_out.push(' ');
                    }
                    fi += 1;
                }
                Tok::Lit(l) => frac_out.push_str(l),
                Tok::Pad => frac_out.push(' '),
                Tok::Percent => frac_out.push('%'),
                _ => {}
            }
        }
        // The point stays even when no decimals follow, as in Excel.
        let _ = any;
        out.push_str(loc.decimal);
        out.push_str(&frac_out);
    }
    if let Some(e) = exp {
        out.push('E');
        if exponent < 0 {
            out.push('-');
        } else if toks[e] == Tok::Exp(true) {
            out.push('+');
        }
        let places = toks[e + 1..]
            .iter()
            .filter(|t| matches!(t, Tok::Digit(_)))
            .count()
            .max(1);
        out.push_str(&format!("{:0width$}", exponent.abs(), width = places));
        for t in &toks[e + 1..] {
            match t {
                Tok::Lit(l) => out.push_str(l),
                Tok::Pad => out.push(' '),
                Tok::Percent => out.push('%'),
                _ => {}
            }
        }
    }
    out
}

fn render_fraction(sec: &Section, slash: usize, v: f64, negative: bool) -> String {
    let toks = &sec.toks;
    // The denominator: a fixed number such as 8, or as many digits as there
    // are placeholders.
    let den_places = toks[slash + 1..]
        .iter()
        .filter(|t| matches!(t, Tok::Digit(_)))
        .count();
    let fixed: Option<u64> = match toks.get(slash + 1) {
        Some(Tok::Lit(l)) if den_places == 0 => l.trim().parse().ok().filter(|d| *d > 0),
        _ => None,
    };
    // The numerator placeholders are the digits directly before the slash;
    // digits before a gap are the whole part.
    let mut num_start = slash;
    while num_start > 0 && matches!(toks[num_start - 1], Tok::Digit(_)) {
        num_start -= 1;
    }
    let has_whole = toks[..num_start].iter().any(|t| matches!(t, Tok::Digit(_)));
    let whole = if has_whole { v.floor() } else { 0.0 };
    let frac = v - whole;
    let (mut num, mut den) = match fixed {
        Some(d) => ((frac * d as f64).round() as u64, d),
        None => best_fraction(frac, 10u64.pow(den_places.clamp(1, 7) as u32) - 1),
    };
    let mut whole = whole;
    if has_whole && num == den {
        whole += 1.0;
        num = 0;
    }
    if num == 0 && fixed.is_none() {
        den = 1;
    }
    let mut out = String::new();
    if negative && v != 0.0 {
        out.push('-');
    }
    let num_places = slash - num_start;
    let show_frac = num != 0 || !has_whole;
    for (i, t) in toks.iter().enumerate() {
        match t {
            Tok::Digit(kind) if i < num_start => {
                // The whole part is written at its last placeholder.
                let last = toks[..num_start]
                    .iter()
                    .rposition(|t| matches!(t, Tok::Digit(_)));
                if Some(i) == last {
                    if whole != 0.0 || *kind == '0' {
                        out.push_str(&format!("{}", whole as u64));
                    } else if !show_frac {
                        out.push('0');
                    }
                }
            }
            Tok::Digit(_) if i == num_start => {
                let s = num.to_string();
                if show_frac {
                    out.push_str(&format!("{s:>num_places$}"));
                } else {
                    out.push_str(&" ".repeat(num_places.max(1)));
                }
            }
            Tok::Digit(_) if i < slash => {}
            Tok::Slash => out.push(if show_frac { '/' } else { ' ' }),
            Tok::Digit(_) => {
                let first = toks[slash + 1..]
                    .iter()
                    .position(|t| matches!(t, Tok::Digit(_)))
                    .map(|p| p + slash + 1);
                if Some(i) == first {
                    let s = den.to_string();
                    if show_frac {
                        out.push_str(&format!("{s:<den_places$}"));
                    } else {
                        out.push_str(&" ".repeat(den_places));
                    }
                }
            }
            Tok::Lit(l) => {
                if i == slash + 1 && fixed.is_some() && !show_frac {
                    out.push_str(&" ".repeat(l.len()));
                } else {
                    out.push_str(l);
                }
            }
            Tok::Pad => out.push(' '),
            _ => {}
        }
    }
    out
}

/// The fraction closest to `x` whose denominator is at most `max_den`.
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
            // The best in between: as many steps as still fit.
            let t = if k1 == 0 { 0 } else { (max_den - k0) / k1 };
            if t > 0 {
                let (hm, km) = (t * h1 + h0, t * k1 + k0);
                if (x - hm as f64 / km as f64).abs() < (x - h1 as f64 / k1.max(1) as f64).abs() {
                    return (hm, km);
                }
            }
            break;
        }
        (h0, k0, h1, k1) = (h1, k1, h2, k2);
        let f = r - a as f64;
        if f < 1e-12 {
            break;
        }
        r = 1.0 / f;
    }
    if k1 == 0 { (0, 1) } else { (h1, k1) }
}

/// Shows a value in a format, or `None` if the code is not a format or the
/// value cannot be shown in it, as a date before 1900.
pub fn format_value(code: &str, v: &Value, loc: &Locale) -> Option<String> {
    if code.is_empty() {
        return Some(match v {
            Value::Text(s) => s.to_string(),
            _ => String::new(),
        });
    }
    Format::parse(code).ok()?.render(v, loc)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn f(code: &str, n: f64) -> String {
        format_value(code, &Value::Num(n), &Locale::EN).unwrap_or_else(|| panic!("{code}"))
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
        let t = format_value("0;-0;0;\"<\"@\">\"", &Value::text("hi"), &Locale::EN).unwrap();
        assert_eq!(t, "<hi>");
        assert_eq!(
            format_value("0.00", &Value::text("abc"), &Locale::EN).unwrap(),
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
        assert_eq!(f("h:mm AM/PM", d), "6:05 PM");
        assert_eq!(f("yyyy-mm-dd hh:mm", d), "2026-12-18 18:05");
        assert_eq!(f("[h]:mm", 1.5), "36:00");
        assert_eq!(f("[m]", 1.0 / 24.0), "60");
        assert_eq!(f("mm:ss.00", 0.5 / 86_400.0), "00:00.50");
        assert_eq!(f("hh:mm:ss", 0.999_999_9), "00:00:00");
        assert_eq!(f("yyyy-mm-dd", 60.0), "1900-02-29");
        assert!(format_value("yyyy-mm-dd", &Value::Num(-1.0), &Locale::EN).is_none());
        let de = format_value("dddd, d. mmmm yyyy", &Value::Num(d), &Locale::DE).unwrap();
        assert_eq!(de, "Freitag, 18. Dezember 2026");
        assert_eq!(
            format_value("#,##0.00", &Value::Num(1234.5), &Locale::DE).unwrap(),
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
