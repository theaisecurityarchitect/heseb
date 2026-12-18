//! Filters on ranges: which rows they let through.
//!
//! A file only says what the filter is; which rows are hidden has to be
//! written too. Heseb knows every value, also those of formulas, and hides
//! the rows itself.

use super::*;
use crate::model::FilterColumn;

/// How a cell is compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterOp {
    /// Equal to.
    Equal,
    /// Not equal to.
    NotEqual,
    /// Greater than.
    Greater,
    /// Greater than or equal to.
    GreaterEqual,
    /// Less than.
    Less,
    /// Less than or equal to.
    LessEqual,
    /// The text contains.
    Contains,
    /// The text does not contain.
    NotContains,
    /// The text begins with.
    Begins,
    /// The text does not begin with.
    NotBegins,
    /// The text ends with.
    Ends,
    /// The text does not end with.
    NotEnds,
}

/// What a cell is compared with.
#[derive(Debug, Clone, PartialEq)]
pub enum FilterValue {
    /// A number; dates are numbers.
    Number(f64),
    /// A text. Upper and lower case count as the same.
    Text(String),
}

/// What a filter lets through in one column.
#[derive(Debug, Clone, PartialEq)]
pub enum FilterRule {
    /// Cells that show one of these texts, and empty cells if `blanks`.
    List {
        /// The texts, as the cells show them.
        values: Vec<String>,
        /// Whether empty cells are shown.
        blanks: bool,
    },
    /// Cells that are not empty.
    NotBlank,
    /// One comparison, or two joined by and or by or.
    Custom {
        /// The first comparison.
        first: (FilterOp, FilterValue),
        /// The second.
        second: Option<(FilterOp, FilterValue)>,
        /// Whether one of the two is enough.
        or: bool,
    },
}

/// A checked filter.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanFilter {
    /// The range, with its header row.
    pub range: Range,
    /// The rules by column of the sheet, from 0, in rising order.
    pub columns: Vec<(u32, FilterRule)>,
}

/// What a filter sees of a cell.
struct Seen {
    /// The number, if the cell holds one.
    number: Option<f64>,
    /// The text it shows, trimmed and in lower case.
    text: String,
}

/// The most entries of an "only" list.
const MAX_LIST: usize = 10_000;

fn compare(op: FilterOp, value: &FilterValue, cell: &Seen) -> bool {
    match value {
        FilterValue::Number(v) => {
            let Some(n) = cell.number else {
                // A text is never equal to a number, and neither greater
                // nor less.
                return op == FilterOp::NotEqual;
            };
            match op {
                FilterOp::Equal => n == *v,
                FilterOp::NotEqual => n != *v,
                FilterOp::Greater => n > *v,
                FilterOp::GreaterEqual => n >= *v,
                FilterOp::Less => n < *v,
                FilterOp::LessEqual => n <= *v,
                _ => false,
            }
        }
        FilterValue::Text(t) => {
            let c = cell.text.as_str();
            match op {
                FilterOp::Equal => c == t,
                FilterOp::NotEqual => c != t,
                FilterOp::Contains => c.contains(t.as_str()),
                FilterOp::NotContains => !c.contains(t.as_str()),
                FilterOp::Begins => c.starts_with(t.as_str()),
                FilterOp::NotBegins => !c.starts_with(t.as_str()),
                FilterOp::Ends => c.ends_with(t.as_str()),
                FilterOp::NotEnds => !c.ends_with(t.as_str()),
                // Texts are ordered only among texts.
                FilterOp::Greater => cell.number.is_none() && c > t.as_str(),
                FilterOp::GreaterEqual => cell.number.is_none() && c >= t.as_str(),
                FilterOp::Less => cell.number.is_none() && !c.is_empty() && c < t.as_str(),
                FilterOp::LessEqual => cell.number.is_none() && !c.is_empty() && c <= t.as_str(),
            }
        }
    }
}

/// The texts of a list, as they are compared.
fn list_set(rule: &FilterRule) -> HashSet<String> {
    match rule {
        FilterRule::List { values, .. } => values.iter().map(|v| v.trim().to_lowercase()).collect(),
        _ => HashSet::new(),
    }
}

fn passes(rule: &FilterRule, list: &HashSet<String>, cell: &Seen) -> bool {
    match rule {
        FilterRule::List { blanks, .. } => {
            if cell.text.is_empty() {
                *blanks
            } else {
                list.contains(&cell.text)
            }
        }
        FilterRule::NotBlank => !cell.text.is_empty(),
        FilterRule::Custom { first, second, or } => {
            let a = compare(first.0, &first.1, cell);
            match second {
                None => a,
                Some(s) => {
                    let b = compare(s.0, &s.1, cell);
                    if *or { a || b } else { a && b }
                }
            }
        }
    }
}

impl Builder<'_> {
    fn seen(&self, si: usize, row: u32, col: u32) -> Seen {
        let Some(cell) = self.sheets[si].cells.get(&(row, col)) else {
            return Seen {
                number: None,
                text: String::new(),
            };
        };
        let number = match &cell.content {
            Content::Number(n) | Content::Spilled(Value::Num(n)) => Some(*n),
            Content::Formula(f) => match &f.result {
                Some(Value::Num(n)) => Some(*n),
                _ => None,
            },
            _ => None,
        };
        let style = &self.styles[cell.style as usize];
        let text = display_text(&cell.content, style, &self.fmt)
            .trim()
            .to_lowercase();
        Seen { number, text }
    }

    /// A number, a text or a date of a condition.
    fn filter_value(&mut self, v: &Json, path: &str) -> Option<FilterValue> {
        match v {
            Json::Number(n) => match n.as_f64() {
                Some(f) if f.is_finite() => Some(FilterValue::Number(f)),
                _ => {
                    self.err(path, "the number is too large", None);
                    None
                }
            },
            Json::Object(map) => {
                // A date, a time of day or both, as in a cell.
                let found = match (map.len(), map.iter().next()) {
                    (1, Some((key, Json::String(text)))) => match key.as_str() {
                        "date" => date::parse_iso(text).filter(|n| n.fract() == 0.0),
                        "datetime" => date::parse_iso(text),
                        "time" => date::parse_time(text),
                        _ => None,
                    },
                    _ => None,
                };
                if found.is_none() {
                    self.err(
                        path,
                        "a filter compares with a number, a text or a date",
                        Some("write a date as { \"date\": \"2026-03-01\" }".into()),
                    );
                }
                found.map(FilterValue::Number)
            }
            Json::String(s) => {
                if utf16_len(s) > 255 {
                    self.err(path, "the text of a filter has up to 255 characters", None);
                    return None;
                }
                self.clean(s, path)
                    .map(|t| FilterValue::Text(t.trim().to_lowercase()))
            }
            _ => {
                self.err(
                    path,
                    "a filter compares with a number, a text or a date",
                    None,
                );
                None
            }
        }
    }

    fn filter_rule(
        &mut self,
        si: usize,
        range: Range,
        col: u32,
        c: &FilterColumn,
        path: &str,
    ) -> Option<FilterRule> {
        match (&c.only, &c.when) {
            (Some(_), Some(_)) | (None, None) => {
                self.err(
                    path,
                    "a column of a filter has \"only\" or \"when\", one of the two",
                    Some("such as { \"only\": [\"East\", \"West\"] } or { \"when\": \">=\", \"value\": 100 }".into()),
                );
                None
            }
            (Some(list), None) => {
                if c.value.is_some() || c.min.is_some() || c.max.is_some() {
                    self.err(
                        path,
                        "\"value\", \"min\" and \"max\" belong to \"when\"",
                        None,
                    );
                    return None;
                }
                if list.is_empty() || list.len() > MAX_LIST {
                    self.err(
                        &format!("{path}/only"),
                        format!("\"only\" lists from 1 to {MAX_LIST} values"),
                        None,
                    );
                    return None;
                }
                let mut values: Vec<String> = Vec::new();
                let mut blanks = false;
                // What the cells with a number show, read once.
                let mut shown_as: Option<HashMap<u64, Vec<String>>> = None;
                for (i, v) in list.iter().enumerate() {
                    let vp = format!("{path}/only/{i}");
                    match v {
                        Json::Null => blanks = true,
                        Json::String(s) if s.trim().is_empty() => blanks = true,
                        Json::String(s) => {
                            if utf16_len(s) > 255 {
                                self.err(
                                    &vp,
                                    "the text of a filter has up to 255 characters",
                                    None,
                                );
                                return None;
                            }
                            values.push(self.clean(s, &vp)?);
                        }
                        Json::Bool(b) => values.push(if *b { "TRUE" } else { "FALSE" }.into()),
                        _ => {
                            let FilterValue::Number(n) = self.filter_value(v, &vp)? else {
                                return None;
                            };
                            // A filter keeps the text a cell shows. The
                            // cells with this number say what that is.
                            if shown_as.is_none() {
                                let last =
                                    range.r2.min(self.sheets[si].used_rows.saturating_sub(1));
                                if !self.spend_rows(u64::from(last.saturating_sub(range.r1)), &vp) {
                                    return None;
                                }
                                let mut map: HashMap<u64, Vec<String>> = HashMap::new();
                                for row in range.r1 + 1..=last {
                                    let Some(cell) = self.sheets[si].cells.get(&(row, col)) else {
                                        continue;
                                    };
                                    let Some(number) = self.seen(si, row, col).number else {
                                        continue;
                                    };
                                    let style = &self.styles[cell.style as usize];
                                    let t = display_text(&cell.content, style, &self.fmt);
                                    let t = t.trim().to_owned();
                                    // 0 and -0 are the same number.
                                    let texts = map.entry((number + 0.0).to_bits()).or_default();
                                    if !t.is_empty() && !texts.contains(&t) && texts.len() < 100 {
                                        texts.push(t);
                                    }
                                }
                                shown_as = Some(map);
                            }
                            let mut shown: Vec<String> = shown_as
                                .as_ref()
                                .and_then(|m| m.get(&(n + 0.0).to_bits()))
                                .cloned()
                                .unwrap_or_default();
                            if shown.is_empty() {
                                shown.push(crate::formula::value::general(n));
                            }
                            values.extend(shown);
                        }
                    }
                }
                let mut once = HashSet::new();
                values.retain(|v| once.insert(v.trim().to_lowercase()));
                if values.len() > MAX_LIST {
                    self.err(
                        &format!("{path}/only"),
                        format!(
                            "the cells show more than {MAX_LIST} different texts for these numbers"
                        ),
                        Some("use a condition such as \"between\" instead".into()),
                    );
                    return None;
                }
                Some(FilterRule::List { values, blanks })
            }
            (None, Some(when)) => {
                const WORDS: [&str; 16] = [
                    "=",
                    "<>",
                    ">",
                    ">=",
                    "<",
                    "<=",
                    "between",
                    "not-between",
                    "contains",
                    "not-contains",
                    "begins-with",
                    "not-begins-with",
                    "ends-with",
                    "not-ends-with",
                    "blank",
                    "not-blank",
                ];
                let w = when.trim().to_ascii_lowercase();
                let wp = format!("{path}/when");
                let bounds = matches!(w.as_str(), "between" | "not-between");
                let bare = matches!(w.as_str(), "blank" | "not-blank");
                if !WORDS.contains(&w.as_str()) {
                    let hint = suggest(&w, &WORDS)
                        .or_else(|| Some(format!("one of {}", WORDS.join(", "))));
                    self.err(
                        &wp,
                        format!("\"{when}\" is not a condition of a filter"),
                        hint,
                    );
                    return None;
                }
                if bounds != (c.min.is_some() && c.max.is_some())
                    || (!bounds && (c.min.is_some() || c.max.is_some()))
                {
                    self.err(
                        path,
                        "\"between\" and \"not-between\" take \"min\" and \"max\"; the other conditions do not",
                        None,
                    );
                    return None;
                }
                if (bare || bounds) == c.value.is_some() {
                    self.err(
                        path,
                        if bare || bounds {
                            format!("\"{w}\" takes no \"value\"")
                        } else {
                            format!("\"{w}\" needs a \"value\"")
                        },
                        None,
                    );
                    return None;
                }
                if bare {
                    return Some(if w == "blank" {
                        FilterRule::List {
                            values: Vec::new(),
                            blanks: true,
                        }
                    } else {
                        FilterRule::NotBlank
                    });
                }
                if bounds {
                    let lo = self.filter_value(c.min.as_ref()?, &format!("{path}/min"))?;
                    let hi = self.filter_value(c.max.as_ref()?, &format!("{path}/max"))?;
                    let (FilterValue::Number(a), FilterValue::Number(b)) = (&lo, &hi) else {
                        self.err(path, "\"min\" and \"max\" are numbers or dates", None);
                        return None;
                    };
                    if a > b {
                        self.err(path, "\"min\" is greater than \"max\"", None);
                        return None;
                    }
                    return Some(if w == "between" {
                        FilterRule::Custom {
                            first: (FilterOp::GreaterEqual, lo),
                            second: Some((FilterOp::LessEqual, hi)),
                            or: false,
                        }
                    } else {
                        FilterRule::Custom {
                            first: (FilterOp::Less, lo),
                            second: Some((FilterOp::Greater, hi)),
                            or: true,
                        }
                    });
                }
                let vp = format!("{path}/value");
                let value = self.filter_value(c.value.as_ref()?, &vp)?;
                let op = match w.as_str() {
                    "=" => FilterOp::Equal,
                    "<>" => FilterOp::NotEqual,
                    ">" => FilterOp::Greater,
                    ">=" => FilterOp::GreaterEqual,
                    "<" => FilterOp::Less,
                    "<=" => FilterOp::LessEqual,
                    "contains" => FilterOp::Contains,
                    "not-contains" => FilterOp::NotContains,
                    "begins-with" => FilterOp::Begins,
                    "not-begins-with" => FilterOp::NotBegins,
                    "ends-with" => FilterOp::Ends,
                    _ => FilterOp::NotEnds,
                };
                let text_op = !matches!(
                    op,
                    FilterOp::Equal
                        | FilterOp::NotEqual
                        | FilterOp::Greater
                        | FilterOp::GreaterEqual
                        | FilterOp::Less
                        | FilterOp::LessEqual
                );
                match &value {
                    FilterValue::Number(_) if text_op => {
                        self.err(&vp, format!("\"{w}\" compares with a text"), None);
                        return None;
                    }
                    FilterValue::Text(t) if t.is_empty() => {
                        self.err(
                            &vp,
                            "the text is empty",
                            Some("for empty cells use \"when\": \"blank\" or \"not-blank\"".into()),
                        );
                        return None;
                    }
                    _ => {}
                }
                Some(FilterRule::Custom {
                    first: (op, value),
                    second: None,
                    or: false,
                })
            }
        }
    }

    pub(super) fn sheet_filter(&mut self, si: usize) {
        let wb = self.wb;
        let Some(crate::model::FilterSpec(f)) = &wb.sheets[si].filter else {
            return;
        };
        let path = format!("/sheets/{si}/filter");
        let plain = f.columns.is_empty();
        let range_path = if plain {
            path.clone()
        } else {
            format!("{path}/range")
        };
        let Some(range) =
            Range::parse(f.range.trim()).filter(|r| r.rows() <= MAX_ROWS && r.cols() <= MAX_COLS)
        else {
            self.err(
                &range_path,
                format!("\"{}\" is not a range", f.range),
                Some("write the range with its header row, such as \"A1:F200\"".into()),
            );
            return;
        };
        if let Some(t) = self.sheets[si]
            .tables
            .iter()
            .find(|t| t.range.overlaps(&range))
        {
            let name = t.name.clone();
            self.err(
                &range_path,
                format!("the filter overlaps the table \"{name}\", which has its own"),
                None,
            );
            return;
        }
        let mut columns: Vec<(u32, FilterRule)> = Vec::new();
        // The headers of the range, as the cells show them.
        let headers: Vec<String> = (range.c1..=range.c2)
            .map(|c| self.seen(si, range.r1, c).text)
            .collect();
        for (key, spec) in &f.columns {
            let cp = format!("{path}/columns/{}", esc(key));
            let wanted = key.trim().to_lowercase();
            let by_header: Vec<u32> = headers
                .iter()
                .enumerate()
                .filter(|(_, h)| !wanted.is_empty() && **h == wanted)
                .map(|(i, _)| range.c1 + i as u32)
                .collect();
            let col = match by_header.as_slice() {
                [one] => Some(*one),
                [] => parse_col(key.trim()).filter(|c| (range.c1..=range.c2).contains(c)),
                _ => {
                    self.err(
                        &cp,
                        format!("several columns of the filter are headed \"{key}\""),
                        Some("name the column by its letter".into()),
                    );
                    continue;
                }
            };
            let Some(col) = col else {
                let names: Vec<&str> = headers
                    .iter()
                    .map(String::as_str)
                    .filter(|h| !h.is_empty())
                    .collect();
                let hint = suggest(&wanted, &names).or_else(|| {
                    Some(format!(
                        "name a column by its header or by its letter from {} to {}",
                        col_name(range.c1),
                        col_name(range.c2)
                    ))
                });
                self.err(&cp, format!("the filter has no column \"{key}\""), hint);
                continue;
            };
            if columns.iter().any(|(c, _)| *c == col) {
                self.err(
                    &cp,
                    format!("column {} of the filter is named twice", col_name(col)),
                    None,
                );
                continue;
            }
            if let Some(rule) = self.filter_rule(si, range, col, spec, &cp) {
                columns.push((col, rule));
            }
        }
        columns.sort_by_key(|(c, _)| *c);
        // Hide what does not pass. The work is bounded by the cells of the
        // sheet, not by the size of the range.
        if !columns.is_empty() {
            let last = range.r2.min(self.sheets[si].used_rows.saturating_sub(1));
            let work = u64::from(last.saturating_sub(range.r1)) * columns.len() as u64;
            if !self.spend_rows(work, &range_path) {
                return;
            }
            let lists: Vec<HashSet<String>> = columns.iter().map(|(_, r)| list_set(r)).collect();
            for row in range.r1 + 1..=last {
                let shown = columns
                    .iter()
                    .zip(&lists)
                    .all(|((col, rule), list)| passes(rule, list, &self.seen(si, row, *col)));
                if !shown {
                    self.sheets[si].rows.entry(row).or_default().hidden = true;
                }
            }
            // Rows below the content are empty; they stay only if every
            // rule lets empty cells through. Marking them one by one would
            // be unbounded work, so the range has to end with the content.
            let empty = Seen {
                number: None,
                text: String::new(),
            };
            if range.r2 > last
                && !columns
                    .iter()
                    .zip(&lists)
                    .all(|((_, rule), list)| passes(rule, list, &empty))
            {
                self.warn(
                    &range_path,
                    format!(
                        "the filter reaches to row {}, the content to row {}; the empty rows below are not hidden",
                        range.r2 + 1,
                        last + 1
                    ),
                    Some("let the range end with the last row of the content".into()),
                );
            }
        }
        self.sheets[si].filter = Some(PlanFilter { range, columns });
    }
}
