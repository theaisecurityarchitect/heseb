//! The currency of a workbook that is there: where a change asks for the
//! format `currency` and does not say which, it is read from the formats of
//! the cells.

use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

use serde_json::Value as Json;

use super::styles::StyleBook;
use super::{Work, column_looks};
use crate::Problem;
use crate::style::FormatContext;

/// A currency as a workbook writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Money {
    /// The sign, or its code.
    pub(crate) sign: String,
    /// Whether it stands after the number.
    after: bool,
    /// Whether a space parts it from the number behind it.
    space: bool,
    /// Whether it has decimals.
    decimals: bool,
    /// The codes of the currencies it may be: `kr` is that of four countries.
    may_be: Vec<String>,
}

impl Money {
    /// Lets named formats write this currency, as the workbook does.
    pub(crate) fn lay_over(&self, fmt: &mut FormatContext) {
        fmt.currency.clone_from(&self.sign);
        if self.space && !self.after {
            fmt.currency.push(' ');
        }
        fmt.locale.currency_after = self.after;
        fmt.currency_decimals = if self.decimals { 2 } else { 0 };
    }
}

/// How many currencies a warning names.
const SHOWN: usize = 5;

/// What the formats of the cells of a workbook say.
pub(super) enum Used {
    One(Money),
    None,
    /// Several, as they are written; not many more than are shown.
    Several(Vec<String>),
    /// Amounts in the currency of whoever opens the file.
    Readers,
}

/// Whether instructions may ask for a format that needs a currency. Whether
/// they do shows when it is written, see `FormatContext::asked`.
pub(super) fn is_asked(v: &Json) -> bool {
    let mut stack: Vec<&Json> = match v {
        // The data holds no formats.
        Json::Object(m) => (m.iter())
            .filter(|(k, _)| !matches!(k.as_str(), "data" | "let"))
            .map(|(_, v)| v)
            .collect(),
        _ => return false,
    };
    while let Some(v) = stack.pop() {
        match v {
            Json::Object(m) => {
                let format = m.get("format").and_then(Json::as_str).map(str::trim);
                if format.is_some_and(|f| {
                    f.eq_ignore_ascii_case("currency") || f.eq_ignore_ascii_case("accounting")
                }) {
                    return true;
                }
                stack.extend(m.values());
            }
            Json::Array(a) => stack.extend(a),
            _ => {}
        }
    }
    false
}

/// Whether a character is the sign of a currency.
const fn is_sign(c: char) -> bool {
    matches!(
        c,
        '$' | '£' | '¥' | '֏' | '؋' | '৳' | '฿' | '៛' | '\u{20A0}'
            ..='\u{20C0}' | '﷼' | '＄' | '￡' | '￥' | '￦'
    )
}

/// The codes of the currencies of the world.
const CODES: &str = "AED AFN ALL AMD ANG AOA ARS AUD AWG AZN BAM BBD BDT BGN BHD BIF BMD BND BOB \
    BRL BSD BTN BWP BYN BZD CAD CDF CHF CLP CNY COP CRC CUP CVE CZK DJF DKK DOP DZD EGP ERN ETB \
    EUR FJD FKP GBP GEL GHS GIP GMD GNF GTQ GYD HKD HNL HTG HUF IDR ILS INR IQD IRR ISK JMD JOD \
    JPY KES KGS KHR KMF KPW KRW KWD KYD KZT LAK LBP LKR LRD LSL LYD MAD MDL MGA MKD MMK MNT MOP \
    MRU MUR MVR MWK MXN MYR MZN NAD NGN NIO NOK NPR NZD OMR PAB PEN PGK PHP PKR PLN PYG QAR RON \
    RSD RUB RWF SAR SBD SCR SDG SEK SGD SHP SLE SOS SRD SSP STN SVC SYP SZL THB TJS TMT TND TOP \
    TRY TTD TWD TZS UAH UGX USD UYU UZS VES VND VUV WST XAF XCD XOF XPF YER ZAR ZMW ZWG";

/// Codes that are words too, and the sign of South Africa: beside a number
/// they may say "ALL" or "TOP", or name what R stands for.
const DOUBTFUL: &[&str] = &[
    "ALL", "AMD", "ANG", "BAM", "BOB", "COP", "CUP", "ERN", "GEL", "GIP", "LAK", "MAD", "MOP",
    "MUR", "NAD", "PEN", "R", "SCR", "SLE", "SOS", "TOP", "TRY",
];

/// How currencies are written beside their codes, and which ones that may
/// mean, the likeliest first.
const SPELLINGS: &[(&str, &str)] = &[
    ("€", "EUR"),
    ("Euro", "EUR"),
    ("EURO", "EUR"),
    ("euro", "EUR"),
    ("$", "USD"),
    ("＄", "USD"),
    ("US$", "USD"),
    ("$US", "USD"),
    ("USD$", "USD"),
    ("CA$", "CAD"),
    ("C$", "CAD"),
    ("$CA", "CAD"),
    ("CAD$", "CAD"),
    ("A$", "AUD"),
    ("AU$", "AUD"),
    ("$AU", "AUD"),
    ("NZ$", "NZD"),
    ("$NZ", "NZD"),
    ("HK$", "HKD"),
    ("$HK", "HKD"),
    ("S$", "SGD"),
    ("SG$", "SGD"),
    ("NT$", "TWD"),
    ("R$", "BRL"),
    ("R", "ZAR"),
    ("MX$", "MXN"),
    ("Mex$", "MXN"),
    ("£", "GBP"),
    ("￡", "GBP"),
    ("¥", "JPY CNY"),
    ("￥", "JPY CNY"),
    ("円", "JPY"),
    ("元", "CNY"),
    ("RMB", "CNY"),
    ("₩", "KRW"),
    ("￦", "KRW"),
    ("원", "KRW"),
    ("₹", "INR"),
    ("Rs", "INR PKR LKR NPR MUR"),
    ("Rs.", "INR PKR LKR NPR MUR"),
    ("₺", "TRY"),
    ("TL", "TRY"),
    ("₽", "RUB"),
    ("руб", "RUB"),
    ("руб.", "RUB"),
    ("р.", "RUB"),
    ("zł", "PLN"),
    ("Kč", "CZK"),
    ("Ft", "HUF"),
    ("Ft.", "HUF"),
    ("kr", "SEK NOK DKK ISK"),
    ("kr.", "SEK NOK DKK ISK"),
    ("Fr.", "CHF"),
    ("SFr.", "CHF"),
    ("RM", "MYR"),
    ("Rp", "IDR"),
    ("Rp.", "IDR"),
    ("lei", "RON MDL"),
    ("Lei", "RON MDL"),
    ("лв", "BGN"),
    ("лв.", "BGN"),
    ("₫", "VND"),
    ("đ", "VND"),
    ("฿", "THB"),
    ("₪", "ILS"),
    ("₴", "UAH"),
    ("грн", "UAH"),
    ("грн.", "UAH"),
    ("₱", "PHP"),
    ("₦", "NGN"),
    ("₸", "KZT"),
    ("₾", "GEL"),
    ("₼", "AZN"),
    ("₲", "PYG"),
    ("₡", "CRC"),
    ("₵", "GHS"),
];

/// Currencies whose amounts are written without decimals.
const WHOLE: &[&str] = &[
    "JPY", "KRW", "HUF", "VND", "ISK", "CLP", "IDR", "PYG", "UGX", "XAF", "XOF", "XPF", "RWF",
    "KMF", "GNF", "BIF", "DJF", "VUV",
];

/// What stands before a sign and counts: thousands, millions and so on.
const TIMES: &[char] = &['T', 'k', 'K', 'M', 'm', 'B', 'G'];

/// Codes and spellings with the currencies they may mean.
static KNOWN: LazyLock<HashMap<&str, Vec<&str>>> = LazyLock::new(|| {
    let codes = CODES.split_whitespace().map(|c| (c, vec![c]));
    let spelled = SPELLINGS.iter().map(|s| (s.0, s.1.split(' ').collect()));
    codes.chain(spelled).collect()
});

/// The currency that a word beside a number names, if it names one: as it is
/// to be written, and which ones it may be.
fn named_by(word: &str) -> Option<(String, Vec<String>)> {
    let known = |w: &str| {
        let all = KNOWN.get(w)?;
        Some((w.to_owned(), all.iter().map(|c| (*c).to_owned()).collect()))
    };
    if let Some(found) = known(word) {
        return Some(found);
    }
    let Some(at) = word.find(is_sign) else {
        // "TEUR" are thousands of euros.
        let code = word.strip_prefix(TIMES)?;
        let is_code = code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase());
        return known(code).filter(|_| is_code && !DOUBTFUL.contains(&code));
    };
    let letters = &word[..at];
    // Dollars tell by letters in front whose they are: "BZ$". The T of "T€"
    // says thousands.
    if word[at..].starts_with('$')
        && (1..=3).contains(&letters.len())
        && letters.bytes().all(|b| b.is_ascii_uppercase())
        && !(letters.len() == 1 && letters.starts_with(TIMES))
    {
        let own = format!("{letters}$");
        if let Some(found) = known(&own) {
            return Some(found);
        }
        // That of "CLP$" is CLP, that of "BZ$" BZD.
        let code = [letters.to_owned(), format!("{letters}D")]
            .into_iter()
            .find(|c| c.len() == 3 && KNOWN.contains_key(c.as_str()));
        return Some((own.clone(), vec![code.unwrap_or(own)]));
    }
    let sign: String = word[at..].chars().take(1).collect();
    known(&sign).or_else(|| Some((sign.clone(), vec![sign])))
}

/// The parts of a format code: for amounts above zero, below, and so on.
fn sections(code: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut from = 0;
    let mut quoted = false;
    let mut chars = code.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            '\\' if !quoted => {
                chars.next();
            }
            ';' if !quoted => {
                out.push(&code[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push(&code[from..]);
    out
}

/// The currencies a format code shows: one, unless its parts differ.
fn in_code(code: &str) -> Vec<Money> {
    let mut out: Vec<Money> = Vec::new();
    // Excel allows 255 characters and four parts.
    if code.len() > 2000 {
        return out;
    }
    for m in sections(code).into_iter().take(4).filter_map(in_section) {
        if !out.iter().any(|o| o.may_be == m.may_be) {
            out.push(m);
        }
    }
    out
}

fn in_section(code: &str) -> Option<Money> {
    // What is shown before the number and behind it, and whether the number
    // has decimals.
    let mut texts = [String::new(), String::new()];
    let mut side = 0;
    let mut decimals = false;
    let mut point = false;
    let mut grouped = false;
    // The signs said outright, which are no mere text.
    let mut outright = [String::new(), String::new()];
    let mut chars = code.chars();
    while let Some(c) = chars.next() {
        let next = chars.clone().next();
        match c {
            '0' | '#' | '?' => {
                decimals |= point && c != '#';
                side = 1;
            }
            // Else it is that of "kr.".
            '.' if matches!(next, Some('0' | '#' | '?')) => {
                point = true;
            }
            ',' if side == 1 => grouped |= matches!(next, Some('0' | '#' | '?')),
            'G' | 'g'
                if (chars.as_str().get(..6)).is_some_and(|r| r.eq_ignore_ascii_case("eneral")) =>
            {
                chars.nth(5);
                side = 1;
            }
            '"' => texts[side].extend(chars.by_ref().take_while(|c| *c != '"')),
            '\\' => texts[side].extend(chars.next()),
            // Room as wide as a sign, or filled with one.
            '_' | '*' => {
                chars.next();
            }
            '[' => {
                let inside: String = chars.by_ref().take_while(|c| *c != ']').collect();
                if let Some(said) = inside.strip_prefix('$') {
                    let sign = said.split('-').next().unwrap_or("");
                    outright[side] = sign.trim().to_owned();
                    texts[side].push_str(sign);
                }
            }
            c => texts[side].push(c),
        }
    }
    if side == 0 {
        return None;
    }
    let parts = |c: char| c.is_whitespace() || "/()-+:,=<>→↔".contains(c);
    let mut found: Option<(String, Vec<String>, usize)> = None;
    for (side, text) in texts.iter().enumerate() {
        for word in text.split(parts) {
            // Two signs in a word make a rate too.
            let mut signs = word.chars().filter(|c| is_sign(*c));
            if let Some(first) = signs.next()
                && signs.any(|c| c != first)
            {
                return None;
            }
            // Such a word counts if it stands alone beside what looks like an
            // amount.
            let amount = grouped && (decimals || side == 0 && word == "R");
            let sure = outright[side] == word || amount && text.trim() == word;
            let named = named_by(word).filter(|_| sure || !DOUBTFUL.contains(&word));
            let Some((sign, may_be)) = named else {
                continue;
            };
            match &mut found {
                // Two of them make a rate, such as USD/EUR, and no amount.
                Some(f) => {
                    f.1.retain(|c| may_be.contains(c));
                    if f.1.is_empty() {
                        return None;
                    }
                }
                None => found = Some((sign, may_be, side)),
            }
        }
    }
    let (sign, may_be, side) = found?;
    let behind = texts[0].rsplit(sign.as_str()).next().unwrap_or("");
    Some(Money {
        after: side == 1,
        space: side == 0 && behind.contains([' ', '\u{a0}', '\u{202f}']),
        sign,
        may_be,
        decimals,
    })
}

impl Work<'_, '_> {
    /// The currency that the formats of the cells and columns use.
    pub(super) fn currency_used(&mut self, book: &mut StyleBook) -> Result<Used, String> {
        let mut looks: HashMap<u32, u64> = HashMap::new();
        for sheet in self.sheets.iter().flatten() {
            for style in sheet.cells.iter().filter_map(|c| c.style) {
                *looks.entry(style).or_default() += 1;
            }
            let columns = column_looks(sheet);
            // A column without cells counts, but less than any cell.
            for style in columns.into_iter().flatten() {
                looks.entry(style).or_default();
            }
        }
        // By the number of the format, so that the result is always the same.
        let mut codes: BTreeMap<u32, u64> = BTreeMap::new();
        for (look, n) in looks {
            if let Some(id) = book.format_of(&mut self.book, look)? {
                *codes.entry(id).or_default() += n;
            }
        }
        let mut readers = false;
        let mut found: Vec<(Money, u64)> = Vec::new();
        for (id, n) in codes {
            match book.code_of(&mut self.book, id)? {
                Some(code) => found.extend(in_code(&code).into_iter().map(|m| (m, n))),
                // Excel has these built in, with the currency of the system.
                None => readers |= matches!(id, 5..=8 | 42 | 44),
            }
        }
        // It is one currency if there is one that all of them may be.
        let mut shared = found.first().map_or(Vec::new(), |m| m.0.may_be.clone());
        let mut several: Vec<&Money> = Vec::new();
        for (m, _) in &found {
            shared.retain(|c| m.may_be.contains(c));
            if several.len() <= SHOWN && several.iter().all(|s| s.may_be != m.may_be) {
                several.push(m);
            }
        }
        let decimals = found.iter().any(|m| m.0.decimals);
        let mut most: Option<&(Money, u64)> = None;
        for m in &found {
            if most.is_none_or(|b| m.1 > b.1) {
                most = Some(m);
            }
        }
        Ok(match (most, shared.first(), readers) {
            (None, _, false) => Used::None,
            (None, _, true) => Used::Readers,
            (Some((m, _)), Some(is), false) => {
                let mut m = m.clone();
                // Whole amounts may only be a choice of these cells; some
                // currencies have nothing smaller.
                m.decimals = decimals || !WHOLE.contains(&is.as_str());
                Used::One(m)
            }
            _ => Used::Several(several.iter().map(|m| m.sign.clone()).collect()),
        })
    }

    /// Reads the currency for a change that names none, or says why it cannot
    /// be told.
    pub(super) fn find_currency(
        &mut self,
        book: &mut StyleBook,
    ) -> Result<Result<Money, Problem>, String> {
        let why = match self.currency_used(book)? {
            Used::One(m) => return Ok(Ok(m)),
            Used::None => "the cells of the workbook show none that Heseb knows".to_owned(),
            Used::Readers => {
                "the workbook shows amounts in the currency of whoever opens it".to_owned()
            }
            Used::Several(all) => {
                let shown: Vec<&str> = all.iter().take(SHOWN).map(String::as_str).collect();
                let more = if all.len() > SHOWN { " and others" } else { "" };
                let others = match shown.len() {
                    1 => " and that of whoever opens it",
                    _ => more,
                };
                format!("the workbook uses several: {}{others}", shown.join(", "))
            }
        };
        let sign = self.fmt.currency.clone();
        Ok(Err(Problem {
            path: String::new(),
            message: format!(
                "the change asks for the format \"currency\" or \"accounting\" and does not say which currency; {why}, so {sign} was taken"
            ),
            hint: Some("name it beside \"cells\", such as \"currency\": \"EUR\"".into()),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::in_code;

    #[test]
    fn currencies_are_read_from_format_codes() {
        for (code, want) in [
            ("#,##0.00 \"€\"", "€ after"),
            ("#,##0.00\\ \"€\"", "€ after"),
            ("#,##0.00 [$€-407]", "€ after"),
            ("[$€-2] #,##0", "€ before space"),
            ("[$$-409]#,##0.00;[Red]-[$$-409]#,##0.00", "$ before"),
            ("$#,##0.00_);[Red]($#,##0.00)", "$ before"),
            (
                "_-* #,##0.00 \"€\"_-;-* #,##0.00 \"€\"_-;_-* \"-\"?? \"€\"_-;_-@_-",
                "€ after",
            ),
            ("_(\"$\"* #,##0.00_);_(\"$\"* (#,##0.00)", "$ before"),
            ("\"CHF\" #,##0.00", "CHF before space"),
            ("\"CHF \"#,##0.00", "CHF before space"),
            ("#,##0,\" T€\"", "€ after"),
            ("#,##0.00\" €/m²\"", "€ after"),
            ("\"CA$\"#,##0.00", "CA$ before"),
            ("#,##0.00 \"kr\"", "kr after"),
            ("[$R-1C09]#,##0.00", "R before"),
            ("#,##0 \"Stück\"", ""),
            ("[$-407]d. mmmm yyyy", ""),
            ("0.0%", ""),
            ("General", ""),
            ("0.0 \"R\"", ""),
            ("#,##0.00\\ \"kr.\"", "kr. after"),
            ("kr. #,##0", "kr. before space"),
            ("#,##0.00 kr.", "kr. after"),
            ("General\\ \"€\"", "€ after"),
            ("#,##0.00 \"руб.\"", "руб. after"),
            ("\"RM\"0.00", "RM before"),
            ("0.00 \"EURO\"", "EURO after"),
            ("\"R\"#,##0.00", "R before"),
            ("\"R\"#,##0", "R before"),
            ("#,##0.00 \"R\"", "R after"),
            ("\"R\"000", ""),
            ("\"R = \"0.00", ""),
            ("\"R = \"#,##0.00", ""),
            ("\"R \"0.000", ""),
            ("\"TOP \"0", ""),
            ("0 \"ALL\"", ""),
            ("\"ALL: \"#,##0.00", ""),
            ("#,##0.00 \"PEN\"", "PEN after"),
            ("0 [$PEN]", "PEN after"),
            ("#,##0 \"TEUR\"", "EUR after"),
            ("#,##0.0 \"MCHF\"", "CHF after"),
            ("0 \"STOP\"", ""),
            ("0 \"TTOP\"", ""),
            ("0.00 \"€→$\"", ""),
            ("0.00 \"€=$\"", ""),
            ("0.00 \"$€\"", ""),
            ("0.0000 \"EURUSD\"", ""),
            ("0 \"CLP$\"", "CLP$ after"),
            ("\"BZ$\"0.00", "BZ$ before"),
            ("0.00 \"T$\"", "$ after"),
            ("0.00 \"$CA\"", "$CA after"),
            ("[$AFN] 0", "AFN before space"),
            ("\"a;b\" 0.00 \"€\"", "€ after"),
            ("0 [$kg-407]", ""),
            ("0 [$<b>&]", ""),
            ("0.0000 \"USD/EUR\"", ""),
            ("0.00 \"$/€\"", ""),
            ("\"€\" 0.00 \"EUR\"", "€ before space"),
            ("0 \"€\";0 \"$\"", "€ after, $ after"),
            ("[$", ""),
            ("\"", ""),
            ("\\", ""),
            ("", ""),
        ] {
            let got = in_code(code).into_iter().map(|m| {
                let side = if m.after { "after" } else { "before" };
                let space = if m.space { " space" } else { "" };
                format!("{} {side}{space}", m.sign)
            });
            let got = got.collect::<Vec<_>>().join(", ");
            assert_eq!(got, want, "{code}");
        }
    }
}
