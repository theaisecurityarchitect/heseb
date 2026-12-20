//! The values a formula works with, and how one kind turns into another.

use std::borrow::Cow;
use std::cell::Cell;
use std::cmp::Ordering;
use std::sync::Arc;

use super::ast::{ErrKind, Expr};
use super::order::Asked;
use super::written::{self, Written};
use crate::addr::Range;

/// Cells on one sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AreaRef {
    /// The index of the sheet.
    pub sheet: u32,
    /// The cells.
    pub range: Range,
}

/// A grid of values, by rows.
#[derive(Debug, Clone, PartialEq)]
pub struct Array {
    /// The number of rows; at least 1.
    pub rows: usize,
    /// The number of columns; at least 1.
    pub cols: usize,
    /// The values, row after row. Never an array or a reference.
    pub data: Vec<Value>,
    /// How many more rows follow that are the same as the last one. What
    /// comes of a whole column is like this: nearly all of its million rows
    /// are the same. Who reads `rows` and `data` alone must not be given
    /// such an array; `Cx::array` gives one without.
    pub more: usize,
}

impl Array {
    /// An array of these values.
    pub const fn new(rows: usize, cols: usize, data: Vec<Value>) -> Self {
        Self {
            rows,
            cols,
            data,
            more: 0,
        }
    }

    /// The number of all rows.
    pub const fn height(&self) -> usize {
        self.rows + self.more
    }

    /// Whether it holds more than one value.
    pub const fn several(&self) -> bool {
        self.data.len() > 1 || self.more > 0
    }

    /// The values that all further rows hold too.
    pub fn last_row(&self) -> &[Value] {
        &self.data[self.data.len() - self.cols..]
    }

    /// The value at a row of all and a column.
    pub fn far(&self, r: usize, c: usize) -> &Value {
        self.get(r.min(self.rows - 1), c)
    }

    /// Some of all rows and some of the columns.
    pub fn part(&self, rows: std::ops::Range<usize>, cols: std::ops::Range<usize>) -> Self {
        // Of the rows that are the same one is enough.
        let written = rows.end.min(self.rows.max(rows.start + 1));
        let mut data = Vec::with_capacity((written - rows.start) * cols.len());
        for r in rows.start..written {
            data.extend(cols.clone().map(|c| self.far(r, c).clone()));
        }
        Self {
            rows: written - rows.start,
            cols: cols.len(),
            data,
            more: rows.end - written,
        }
    }

    /// The same with `rows` rows written out, at most all.
    pub fn stretched(&self, rows: usize) -> Self {
        let mut out = self.clone();
        let add = rows.saturating_sub(self.rows).min(self.more);
        out.data.reserve(add * self.cols);
        for _ in 0..add {
            out.data.extend_from_slice(self.last_row());
        }
        out.rows += add;
        out.more -= add;
        out
    }

    /// An array of one value repeated.
    pub fn filled(rows: usize, cols: usize, v: Value) -> Self {
        Self {
            rows,
            cols,
            data: vec![v; rows * cols],
            more: 0,
        }
    }

    /// An array of one column.
    pub fn column(data: Vec<Value>) -> Self {
        Self {
            rows: data.len(),
            cols: 1,
            data,
            more: 0,
        }
    }

    /// An array of one row.
    pub fn row(data: Vec<Value>) -> Self {
        Self {
            rows: 1,
            cols: data.len(),
            data,
            more: 0,
        }
    }

    /// The value at a row and a column.
    pub fn get(&self, r: usize, c: usize) -> &Value {
        &self.data[r * self.cols + c]
    }

    /// The value at a place, where an array of one row, one column or one
    /// value stands for every place along the missing direction.
    pub fn get_broadcast(&self, r: usize, c: usize) -> Value {
        let rr = if self.height() == 1 {
            0
        } else if r < self.height() {
            r.min(self.rows - 1)
        } else {
            r
        };
        let cc = if self.cols == 1 { 0 } else { c };
        if rr < self.rows && cc < self.cols {
            self.get(rr, cc).clone()
        } else {
            Value::Err(ErrKind::NA)
        }
    }

    /// The array as a value. One with a single place stays an array, as in
    /// Excel: `TYPE(TAKE(x,1))` is 64, and `BYROW` takes no such result.
    pub fn into_value(self) -> Value {
        Value::Array(Arc::new(self))
    }

    /// The only value of an array that has one place only, or else the array.
    pub fn or_single(mut self) -> Value {
        if self.several() {
            self.into_value()
        } else {
            self.data.pop().unwrap_or(Value::Empty)
        }
    }
}

/// A function made with `LAMBDA`.
#[derive(Debug, Clone, PartialEq)]
pub struct Lambda {
    /// The names of the parameters, and whether each may be left out.
    pub params: Vec<(String, bool)>,
    /// What it calculates.
    pub body: Arc<Expr>,
    /// The names that were bound where it was made.
    pub scope: Vec<(String, Value)>,
    /// How deep functions lie in each other in what these names hold.
    pub depth: u32,
}

/// The most values an array has that holds functions, too.
pub const MAX_FUNCTIONS: usize = 1000;

impl Value {
    /// How deep functions lie in each other here.
    pub fn depth(&self) -> u32 {
        match self {
            Self::Lambda(l) => l.depth,
            // Larger ones hold none.
            Self::Array(a) if a.data.len() <= MAX_FUNCTIONS => a
                .data
                .iter()
                .map(|v| if let Self::Lambda(l) = v { l.depth } else { 0 })
                .max()
                .unwrap_or(0),
            _ => 0,
        }
    }
}

/// A grid of references, as `OFFSET` gives for several distances. Where values
/// are asked for there are none, but a few functions go through them.
#[derive(Debug, Clone, PartialEq)]
pub struct Places {
    /// The number of rows; at least 1.
    pub rows: usize,
    /// The number of columns; at least 1.
    pub cols: usize,
    /// References or errors, row after row.
    pub data: Vec<Value>,
}

impl Places {
    /// What stands there where values are asked for.
    pub fn values(&self) -> Array {
        let data = self.data.iter().map(|v| match v {
            Value::Err(e) => Value::Err(*e),
            _ => Value::Err(ErrKind::Value),
        });
        Array::new(self.rows, self.cols, data.collect())
    }
}

/// A value in a calculation.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// An empty cell.
    Empty,
    /// A number; dates and times are numbers too.
    Num(f64),
    /// A text.
    Text(Arc<str>),
    /// `TRUE` or `FALSE`.
    Bool(bool),
    /// An error.
    Err(ErrKind),
    /// A grid of values.
    Array(Arc<Array>),
    /// A reference to cells on one sheet.
    Ref(AreaRef),
    /// A reference to several areas.
    Refs(Arc<Vec<AreaRef>>),
    /// References beside and below each other.
    Places(Arc<Places>),
    /// A function made with `LAMBDA`.
    Lambda(Arc<Lambda>),
}

impl Value {
    /// A text value.
    pub fn text(s: impl AsRef<str>) -> Self {
        Self::Text(Arc::from(s.as_ref()))
    }

    /// Whether this is an error.
    pub const fn is_err(&self) -> bool {
        matches!(self, Self::Err(_))
    }

    /// The order of kinds when values of different kinds are compared:
    /// numbers, then texts, then booleans.
    const fn rank(&self) -> u8 {
        match self {
            Self::Empty | Self::Num(_) => 0,
            Self::Text(_) => 1,
            Self::Bool(_) => 2,
            _ => 3,
        }
    }
}

impl From<f64> for Value {
    fn from(n: f64) -> Self {
        Self::Num(n)
    }
}

impl From<bool> for Value {
    fn from(b: bool) -> Self {
        Self::Bool(b)
    }
}

impl From<ErrKind> for Value {
    fn from(e: ErrKind) -> Self {
        Self::Err(e)
    }
}

impl From<String> for Value {
    fn from(s: String) -> Self {
        Self::Text(Arc::from(s))
    }
}

/// Whether two numbers are equal as Excel sees them: rounded to fifteen
/// digits.
pub fn num_eq(a: f64, b: f64) -> bool {
    a == b
        || ((a - b).abs() <= a.abs().max(b.abs()) * 1.1e-14
            && format!("{a:.14e}") == format!("{b:.14e}"))
}

/// Orders two numbers as Excel does.
pub fn num_cmp(a: f64, b: f64) -> Ordering {
    if num_eq(a, b) {
        Ordering::Equal
    } else {
        // What is no number has its place, too, or sorting would fail.
        a.partial_cmp(&b).unwrap_or_else(|| a.total_cmp(&b))
    }
}

/// The plain letters a letter with an accent is sorted with.
pub fn plain_letters(c: char) -> &'static str {
    // Most characters are none of these.
    if !matches!(c, 'ß'..='ё' | 'Ḁ'..='ỿ') {
        return "";
    }
    match c {
        'à'..='å'
        | 'ā'
        | 'ă'
        | 'ą'
        | 'ǎ'
        | 'ǟ'
        | 'ǡ'
        | 'ǻ'
        | 'ȁ'
        | 'ȃ'
        | 'ȧ'
        | 'ḁ'
        | 'ạ'
        | 'ả'
        | 'ấ'
        | 'ầ'
        | 'ẩ'
        | 'ẫ'
        | 'ậ'
        | 'ắ'
        | 'ằ'
        | 'ẳ'
        | 'ẵ'
        | 'ặ' => "a",
        'æ' | 'ǣ' | 'ǽ' => "ae",
        'ƀ' | 'ḃ' | 'ḅ' | 'ḇ' => "b",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' | 'ḉ' => "c",
        'ð' | 'ď' | 'đ' | 'ḋ' | 'ḍ' | 'ḏ' | 'ḑ' | 'ḓ' => "d",
        'ǆ' | 'ǳ' => "dz",
        'è'..='ë'
        | 'ē'
        | 'ĕ'
        | 'ė'
        | 'ę'
        | 'ě'
        | 'ȅ'
        | 'ȇ'
        | 'ȩ'
        | 'ḕ'
        | 'ḗ'
        | 'ḙ'
        | 'ḛ'
        | 'ḝ'
        | 'ẹ'
        | 'ẻ'
        | 'ẽ'
        | 'ế'
        | 'ề'
        | 'ể'
        | 'ễ'
        | 'ệ' => "e",
        'ḟ' => "f",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' | 'ǧ' | 'ǵ' | 'ḡ' => "g",
        'ĥ' | 'ħ' | 'ȟ' | 'ḣ' | 'ḥ' | 'ḧ' | 'ḩ' | 'ḫ' | 'ẖ' => "h",
        'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' | 'ǐ' | 'ȉ' | 'ȋ' | 'ḭ' | 'ḯ' | 'ỉ' | 'ị' => {
            "i"
        }
        'ĳ' => "ij",
        'ĵ' | 'ǰ' => "j",
        'ķ' | 'ǩ' | 'ḱ' | 'ḳ' | 'ḵ' => "k",
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' | 'ḷ' | 'ḹ' | 'ḻ' | 'ḽ' => "l",
        'ǉ' => "lj",
        'ḿ' | 'ṁ' | 'ṃ' => "m",
        'ñ' | 'ń' | 'ņ' | 'ň' | 'ŉ' | 'ǹ' | 'ṅ' | 'ṇ' | 'ṉ' | 'ṋ' => "n",
        'ǌ' => "nj",
        'ò'..='ö'
        | 'ø'
        | 'ō'
        | 'ŏ'
        | 'ő'
        | 'ơ'
        | 'ǒ'
        | 'ǫ'
        | 'ǭ'
        | 'ǿ'
        | 'ȍ'
        | 'ȏ'
        | 'ȫ'
        | 'ȭ'
        | 'ȯ'
        | 'ȱ'
        | 'ṍ'
        | 'ṏ'
        | 'ṑ'
        | 'ṓ'
        | 'ọ'
        | 'ỏ'
        | 'ố'
        | 'ồ'
        | 'ổ'
        | 'ỗ'
        | 'ộ'
        | 'ớ'
        | 'ờ'
        | 'ở'
        | 'ỡ'
        | 'ợ' => "o",
        'œ' => "oe",
        'ṕ' | 'ṗ' => "p",
        'ŕ' | 'ŗ' | 'ř' | 'ȑ' | 'ȓ' | 'ṙ' | 'ṛ' | 'ṝ' | 'ṟ' => "r",
        'ś' | 'ŝ' | 'ş' | 'š' | 'ș' | 'ṡ' | 'ṣ' | 'ṥ' | 'ṧ' | 'ṩ' => "s",
        'ß' => "ss",
        'ţ' | 'ť' | 'ŧ' | 'ț' | 'ṫ' | 'ṭ' | 'ṯ' | 'ṱ' | 'ẗ' => "t",
        'þ' => "th",
        'ù'..='ü'
        | 'ũ'
        | 'ū'
        | 'ŭ'
        | 'ů'
        | 'ű'
        | 'ų'
        | 'ư'
        | 'ǔ'
        | 'ǖ'
        | 'ǘ'
        | 'ǚ'
        | 'ǜ'
        | 'ȕ'
        | 'ȗ'
        | 'ṳ'
        | 'ṵ'
        | 'ṷ'
        | 'ṹ'
        | 'ṻ'
        | 'ụ'
        | 'ủ'
        | 'ứ'
        | 'ừ'
        | 'ử'
        | 'ữ'
        | 'ự' => "u",
        'ṽ' | 'ṿ' => "v",
        'ŵ' | 'ẁ' | 'ẃ' | 'ẅ' | 'ẇ' | 'ẉ' | 'ẘ' => "w",
        'ẋ' | 'ẍ' => "x",
        'ý' | 'ÿ' | 'ŷ' | 'ȳ' | 'ẏ' | 'ẙ' | 'ỳ' | 'ỵ' | 'ỷ' | 'ỹ' => "y",
        'ź' | 'ż' | 'ž' | 'ẑ' | 'ẓ' | 'ẕ' => "z",
        'ё' => "е",
        'ά' => "α",
        'έ' => "ε",
        'ή' => "η",
        'ί' | 'ϊ' | 'ΐ' => "ι",
        'ό' => "ο",
        'ύ' | 'ϋ' | 'ΰ' => "υ",
        'ώ' => "ω",
        _ => "",
    }
}

/// Hyphens and apostrophes, which a dictionary passes over.
const fn passed_over(c: char) -> bool {
    matches!(c, '-' | '\'')
}

/// What a text is sorted by first: signs before digits before letters,
/// letters without their accents, also where the accent is a character of
/// its own.
/// `seen` counts the characters looked at.
fn sort_keys<'a>(s: &'a str, seen: &'a Cell<usize>) -> impl Iterator<Item = (u8, u32)> + 'a {
    let skip = |c: &char| !passed_over(*c) && !matches!(c, '\u{300}'..='\u{36f}');
    let counted = s.chars().inspect(|_| seen.set(seen.get() + 1));
    let lower = counted.flat_map(char::to_lowercase).filter(skip);
    lower.flat_map(|c| {
        let plain = plain_letters(c);
        let own = plain.is_empty().then_some(c);
        plain.chars().chain(own).map(|c| {
            let class = if c.is_alphabetic() {
                2
            } else {
                u8::from(c.is_numeric())
            };
            // Signs stand as Microsoft describes it.
            let place = match class {
                0 => super::order::described(c).unwrap_or(u32::from(c) + 1000),
                _ => u32::from(c),
            };
            (class, place)
        })
    })
}

/// Orders two texts without regard to case, as a dictionary does: "Ä" stands
/// beside "A", and "co-op" right after "coop". Texts that differ in anything
/// but case are never equal.
pub fn text_cmp(a: &str, b: &str) -> Ordering {
    text_cmp_counted(a, b).0
}

/// Whether two names are the same: of sheets, tables, columns and whatever
/// else has one. Upper and lower case are, in every alphabet.
pub fn same_name(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() {
        return a.eq_ignore_ascii_case(b);
    }
    lower_cmp(a, b) == Ordering::Equal
}

/// How many bytes two texts begin with that are the same, in whole
/// characters.
pub fn same_start(a: &str, b: &str) -> usize {
    const RUN: usize = 32;
    let (x, y) = (a.as_bytes(), b.as_bytes());
    let most = x.len().min(y.len());
    let mut same = 0;
    while same + RUN <= most && x[same..same + RUN] == y[same..same + RUN] {
        same += RUN;
    }
    while same < most && x[same] == y[same] {
        same += 1;
    }
    while !a.is_char_boundary(same) {
        same -= 1;
    }
    same
}

/// The same, with the steps it counts as because of long texts: for what was
/// looked at, not for how long they are.
pub fn text_cmp_counted(a: &str, b: &str) -> (Ordering, u64) {
    // What both begin with decides nothing, and bytes are compared fast.
    let start = same_start(a, b);
    let begin = start as u64 / 32;
    let (a, b) = (&a[start..], &b[start..]);
    if a == b {
        return (Ordering::Equal, begin);
    }
    let seen = Cell::new(0usize);
    let order = sort_keys(a, &seen).cmp(sort_keys(b, &seen));
    let order = order.then_with(|| {
        seen.set(seen.get() + (a.len() + b.len()) * 2);
        let over = |s: &str| s.chars().filter(|c| passed_over(*c)).count();
        over(a).cmp(&over(b)).then_with(|| lower_cmp(a, b))
    });
    (order, begin + long(seen.get()) / 4)
}

/// The bytes of a text beyond the first few, which the step for the value
/// itself pays for.
pub const fn long(bytes: usize) -> u64 {
    bytes.saturating_sub(64) as u64
}

/// The same for any value; only texts are long.
pub fn length(v: &Value) -> u64 {
    match v {
        Value::Text(t) => long(t.len()),
        _ => 0,
    }
}

/// The steps that sorting values counts as, beside those for their number.
pub fn sort_cost<'a>(values: impl Iterator<Item = &'a Value>) -> u64 {
    let (mut n, mut all) = (1u64, 0u64);
    for v in values {
        n += 1;
        all += length(v) / 4;
    }
    all.saturating_mul(u64::from(n.ilog2()) + 2)
}

fn lower_cmp(a: &str, b: &str) -> Ordering {
    let mut x = a.chars().flat_map(char::to_lowercase);
    let mut y = b.chars().flat_map(char::to_lowercase);
    loop {
        match (x.next(), y.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(p), Some(q)) => match p.cmp(&q) {
                Ordering::Equal => {}
                o => return o,
            },
        }
    }
}

/// Orders two single values the way the comparison operators and sorting do.
/// An empty cell counts as zero, or as an empty text next to a text.
pub fn compare(a: &Value, b: &Value) -> Ordering {
    compare_counted(a, b).0
}

/// The same, with the steps it counts as because of long texts. Where Excel
/// may see it in another way that is noted.
pub fn compare_for(a: &Value, b: &Value, asked: Asked) -> (Ordering, u64) {
    let (order, cost) = compare_counted(a, b);
    (order, cost + super::order::check(a, b, order, asked))
}

/// The same, with the steps it counts as because of long texts.
pub fn compare_counted(a: &Value, b: &Value) -> (Ordering, u64) {
    let order = match (a, b) {
        (Value::Empty, Value::Empty) => Ordering::Equal,
        (Value::Empty, Value::Text(t)) => return text_cmp_counted("", t),
        (Value::Text(t), Value::Empty) => return text_cmp_counted(t, ""),
        (Value::Empty, Value::Bool(b)) => false.cmp(b),
        (Value::Bool(b), Value::Empty) => b.cmp(&false),
        (Value::Empty, Value::Num(n)) => num_cmp(0.0, *n),
        (Value::Num(n), Value::Empty) => num_cmp(*n, 0.0),
        (Value::Num(x), Value::Num(y)) => num_cmp(*x, *y),
        (Value::Text(x), Value::Text(y)) => return text_cmp_counted(x, y),
        (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
        _ => a.rank().cmp(&b.rank()),
    };
    (order, 0)
}

/// A number as text when no format is given: up to fifteen digits, and an
/// exponent where it would be longer than 20 characters without one.
pub fn general(n: f64) -> String {
    general_within(n, 20)
}

/// The same for another length.
pub fn general_within(n: f64, most: i32) -> String {
    if n == 0.0 {
        return "0".into();
    }
    if !n.is_finite() {
        return "#NUM!".into();
    }
    // Fifteen significant digits, as a mantissa and an exponent.
    let sci = format!("{n:.14e}");
    let (mant, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let neg = mant.starts_with('-');
    let digits: String = mant.chars().filter(char::is_ascii_digit).collect();
    let digits = digits.trim_end_matches('0');
    let digits = if digits.is_empty() { "0" } else { digits };
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    // Before the point, or behind it with the zeros in front.
    let long = if exp >= 0 {
        exp + 1
    } else {
        1 - exp + digits.len() as i32
    };
    if long > most {
        out.push_str(&digits[..1]);
        if digits.len() > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('E');
        out.push(if exp < 0 { '-' } else { '+' });
        out.push_str(&format!("{:02}", exp.abs()));
    } else if exp < 0 {
        out.push_str("0.");
        for _ in 0..(-exp - 1) {
            out.push('0');
        }
        out.push_str(digits);
    } else {
        let int_len = exp as usize + 1;
        if digits.len() <= int_len {
            out.push_str(digits);
            for _ in digits.len()..int_len {
                out.push('0');
            }
        } else {
            out.push_str(&digits[..int_len]);
            out.push('.');
            out.push_str(&digits[int_len..]);
        }
    }
    out
}

/// What a number may lack to the next whole one and still be taken for it by
/// many functions: that is what is left of calculating with fractions.
const NEARLY: f64 = 1.0 / 4_194_304.0;

/// The whole number at or below a number, or the next one if hardly anything
/// lacks.
pub fn whole(x: f64) -> f64 {
    (x + NEARLY).floor()
}

/// The same towards zero.
pub fn cut(x: f64) -> f64 {
    whole(x.abs()).copysign(x)
}

/// A number as it is written, with the digits behind the fifteenth as zeros.
/// So Excel reads numbers in formulas and texts; it does not round them.
pub fn fifteen(text: &str) -> Cow<'_, str> {
    if text.len() < 16 {
        return text.into();
    }
    let mut seen = 0;
    let mut exp = false;
    text.chars()
        .map(|c| {
            exp |= matches!(c, 'e' | 'E');
            if exp || !c.is_ascii_digit() || seen == 0 && c == '0' {
                return c;
            }
            seen += 1;
            if seen > 15 { '0' } else { c }
        })
        .collect::<String>()
        .into()
}

/// Reads a text as a number the way a cell entry is read: `1,234.5`, `12%`,
/// `-3`, `1.5E3`, `(5)`, a currency sign, a fraction, a date or a time as in
/// English. Where Excel may read a date that is not read here, that is noted
/// and the formula counts as unknown.
pub fn parse_number(s: &str) -> Option<f64> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    if let Ok(n) = fifteen(t).parse::<f64>() {
        // Rust also reads "inf", "nan" and "infinity".
        if n.is_finite()
            && t.bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+' | b'e' | b'E'))
        {
            return Some(n);
        }
        return None;
    }
    let mut body = t;
    let mut neg = false;
    let mut percent = false;
    if let Some(inner) = body.strip_prefix('(').and_then(|x| x.strip_suffix(')')) {
        neg = true;
        body = inner.trim();
    }
    if let Some(r) = body.strip_prefix('-') {
        neg = !neg;
        body = r.trim_start();
    } else if let Some(r) = body.strip_prefix('+') {
        body = r.trim_start();
    }
    // Which other signs than that of the country Excel takes is not known.
    if (body.contains(['€', '£', '¥']) || body.ends_with('$'))
        && body.bytes().any(|b| b.is_ascii_digit())
    {
        written::note_unsure();
        return None;
    }
    if let Some(r) = body.strip_prefix('$') {
        body = r.trim_start();
    }
    if let Some(r) = body.strip_suffix('%') {
        percent = true;
        body = r.trim_end();
    }
    if body.is_empty() || body.starts_with(['-', '+']) {
        return None;
    }
    let finish = |n: f64| {
        let n = if percent { n / 100.0 } else { n };
        if !n.is_finite() {
            return None;
        }
        Some(if neg { -n } else { n })
    };
    if body.contains(',') {
        // Commas group thousands: every group after the first has three digits.
        let (int, frac) = match body.split_once('.') {
            Some((i, f)) => (i, Some(f)),
            None => (body, None),
        };
        let mut groups = int.split(',');
        let first = groups.next()?;
        if first.is_empty() || first.len() > 3 || !first.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let mut digits = first.to_owned();
        for g in groups {
            if g.len() != 3 || !g.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            digits.push_str(g);
        }
        if let Some(f) = frac {
            if !f.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            digits.push('.');
            digits.push_str(f);
        }
        return finish(fifteen(&digits).parse().ok()?);
    }
    if body
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'-' | b'+'))
        && body
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_digit() || b == b'.')
    {
        if let Ok(n) = fifteen(body).parse::<f64>() {
            return if n.is_finite() { finish(n) } else { None };
        }
    }
    let (said, signed) = match written::fraction(body) {
        Written::No => (written::read(body), false),
        said => (said, true),
    };
    match said {
        Written::Is(n) if signed => finish(n),
        _ if percent || neg => None,
        Written::Is(n) => Some(n),
        Written::No => None,
        Written::Unsure => {
            written::note_unsure();
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_in_the_order_of_a_dictionary() {
        let sorted = [
            "", "!", "1", "a", "Ä", "ạ", "ab", "a-b", "a'-b", "a-z", "b", "coop", "co-op", "z",
        ];
        for (i, a) in sorted.iter().enumerate() {
            for (j, b) in sorted.iter().enumerate() {
                assert_eq!(text_cmp(a, b), i.cmp(&j), "{a} {b}");
            }
        }
        assert_eq!(text_cmp("A\u{308}b", "ac"), Ordering::Less);
        assert_ne!(text_cmp("A\u{308}", "Ä"), Ordering::Equal);
        assert_eq!(text_cmp("ÄB", "äb"), Ordering::Equal);
    }

    #[test]
    fn general_format() {
        for (n, s) in [
            (0.0, "0"),
            (1.0, "1"),
            (-1.5, "-1.5"),
            (0.1 + 0.2, "0.3"),
            (1.0 / 3.0, "0.333333333333333"),
            (2.0 / 3.0, "0.666666666666667"),
            (123_456_789_012_345.0, "123456789012345"),
            (1e15, "1000000000000000"),
            (1_234_567_890_123_456.0, "1234567890123460"),
            (0.000_000_001, "0.000000001"),
            (0.000_000_000_1, "0.0000000001"),
            (1.234e-10, "0.0000000001234"),
            (100.0, "100"),
            (1e19, "10000000000000000000"),
            (1e20, "1E+20"),
            (1.2345678901234e-10, "1.2345678901234E-10"),
            (1e21, "1E+21"),
            (-0.5, "-0.5"),
        ] {
            assert_eq!(general(n), s);
        }
    }

    #[test]
    fn numbers_from_text() {
        assert_eq!(parse_number("12"), Some(12.0));
        assert_eq!(parse_number(" 1,234.5 "), Some(1234.5));
        assert_eq!(parse_number("12%"), Some(0.12));
        assert_eq!(parse_number("-3"), Some(-3.0));
        assert_eq!(parse_number("(5)"), Some(-5.0));
        assert_eq!(parse_number("$1,000"), Some(1000.0));
        assert_eq!(parse_number("1.5E3"), Some(1500.0));
        assert_eq!(parse_number("2026-12-18"), Some(46_374.0));
        assert_eq!(parse_number("12:00"), Some(0.5));
        assert_eq!(parse_number("inf"), None);
        assert_eq!(parse_number("nan"), None);
        assert_eq!(parse_number("1,23"), None);
        assert_eq!(parse_number("abc"), None);
        assert_eq!(parse_number(""), None);
        assert_eq!(parse_number("--1"), None);
    }

    #[test]
    fn comparing() {
        assert!(num_eq(0.1 + 0.2, 0.3));
        assert_eq!(
            compare(&Value::text("abc"), &Value::text("ABC")),
            Ordering::Equal
        );
        assert_eq!(
            compare(&Value::Num(99.0), &Value::text("1")),
            Ordering::Less
        );
        assert_eq!(
            compare(&Value::text("z"), &Value::Bool(false)),
            Ordering::Less
        );
        assert_eq!(compare(&Value::Empty, &Value::Num(0.0)), Ordering::Equal);
        assert_eq!(compare(&Value::Empty, &Value::text("")), Ordering::Equal);
    }
}
