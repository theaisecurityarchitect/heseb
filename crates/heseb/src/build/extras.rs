//! Rules for input, looks that depend on values, sparklines, printing and
//! protection.

use super::*;
use crate::formula::ast::fmt_number;
use crate::model::{
    Allow, Conditional, ErrorStyle, Message, Orientation, SparkKind, Validation, When,
};

/// A comparison with one or two values, each a number or a formula as
/// stored in the file.
#[derive(Debug, Clone, PartialEq)]
pub enum Compare {
    /// Equal to.
    Equal(String),
    /// Not equal to.
    NotEqual(String),
    /// Greater than.
    Greater(String),
    /// Greater than or equal to.
    GreaterEqual(String),
    /// Less than.
    Less(String),
    /// Less than or equal to.
    LessEqual(String),
    /// From the first to the second.
    Between(String, String),
    /// Outside the first and the second.
    NotBetween(String, String),
}

/// What a validation allows.
#[derive(Debug, Clone, PartialEq)]
pub enum ValidationRule {
    /// Anything; only the messages matter.
    Any,
    /// One of these texts.
    List(Vec<String>),
    /// One of the values of these cells, as a formula.
    ListSource(String),
    /// Whole numbers.
    Whole(Compare),
    /// Numbers.
    Decimal(Compare),
    /// Dates.
    Date(Compare),
    /// Times.
    Time(Compare),
    /// Texts of a length.
    TextLength(Compare),
    /// Whatever makes the formula true.
    Custom(String),
}

/// A checked validation.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanValidation {
    /// The cells.
    pub ranges: Vec<Range>,
    /// What is allowed.
    pub rule: ValidationRule,
    /// Whether empty cells are allowed.
    pub blank: bool,
    /// Whether a list shows its arrow.
    pub dropdown: bool,
    /// The message on selecting: title and text.
    pub prompt: Option<(String, String)>,
    /// The message on a wrong value: title and text.
    pub error: Option<(String, String)>,
    /// How strict the rule is.
    pub error_style: ErrorStyle,
}

/// The rule of a conditional format.
#[derive(Debug, Clone, PartialEq)]
pub enum CondRule {
    /// The value of the cell compared.
    Cell(Compare),
    /// A formula that is true.
    Formula(String),
    /// Empty cells, or those that are not.
    Blank {
        /// Whether the cells that are not empty are meant.
        not: bool,
    },
    /// Error values, or cells without.
    Error {
        /// Whether the cells without errors are meant.
        not: bool,
    },
    /// Values that occur more than once, or only once.
    Duplicate {
        /// Whether the values that occur once are meant.
        unique: bool,
    },
    /// The highest or the lowest values.
    Top {
        /// How many, or what share.
        count: u16,
        /// Whether the count is a share in per cent.
        percent: bool,
        /// Whether the lowest are meant.
        bottom: bool,
    },
    /// Above or below the average.
    Average {
        /// Whether the values above are meant.
        above: bool,
    },
    /// A text that is or is not part of the cell's.
    Text(When, String),
    /// A time relative to today.
    Date(When),
    /// Colours from the lowest to the highest value.
    Scale(Vec<Color>),
    /// Bars.
    Bar {
        /// The colour.
        color: Option<Color>,
        /// The colour of negative bars.
        negative: Option<Color>,
        /// Whether the bars have one colour.
        solid: bool,
        /// Whether only the bars show.
        only: bool,
    },
    /// Icons.
    Icons {
        /// The set of icons.
        set: String,
        /// Whether they run the other way.
        reverse: bool,
        /// Whether only the icons show.
        only: bool,
    },
}

/// A checked conditional format.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanConditional {
    /// The cells.
    pub ranges: Vec<Range>,
    /// The rule.
    pub rule: CondRule,
    /// The look, as an index into [`Plan::styles`]; 0 for none.
    pub style: u32,
}

/// Checked sparklines.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanSparkline {
    /// The cells that show them.
    pub at: Range,
    /// The cells with the values.
    pub data: ChartRange,
    /// Whether each sparkline reads a column of the data.
    pub by_column: bool,
    /// The kind.
    pub kind: SparkKind,
    /// The colour.
    pub color: Option<Color>,
    /// The width of the line.
    pub line_width: Option<f64>,
    /// Which points are marked: all, high, low, first, last, negative.
    pub marks: [bool; 6],
    /// Whether the axis shows.
    pub axis: bool,
    /// Whether the sparklines share one scale.
    pub same_scale: bool,
}

/// How a sheet is printed, checked.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlanPrint {
    /// Whether the paper lies on its side.
    pub landscape: Option<bool>,
    /// The paper as Excel numbers it.
    pub paper: Option<u8>,
    /// The edges in inches: left, right, top, bottom, header, footer.
    pub margins: Option<[f64; 6]>,
    /// The size in per cent.
    pub scale: Option<u16>,
    /// The pages to fit to, across and down.
    pub fit: Option<(u16, u16)>,
    /// The cells printed.
    pub area: Option<Range>,
    /// The rows repeated.
    pub repeat_rows: Option<(u32, u32)>,
    /// The columns repeated.
    pub repeat_columns: Option<(u32, u32)>,
    /// The header, in Excel's codes.
    pub header: Option<String>,
    /// The footer, in Excel's codes.
    pub footer: Option<String>,
    /// Whether grid lines are printed.
    pub gridlines: bool,
    /// Whether headings are printed.
    pub headings: bool,
    /// Centred between left and right, and between top and bottom.
    pub center: (bool, bool),
    /// Rows a new page starts after, counted from 1.
    pub row_breaks: Vec<u32>,
    /// Columns a new page starts after, counted from 1.
    pub column_breaks: Vec<u32>,
    /// The number of the first page.
    pub first_page: Option<u16>,
    /// Whether pages run across first.
    pub across_first: bool,
    /// Whether the print is black and white.
    pub black_and_white: bool,
}

/// The protection of a sheet, checked.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlanProtect {
    /// The password.
    pub password: Option<String>,
    /// What stays allowed.
    pub allow: Vec<String>,
}

/// What may be allowed on a protected sheet.
pub const PROTECT_WORDS: [&str; 15] = [
    "select-locked",
    "select-unlocked",
    "format-cells",
    "format-columns",
    "format-rows",
    "insert-columns",
    "insert-rows",
    "insert-links",
    "delete-columns",
    "delete-rows",
    "sort",
    "filter",
    "pivot",
    "objects",
    "scenarios",
];

/// The sets of icons.
pub const ICON_SETS: [&str; 20] = [
    "3-arrows",
    "3-arrows-gray",
    "3-flags",
    "3-traffic-lights",
    "3-traffic-lights-rim",
    "3-signs",
    "3-symbols-circled",
    "3-symbols",
    "3-stars",
    "3-triangles",
    "4-arrows",
    "4-arrows-gray",
    "4-red-to-black",
    "4-ratings",
    "4-traffic-lights",
    "5-arrows",
    "5-arrows-gray",
    "5-ratings",
    "5-quarters",
    "5-boxes",
];

const PAPERS: [(&str, u8); 9] = [
    ("letter", 1),
    ("tabloid", 3),
    ("legal", 5),
    ("executive", 7),
    ("a3", 8),
    ("a4", 9),
    ("a5", 11),
    ("b4", 12),
    ("b5", 13),
];

/// What kind of value a rule takes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Operand {
    Number,
    Date,
    Time,
    /// A number, a date or a text.
    Free,
}

impl Builder<'_> {
    fn ranges(&mut self, list: &[String], path: &str) -> Option<Vec<Range>> {
        if list.is_empty() || list.len() > 500 {
            self.err(
                &format!("{path}/range"),
                "a rule applies to 1 to 500 ranges",
                None,
            );
            return None;
        }
        let mut out = Vec::new();
        for r in list {
            match Range::parse(r.trim()) {
                Some(r) => out.push(r),
                None => {
                    self.err(
                        &format!("{path}/range"),
                        format!("\"{r}\" is not a cell or a range"),
                        Some("write a range such as \"B2:B20\"".into()),
                    );
                    return None;
                }
            }
        }
        Some(out)
    }

    /// A formula of a rule, checked at the first cell of its range and
    /// printed as the file stores it.
    fn rule_formula(&mut self, src: &str, si: usize, at: CellRef, path: &str) -> Option<String> {
        if utf16_len(src) > 255 {
            self.err(path, "a formula in a rule has up to 255 characters", None);
            return None;
        }
        let expr = self.parse_formula(src, path)?;
        let findings = check(&expr, &self.eng, si as u32, at, None);
        let bad = !findings.is_empty();
        for f in findings {
            self.err(
                path,
                format!(
                    "the formula ={}: {}",
                    ellipsis(&crate::formula::ast::display(&expr), 60),
                    f.message
                ),
                f.hint,
            );
        }
        if bad {
            return None;
        }
        let printer = Printer {
            dialect: Dialect::File,
            this_table: None,
            prefix: &file_prefix,
        };
        Some(printer.print(&expr))
    }

    fn operand(
        &mut self,
        v: &Json,
        kind: Operand,
        si: usize,
        at: CellRef,
        path: &str,
    ) -> Option<String> {
        match v {
            Json::Number(n) => match n.as_f64() {
                Some(f) if f.is_finite() => Some(fmt_number(f)),
                _ => {
                    self.err(path, "the number is too large", None);
                    None
                }
            },
            Json::Bool(b) if kind == Operand::Free => {
                Some(if *b { "TRUE" } else { "FALSE" }.into())
            }
            Json::String(s) if s.trim_start().starts_with('=') => {
                self.rule_formula(s, si, at, path)
            }
            Json::String(s) => {
                let parsed = match kind {
                    Operand::Date | Operand::Free => {
                        let shift = if self.eng.from_1904 {
                            date::FROM_1904
                        } else {
                            0.0
                        };
                        date::parse_iso(s).map(|n| n - shift)
                    }
                    Operand::Time => date::parse_time(s),
                    Operand::Number => None,
                };
                match (parsed, kind) {
                    (Some(n), _) => Some(fmt_number(n)),
                    (None, Operand::Free) => {
                        let text = self.clean(s, path)?;
                        if utf16_len(&text) > 250 {
                            self.err(path, "the text of a rule has up to 250 characters", None);
                            return None;
                        }
                        Some(format!("\"{}\"", text.replace('"', "\"\"")))
                    }
                    (None, Operand::Date) => {
                        self.err(
                            path,
                            format!("\"{s}\" is not a date"),
                            Some(
                                "write a date as \"2026-01-31\", or a formula starting with ="
                                    .into(),
                            ),
                        );
                        None
                    }
                    (None, Operand::Time) => {
                        self.err(
                            path,
                            format!("\"{s}\" is not a time"),
                            Some("write a time as \"14:30\", or a formula starting with =".into()),
                        );
                        None
                    }
                    (None, Operand::Number) => {
                        self.err(
                            path,
                            format!(
                                "expected a number or a formula starting with =, found \"{}\"",
                                ellipsis(s, 30)
                            ),
                            None,
                        );
                        None
                    }
                }
            }
            _ => {
                self.err(
                    path,
                    "expected a number, a text or a formula starting with =",
                    None,
                );
                None
            }
        }
    }

    fn message(&mut self, m: Option<&Message>, path: &str) -> Option<(String, String)> {
        let m = m?;
        if utf16_len(&m.title) > 32 {
            self.err(
                &format!("{path}/title"),
                "the title of a message has up to 32 characters",
                None,
            );
            return None;
        }
        if utf16_len(&m.text) > 255 {
            self.err(path, "the text of a message has up to 255 characters", None);
            return None;
        }
        let title = self.clean(&m.title, path)?;
        let text = self.clean(&m.text, path)?;
        Some((title, text))
    }

    fn validation(&mut self, si: usize, v: &Validation, path: &str) -> Option<PlanValidation> {
        let ranges = self.ranges(&v.range.0, path)?;
        let at = ranges[0].first();
        let kind = match v.allow {
            Allow::Date => Operand::Date,
            Allow::Time => Operand::Time,
            _ => Operand::Number,
        };
        let compares = matches!(
            v.allow,
            Allow::Whole | Allow::Decimal | Allow::Date | Allow::Time | Allow::TextLength
        );
        let given: Vec<&str> = [
            ("min", v.min.is_some()),
            ("max", v.max.is_some()),
            ("equal", v.equal.is_some()),
            ("not_equal", v.not_equal.is_some()),
            ("greater", v.greater.is_some()),
            ("less", v.less.is_some()),
            ("outside", !v.outside.is_empty()),
        ]
        .iter()
        .filter(|(_, on)| *on)
        .map(|(n, _)| *n)
        .collect();
        if !compares && !given.is_empty() {
            self.err(
                path,
                format!(
                    "\"{}\" does not go with \"allow\": \"{}\"",
                    given[0],
                    v.allow.as_str()
                ),
                None,
            );
            return None;
        }
        if v.allow != Allow::List && (!v.values.is_empty() || v.source.is_some()) {
            self.err(
                path,
                "\"values\" and \"source\" belong to \"allow\": \"list\"",
                None,
            );
            return None;
        }
        if v.allow != Allow::Custom && v.formula.is_some() {
            self.err(path, "\"formula\" belongs to \"allow\": \"custom\"", None);
            return None;
        }
        let op = |b: &mut Self, v: &Option<Json>, key: &str| -> Option<String> {
            let v = v.as_ref()?;
            b.operand(v, kind, si, at, &format!("{path}/{key}"))
        };
        let rule = match v.allow {
            Allow::Any => ValidationRule::Any,
            Allow::Custom => {
                let Some(f) = &v.formula else {
                    self.err(path, "\"allow\": \"custom\" needs a \"formula\"", None);
                    return None;
                };
                ValidationRule::Custom(self.rule_formula(f, si, at, &format!("{path}/formula"))?)
            }
            Allow::List => match (&v.source, v.values.is_empty()) {
                (Some(_), false) => {
                    self.err(
                        path,
                        "a list has \"values\" or a \"source\", not both",
                        None,
                    );
                    return None;
                }
                (Some(src), true) => {
                    let p = format!("{path}/source");
                    // The source is one row or one column of cells.
                    self.line(src, si, &p)?;
                    let body = src.trim().trim_start_matches('=');
                    ValidationRule::ListSource(self.rule_formula(body, si, at, &p)?)
                }
                (None, true) => {
                    self.err(path, "a list needs \"values\" or a \"source\"", None);
                    return None;
                }
                (None, false) => {
                    let mut items = Vec::new();
                    for (i, item) in v.values.iter().enumerate() {
                        let text = match item {
                            Json::String(s) => s.clone(),
                            Json::Number(n) => n.as_f64().map(fmt_number).unwrap_or_default(),
                            Json::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_owned(),
                            _ => {
                                self.err(
                                    &format!("{path}/values/{i}"),
                                    "an entry of a list is a text or a number",
                                    None,
                                );
                                return None;
                            }
                        };
                        if text.contains(',')
                            || text.contains('"')
                            || text.trim() != text
                            || text.is_empty()
                            || !text.chars().all(|c| allowed_char(c) && c != '\n')
                        {
                            self.err(
                                &format!("{path}/values/{i}"),
                                format!("the entry \"{}\" cannot be written into the rule: entries have no commas, quotes or spaces at their ends", ellipsis(&text, 30)),
                                Some("put the entries into cells and name them as the \"source\"".into()),
                            );
                            return None;
                        }
                        items.push(text);
                    }
                    let total: usize = items.iter().map(|s| utf16_len(s) + 1).sum();
                    if total > 256 {
                        self.err(&format!("{path}/values"), "the entries of a list written into the rule have up to 255 characters together", Some("put the entries into cells and name them as the \"source\"".into()));
                        return None;
                    }
                    ValidationRule::List(items)
                }
            },
            Allow::Whole | Allow::Decimal | Allow::Date | Allow::Time | Allow::TextLength => {
                let cmp = if !v.outside.is_empty() {
                    if v.outside.len() != 2 || given.len() > 1 {
                        self.err(
                            &format!("{path}/outside"),
                            "\"outside\" takes two values and stands alone",
                            None,
                        );
                        return None;
                    }
                    let a =
                        self.operand(&v.outside[0], kind, si, at, &format!("{path}/outside/0"))?;
                    let b =
                        self.operand(&v.outside[1], kind, si, at, &format!("{path}/outside/1"))?;
                    Compare::NotBetween(a, b)
                } else {
                    match given.as_slice() {
                        ["min", "max"] => {
                            Compare::Between(op(self, &v.min, "min")?, op(self, &v.max, "max")?)
                        }
                        ["min"] => Compare::GreaterEqual(op(self, &v.min, "min")?),
                        ["max"] => Compare::LessEqual(op(self, &v.max, "max")?),
                        ["equal"] => Compare::Equal(op(self, &v.equal, "equal")?),
                        ["not_equal"] => Compare::NotEqual(op(self, &v.not_equal, "not_equal")?),
                        ["greater"] => Compare::Greater(op(self, &v.greater, "greater")?),
                        ["less"] => Compare::Less(op(self, &v.less, "less")?),
                        [] => {
                            self.err(path, format!("\"allow\": \"{}\" needs a bound: min, max, equal, not_equal, greater, less or outside", v.allow.as_str()), None);
                            return None;
                        }
                        _ => {
                            self.err(
                                path,
                                format!("{} do not go together", given.join(" and ")),
                                Some(
                                    "use \"min\" and \"max\" together, or one of the others alone"
                                        .into(),
                                ),
                            );
                            return None;
                        }
                    }
                };
                match v.allow {
                    Allow::Whole => ValidationRule::Whole(cmp),
                    Allow::Decimal => ValidationRule::Decimal(cmp),
                    Allow::Date => ValidationRule::Date(cmp),
                    Allow::Time => ValidationRule::Time(cmp),
                    _ => ValidationRule::TextLength(cmp),
                }
            }
        };
        let any = v.allow == Allow::Any;
        self.idle(
            path,
            &[
                ("error", any && v.error.is_some()),
                ("error_style", any && v.error_style != ErrorStyle::Stop),
                ("blank", any && !v.blank),
            ],
            "\"allow\": \"any\" refuses nothing",
            None,
        );
        self.idle(
            path,
            &[("dropdown", v.allow != Allow::List && !v.dropdown)],
            "only a list has an arrow",
            None,
        );
        let prompt = self.message(v.prompt.as_ref(), &format!("{path}/prompt"));
        let error = self.message(v.error.as_ref(), &format!("{path}/error"));
        Some(PlanValidation {
            ranges,
            rule,
            blank: v.blank,
            dropdown: v.dropdown,
            prompt,
            error,
            error_style: v.error_style,
        })
    }

    fn conditional(&mut self, si: usize, c: &Conditional, path: &str) -> Option<PlanConditional> {
        let ranges = self.ranges(&c.range.0, path)?;
        let at = ranges[0].first();
        let kinds = [
            c.when.is_some(),
            c.formula.is_some(),
            !c.scale.is_empty(),
            c.bar.is_some(),
            c.icons.is_some(),
        ];
        if kinds.iter().filter(|k| **k).count() != 1 {
            self.err(path, "a conditional format has exactly one of \"when\", \"formula\", \"scale\", \"bar\" and \"icons\"", None);
            return None;
        }
        let style = self.look(&c.style.0, &c.props, path);
        let styled = c.when.is_some() || c.formula.is_some();
        if styled && style == 0 {
            self.err(
                path,
                "the rule says no look for the cells it finds",
                Some("add style properties such as \"fill\" or \"color\"".into()),
            );
            return None;
        }
        if !styled && style != 0 {
            self.err(path, "colour scales, bars and icons bring their own look; leave out the style properties", None);
            return None;
        }
        if style != 0 {
            let p = &self.styles[style as usize];
            if p.font.is_some()
                || p.size.is_some()
                || p.align.is_some()
                || p.wrap.is_some()
                || p.rotate.is_some()
                || p.indent.is_some()
            {
                self.err(path, "a conditional format can change colours, bold, italic, underline, strike, the fill, borders and the number format, but not the font, its size or the alignment", None);
                return None;
            }
        }
        let (locked, hidden) = (c.props.locked.is_some(), c.props.hide_formula.is_some());
        self.idle(
            path,
            &[
                ("locked", locked),
                ("hide_formula", hidden),
                ("script", c.props.script.is_some()),
                ("shrink", c.props.shrink.is_some()),
            ],
            "a conditional format cannot change this",
            None,
        );
        let between = matches!(c.when, Some(When::Between | When::NotBetween));
        let first = matches!(c.when, Some(When::Top | When::Bottom));
        let compares = matches!(
            c.when,
            Some(
                When::Equal
                    | When::NotEqual
                    | When::Greater
                    | When::GreaterEqual
                    | When::Less
                    | When::LessEqual
                    | When::Contains
                    | When::NotContains
                    | When::BeginsWith
                    | When::EndsWith
            )
        );
        let icons = c.icons.is_some();
        self.idle(
            path,
            &[
                ("value", !compares && c.value.is_some()),
                ("min", !between && c.min.is_some()),
                ("max", !between && c.max.is_some()),
                ("count", !first && c.count.is_some()),
                ("percent", !first && c.percent),
                ("reverse", !icons && c.reverse),
                ("icons_only", !icons && c.icons_only),
            ],
            "this condition does not ask for it",
            None,
        );
        let val = |b: &mut Self, v: &Option<Json>, key: &str| -> Option<String> {
            match v {
                Some(v) => b.operand(v, Operand::Free, si, at, &format!("{path}/{key}")),
                None => {
                    b.err(path, format!("this condition needs \"{key}\""), None);
                    None
                }
            }
        };
        let rule = if let Some(f) = &c.formula {
            CondRule::Formula(self.rule_formula(f, si, at, &format!("{path}/formula"))?)
        } else if !c.scale.is_empty() {
            if !(2..=3).contains(&c.scale.len()) {
                self.err(
                    &format!("{path}/scale"),
                    "a colour scale has two or three colours",
                    None,
                );
                return None;
            }
            CondRule::Scale(c.scale.clone())
        } else if let Some(bar) = &c.bar {
            CondRule::Bar {
                color: bar.0.color,
                negative: bar.0.negative,
                solid: bar.0.solid,
                only: bar.0.only,
            }
        } else if let Some(set) = &c.icons {
            if !ICON_SETS.contains(&set.as_str()) {
                let hint = suggest(set, &ICON_SETS);
                self.err(
                    &format!("{path}/icons"),
                    format!("\"{set}\" is not a set of icons"),
                    hint,
                );
                return None;
            }
            CondRule::Icons {
                set: set.clone(),
                reverse: c.reverse,
                only: c.icons_only,
            }
        } else {
            let when = c.when?;
            match when {
                When::Equal => CondRule::Cell(Compare::Equal(val(self, &c.value, "value")?)),
                When::NotEqual => CondRule::Cell(Compare::NotEqual(val(self, &c.value, "value")?)),
                When::Greater => CondRule::Cell(Compare::Greater(val(self, &c.value, "value")?)),
                When::GreaterEqual => {
                    CondRule::Cell(Compare::GreaterEqual(val(self, &c.value, "value")?))
                }
                When::Less => CondRule::Cell(Compare::Less(val(self, &c.value, "value")?)),
                When::LessEqual => {
                    CondRule::Cell(Compare::LessEqual(val(self, &c.value, "value")?))
                }
                When::Between => CondRule::Cell(Compare::Between(
                    val(self, &c.min, "min")?,
                    val(self, &c.max, "max")?,
                )),
                When::NotBetween => CondRule::Cell(Compare::NotBetween(
                    val(self, &c.min, "min")?,
                    val(self, &c.max, "max")?,
                )),
                When::Blank => CondRule::Blank { not: false },
                When::NotBlank => CondRule::Blank { not: true },
                When::Error => CondRule::Error { not: false },
                When::NotError => CondRule::Error { not: true },
                When::Duplicate => CondRule::Duplicate { unique: false },
                When::Unique => CondRule::Duplicate { unique: true },
                When::Top | When::Bottom => {
                    let count = c.count.unwrap_or(10);
                    let max = if c.percent { 100 } else { 1000 };
                    if count == 0 || count > max {
                        self.err(
                            &format!("{path}/count"),
                            format!("the count is from 1 to {max}"),
                            None,
                        );
                        return None;
                    }
                    CondRule::Top {
                        count,
                        percent: c.percent,
                        bottom: when == When::Bottom,
                    }
                }
                When::AboveAverage => CondRule::Average { above: true },
                When::BelowAverage => CondRule::Average { above: false },
                When::Contains | When::NotContains | When::BeginsWith | When::EndsWith => {
                    let text = match &c.value {
                        Some(Json::String(s)) if !s.is_empty() => {
                            self.clean(s, &format!("{path}/value"))?
                        }
                        Some(Json::Number(n)) => n.to_string(),
                        _ => {
                            self.err(path, "this condition needs a text as its \"value\"", None);
                            return None;
                        }
                    };
                    if utf16_len(&text) > 250 {
                        self.err(
                            &format!("{path}/value"),
                            "the text of a rule has up to 250 characters",
                            None,
                        );
                        return None;
                    }
                    CondRule::Text(when, text)
                }
                _ => CondRule::Date(when),
            }
        };
        Some(PlanConditional {
            ranges,
            rule,
            style,
        })
    }

    fn sparkline(
        &mut self,
        si: usize,
        s: &crate::model::Sparkline,
        path: &str,
    ) -> Option<PlanSparkline> {
        let Some(at) = Range::parse(s.at.trim()).filter(|r| r.rows() == 1 || r.cols() == 1) else {
            self.err(
                &format!("{path}/at"),
                format!("\"{}\" is not a cell, or a row or column of cells", s.at),
                None,
            );
            return None;
        };
        let n = at.area();
        if n > 10_000 {
            self.err(
                &format!("{path}/at"),
                "up to 10000 sparklines are made at a time",
                None,
            );
            return None;
        }
        let dp = format!("{path}/data");
        let data = self.area(&s.data, si, &dp, false)?;
        let (rows, cols) = (u64::from(data.range.rows()), u64::from(data.range.cols()));
        let by_column = if n == 1 {
            if rows > 1 && cols > 1 {
                self.err(
                    &dp,
                    "one sparkline reads one row or one column of cells",
                    None,
                );
                return None;
            }
            false
        } else if rows == n && (at.cols() == 1 || cols != n) {
            false
        } else if cols == n {
            true
        } else {
            self.err(&dp, format!("{n} sparklines need data with {n} rows or {n} columns; \"{}\" has {rows} rows and {cols} columns", s.data), None);
            return None;
        };
        if s.line_width.is_some_and(|w| !(0.0..=1584.0).contains(&w)) {
            self.err(
                &format!("{path}/line_width"),
                "a line is up to 1584 points wide",
                None,
            );
            return None;
        }
        Some(PlanSparkline {
            at,
            data,
            by_column,
            kind: s.kind,
            color: s.color,
            line_width: s.line_width,
            marks: [s.markers, s.high, s.low, s.first, s.last, s.negative],
            axis: s.axis,
            same_scale: s.same_scale,
        })
    }

    /// A header or footer in Excel's codes.
    fn header_footer(&mut self, hf: &crate::model::HeaderFooter, path: &str) -> Option<String> {
        let mut out = String::new();
        for (code, text) in [("&L", &hf.left), ("&C", &hf.center), ("&R", &hf.right)] {
            let Some(text) = text else { continue };
            let text = self.clean(text, path)?;
            if text.is_empty() {
                continue;
            }
            let mut part = text.replace('&', "&&");
            for (word, c) in [
                ("{page}", "&P"),
                ("{pages}", "&N"),
                ("{date}", "&D"),
                ("{time}", "&T"),
                ("{file}", "&F"),
                ("{sheet}", "&A"),
            ] {
                part = part.replace(word, c);
            }
            // A digit right after a section code would be read as a font
            // size; a space in front keeps it text.
            if part.starts_with(|c: char| c.is_ascii_digit()) {
                part.insert(0, ' ');
            }
            out.push_str(code);
            out.push_str(&part);
        }
        if utf16_len(&out) > 255 {
            self.err(path, "a header or footer has up to 255 characters", None);
            return None;
        }
        (!out.is_empty()).then_some(out)
    }

    fn print(&mut self, si: usize) -> PlanPrint {
        let wb = self.wb;
        let p = &wb.sheets[si].print;
        let path = format!("/sheets/{si}/print");
        let mut out = PlanPrint {
            landscape: p.orientation.map(|o| o == Orientation::Landscape),
            gridlines: p.gridlines,
            headings: p.headings,
            center: (p.center_horizontally, p.center_vertically),
            first_page: p.first_page,
            across_first: p.across_first,
            black_and_white: p.black_and_white,
            ..PlanPrint::default()
        };
        if let Some(name) = &p.paper {
            let lower = name.to_ascii_lowercase();
            match PAPERS.iter().find(|(n, _)| *n == lower) {
                Some((_, code)) => out.paper = Some(*code),
                None => {
                    let names: Vec<&str> = PAPERS.iter().map(|(n, _)| *n).collect();
                    let hint = suggest(&lower, &names)
                        .or_else(|| Some(format!("the papers are {}", names.join(", "))));
                    self.err(
                        &format!("{path}/paper"),
                        format!("\"{name}\" is not a paper Heseb knows"),
                        hint,
                    );
                }
            }
        }
        let m = &p.margins;
        let all = [m.left, m.right, m.top, m.bottom, m.header, m.footer];
        if all.iter().any(Option::is_some) {
            // Excel's own edges, in centimetres, where nothing is said.
            let defaults = [1.78, 1.78, 1.91, 1.91, 0.76, 0.76];
            let mut inches = [0.0; 6];
            for (i, v) in all.iter().enumerate() {
                let cm = v.unwrap_or(defaults[i]);
                if !(0.0..=50.0).contains(&cm) {
                    self.err(
                        &format!("{path}/margins"),
                        "an edge is from 0 to 50 centimetres",
                        None,
                    );
                }
                inches[i] = (cm / 2.54 * 10_000.0).round() / 10_000.0;
            }
            out.margins = Some(inches);
        }
        if p.scale.is_some() && p.fit.is_some() {
            self.err(
                &path,
                "a sheet is printed at a \"scale\" or to \"fit\" pages, not both",
                None,
            );
        }
        if let Some(s) = p.scale {
            if (10..=400).contains(&s) {
                out.scale = Some(s);
            } else {
                self.err(
                    &format!("{path}/scale"),
                    "the scale is from 10 to 400 per cent",
                    None,
                );
            }
        }
        if let Some(f) = &p.fit {
            if f.width > 1000 || f.height > 1000 {
                self.err(
                    &format!("{path}/fit"),
                    "a sheet is fitted to up to 1000 pages each way",
                    None,
                );
            } else {
                out.fit = Some((f.width, f.height));
            }
        }
        if let Some(a) = &p.area {
            match Range::parse(a.trim()) {
                Some(r) => out.area = Some(r),
                None => self.err(
                    &format!("{path}/area"),
                    format!("\"{a}\" is not a range"),
                    Some("write a range such as \"A1:F40\"".into()),
                ),
            }
        }
        if let Some(r) = &p.repeat_rows {
            let span = match r.split_once(':') {
                Some((a, b)) => parse_row(a.trim()).zip(parse_row(b.trim())),
                None => parse_row(r.trim()).map(|x| (x, x)),
            };
            match span.filter(|(a, b)| a <= b) {
                Some(s) => out.repeat_rows = Some(s),
                None => self.err(
                    &format!("{path}/repeat_rows"),
                    format!("\"{r}\" is not a span of rows"),
                    Some("write rows such as \"1:2\"".into()),
                ),
            }
        }
        if let Some(c) = &p.repeat_columns {
            let span = match c.split_once(':') {
                Some((a, b)) => parse_col(a.trim()).zip(parse_col(b.trim())),
                None => parse_col(c.trim()).map(|x| (x, x)),
            };
            match span.filter(|(a, b)| a <= b) {
                Some(s) => out.repeat_columns = Some(s),
                None => self.err(
                    &format!("{path}/repeat_columns"),
                    format!("\"{c}\" is not a span of columns"),
                    Some("write columns such as \"A:B\"".into()),
                ),
            }
        }
        out.header = self.header_footer(&p.header, &format!("{path}/header"));
        out.footer = self.header_footer(&p.footer, &format!("{path}/footer"));
        if p.breaks_after_rows.len() > 1023 || p.breaks_after_columns.len() > 1023 {
            self.err(&path, "a sheet has up to 1023 page breaks each way", None);
        } else {
            for (i, r) in p.breaks_after_rows.iter().enumerate() {
                if *r == 0 || *r >= MAX_ROWS {
                    self.err(
                        &format!("{path}/breaks_after_rows/{i}"),
                        "a page break follows a row of the sheet",
                        None,
                    );
                } else {
                    out.row_breaks.push(*r);
                }
            }
            for (i, c) in p.breaks_after_columns.iter().enumerate() {
                match parse_col(c.trim()).filter(|c| c + 1 < MAX_COLS) {
                    Some(c) => out.column_breaks.push(c + 1),
                    None => self.err(
                        &format!("{path}/breaks_after_columns/{i}"),
                        format!("\"{c}\" is not a column"),
                        None,
                    ),
                }
            }
            out.row_breaks.sort_unstable();
            out.row_breaks.dedup();
            out.column_breaks.sort_unstable();
            out.column_breaks.dedup();
        }
        out
    }

    pub(super) fn sheet_extras(&mut self, si: usize) {
        let wb = self.wb;
        let sheet = &wb.sheets[si];
        if sheet.validations.len() > 10_000
            || sheet.conditional.len() > 10_000
            || sheet.sparklines.len() > 10_000
        {
            self.err(
                &format!("/sheets/{si}"),
                "a sheet has up to 10000 validations, conditional formats and sparklines each",
                None,
            );
            return;
        }
        for (i, v) in sheet.validations.iter().enumerate() {
            if let Some(p) = self.validation(si, v, &format!("/sheets/{si}/validations/{i}")) {
                self.sheets[si].validations.push(p);
            }
        }
        for (i, c) in sheet.conditional.iter().enumerate() {
            if let Some(p) = self.conditional(si, c, &format!("/sheets/{si}/conditional/{i}")) {
                self.sheets[si].conditional.push(p);
            }
        }
        for (i, s) in sheet.sparklines.iter().enumerate() {
            if let Some(p) = self.sparkline(si, s, &format!("/sheets/{si}/sparklines/{i}")) {
                self.sheets[si].sparklines.push(p);
            }
        }
        self.sheets[si].print = self.print(si);
        if let Some(crate::model::ProtectSpec(Some(p))) = &sheet.protect {
            let path = format!("/sheets/{si}/protect");
            let mut allow = Vec::new();
            match &p.allow {
                None => allow = vec!["select-locked".to_owned(), "select-unlocked".to_owned()],
                Some(list) => {
                    for (i, w) in list.iter().enumerate() {
                        if PROTECT_WORDS.contains(&w.as_str()) {
                            allow.push(w.clone());
                        } else {
                            let hint = suggest(w, &PROTECT_WORDS);
                            self.err(
                                &format!("{path}/allow/{i}"),
                                format!("\"{w}\" is not something that can be allowed"),
                                hint,
                            );
                        }
                    }
                }
            }
            let password = match &p.password {
                Some(pw)
                    if pw.is_empty() || utf16_len(pw) > 255 || !pw.chars().all(allowed_char) =>
                {
                    self.err(
                        &format!("{path}/password"),
                        "a password has 1 to 255 characters",
                        None,
                    );
                    None
                }
                other => other.clone(),
            };
            self.sheets[si].protect = Some(PlanProtect { password, allow });
        } else {
            let s = &self.sheets[si];
            let mut used: Vec<u32> = s.cells.values().map(|c| c.style).collect();
            used.extend(s.columns.values().map(|c| c.style));
            used.extend(s.rows.values().map(|r| r.style));
            used.sort_unstable();
            used.dedup();
            let guarded = |id: &u32| {
                let look = &self.styles[*id as usize];
                look.locked == Some(false) || look.hide_formula == Some(true)
            };
            if used.iter().any(guarded) {
                self.warn(
                    &format!("/sheets/{si}"),
                    "cells say \"locked\" or \"hide_formula\", which changes nothing as long as the sheet is not protected",
                    Some("add \"protect\": true to the sheet".into()),
                );
            }
        }
    }
}
