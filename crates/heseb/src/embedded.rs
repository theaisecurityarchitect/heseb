//! Small workbooks that hold the numbers of a chart in another document.
//!
//! A chart in a Word document or on a slide can be edited only if its
//! numbers come along in a workbook inside the file. This module writes
//! such a workbook and says which cells the chart has to point at.

use serde_json::{Value, json};

use crate::addr::col_name;
use crate::{Error, Limits, Problem};

/// The most categories of a chart.
pub const MAX_CATEGORIES: usize = 100_000;
/// The most series of a chart.
pub const MAX_SERIES: usize = 255;
/// The most values of a chart: its categories times its series, whether or
/// not every one of them is given.
pub const MAX_VALUES: usize = 1 << 20;
/// The most bytes of all names of series and all categories that are texts.
pub const MAX_TEXT_BYTES: usize = 16 << 20;
/// The name of the one sheet.
pub const SHEET: &str = "Sheet1";

/// What stands along the axis of categories.
#[derive(Debug, Clone, PartialEq)]
pub enum Label {
    /// A text, such as the name of a month.
    Text(String),
    /// A number, such as the x value of a scatter chart or a date as a
    /// serial number.
    Number(f64),
}

/// One series: its name and a value per category. `None` leaves a gap.
#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    /// The name.
    pub name: String,
    /// The values, in the order of the categories.
    pub values: Vec<Option<f64>>,
}

/// A workbook with the numbers of a chart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartBook {
    /// The bytes of the XLSX file.
    pub xlsx: Vec<u8>,
    /// The cells of the categories, such as `Sheet1!$A$2:$A$5`.
    pub categories: String,
    /// For each series, the cell of its name, such as `Sheet1!$B$1`.
    pub names: Vec<String>,
    /// For each series, the cells of its values, such as
    /// `Sheet1!$B$2:$B$5`.
    pub values: Vec<String>,
}

fn problem(path: String, message: String) -> Error {
    Error::Invalid(vec![Problem {
        path,
        message,
        hint: None,
    }])
}

/// The rows of the sheet: the names of the series, then a row per category.
fn rows(categories: &[Label], series: &[Series]) -> Vec<Value> {
    // A plain text stays a text whatever it looks like, also "=1+1" or
    // "007"; the warning about texts that look like formulas is not passed
    // on, since here it is meant.
    let text = |t: &str| json!(t);
    let mut rows: Vec<Value> = Vec::with_capacity(categories.len() + 1);
    let mut head = vec![Value::Null];
    head.extend(series.iter().map(|s| text(&s.name)));
    rows.push(Value::Array(head));
    for (r, c) in categories.iter().enumerate() {
        let mut row = vec![match c {
            Label::Text(t) => text(t),
            Label::Number(n) => json!(n),
        }];
        // A gap is written only where a value comes after it.
        let given = series
            .iter()
            .rposition(|s| s.values.get(r).copied().flatten().is_some())
            .map_or(0, |last| last + 1);
        row.extend(series[..given].iter().map(|s| {
            s.values
                .get(r)
                .copied()
                .flatten()
                .map_or(Value::Null, |v| json!(v))
        }));
        rows.push(Value::Array(row));
    }
    rows
}

/// Writes the workbook behind a chart: the categories down the first
/// column, a column per series, the names of the series in the first row.
/// The same input always gives the same bytes.
pub fn chart_book(categories: &[Label], series: &[Series]) -> Result<ChartBook, Error> {
    if categories.is_empty() || categories.len() > MAX_CATEGORIES {
        return Err(problem(
            "/categories".into(),
            format!("a chart has from 1 to {MAX_CATEGORIES} categories"),
        ));
    }
    if series.is_empty() || series.len() > MAX_SERIES {
        return Err(problem(
            "/series".into(),
            format!("a chart has from 1 to {MAX_SERIES} series"),
        ));
    }
    // Counted before anything is made: each bound alone would leave room
    // for far more cells than a chart has.
    let cells = categories.len() * series.len();
    if cells > MAX_VALUES {
        return Err(problem(
            "/series".into(),
            format!(
                "{} categories times {} series are {cells} values; a chart has up to {MAX_VALUES}",
                categories.len(),
                series.len()
            ),
        ));
    }
    let texts = categories.iter().map(|c| match c {
        Label::Text(t) => t.len(),
        Label::Number(_) => 0,
    });
    let texts: usize = texts.chain(series.iter().map(|s| s.name.len())).sum();
    if texts > MAX_TEXT_BYTES {
        return Err(problem(
            "/categories".into(),
            format!(
                "the categories and the names of the series have {texts} bytes of text; a chart has up to {MAX_TEXT_BYTES}"
            ),
        ));
    }
    for (i, s) in series.iter().enumerate() {
        if s.values.len() > categories.len() {
            return Err(problem(
                format!("/series/{i}/values"),
                format!(
                    "the series has {} values for {} categories",
                    s.values.len(),
                    categories.len()
                ),
            ));
        }
        if let Some(j) = s
            .values
            .iter()
            .position(|v| v.is_some_and(|v| !v.is_finite()))
        {
            return Err(problem(
                format!("/series/{i}/values/{j}"),
                "a value has to be a finite number".into(),
            ));
        }
    }
    if let Some(j) = categories
        .iter()
        .position(|c| matches!(c, Label::Number(n) if !n.is_finite()))
    {
        return Err(problem(
            format!("/categories/{j}"),
            "a category has to be a text or a finite number".into(),
        ));
    }
    let rows = rows(categories, series);
    let book = json!({ "heseb": 1, "sheets": [{ "name": SHEET, "rows": rows }] });
    // The text made here is bounded by the counts above, not by the bound
    // for a description that is handed in.
    let limits = Limits {
        input_bytes: usize::MAX,
        ..Limits::default()
    };
    let rendered = crate::render(&book.to_string(), &limits)?;
    let last = categories.len() + 1;
    let column = |c: usize| col_name(c as u32);
    Ok(ChartBook {
        xlsx: rendered.xlsx,
        categories: format!("{SHEET}!$A$2:$A${last}"),
        names: (0..series.len())
            .map(|i| format!("{SHEET}!${}$1", column(i + 1)))
            .collect(),
        values: (0..series.len())
            .map(|i| format!("{SHEET}!${0}$2:${0}${last}", column(i + 1)))
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cells_a_chart_points_at() {
        let cats = [
            Label::Text("Q1".into()),
            Label::Text("=1+1".into()),
            Label::Number(3.0),
        ];
        let series = [
            Series {
                name: "Sales".into(),
                values: vec![Some(1.5), None, Some(3.0)],
            },
            Series {
                name: "Costs".into(),
                values: vec![Some(1.0)],
            },
        ];
        let book = chart_book(&cats, &series).expect("a workbook");
        assert_eq!(book.categories, "Sheet1!$A$2:$A$4");
        assert_eq!(book.names, ["Sheet1!$B$1", "Sheet1!$C$1"]);
        assert_eq!(book.values, ["Sheet1!$B$2:$B$4", "Sheet1!$C$2:$C$4"]);
        assert!(book.xlsx.starts_with(b"PK"));
        assert_eq!(chart_book(&cats, &series).expect("again"), book);
    }

    #[test]
    fn gaps_at_the_end_of_a_row_are_not_written() {
        let cats = [Label::Number(1.0), Label::Number(2.0), Label::Number(3.0)];
        let s = |values: Vec<Option<f64>>| Series {
            name: "s".into(),
            values,
        };
        let series = [
            s(vec![Some(1.0), None]),
            s(vec![None, None, None]),
            s(vec![Some(2.0)]),
        ];
        let lengths: Vec<usize> = rows(&cats, &series)
            .iter()
            .map(|r| r.as_array().expect("a row").len())
            .collect();
        // The names, then per category what is given and the gaps before it.
        assert_eq!(lengths, [4, 4, 1, 1]);
        // The chart points at the same cells all the same.
        let book = chart_book(&cats, &series).expect("a workbook");
        assert_eq!(book.values[2], "Sheet1!$D$2:$D$4");
    }

    #[test]
    fn what_is_turned_down() {
        let one = [Label::Text("a".into())];
        let s = |values: Vec<Option<f64>>| Series {
            name: "s".into(),
            values,
        };
        assert!(chart_book(&[], &[s(vec![])]).is_err());
        assert!(chart_book(&one, &[]).is_err());
        assert!(chart_book(&one, &[s(vec![Some(1.0), Some(2.0)])]).is_err());
        assert!(chart_book(&one, &[s(vec![Some(f64::NAN)])]).is_err());
        assert!(chart_book(&[Label::Number(f64::INFINITY)], &[s(vec![])]).is_err());
        let many: Vec<Series> = (0..=MAX_SERIES).map(|_| s(vec![])).collect();
        assert!(chart_book(&one, &many).is_err());
        // Each within its bound, but not together.
        let wide: Vec<Series> = (0..MAX_SERIES).map(|_| s(vec![])).collect();
        let cats = |n: usize| vec![Label::Number(1.0); n];
        let most = MAX_VALUES / MAX_SERIES;
        assert!(chart_book(&cats(most), &wide).is_ok());
        let said = chart_book(&cats(most + 1), &wide)
            .map(|_| ())
            .expect_err("too many values");
        assert!(said.to_string().contains("a chart has up to"), "{said}");
        // Texts that a cell can hold each, but not all of them a chart.
        let long = vec![Label::Text("x".repeat(32_000)); MAX_TEXT_BYTES / 32_000 + 1];
        let said = chart_book(&long, &[s(vec![])])
            .map(|_| ())
            .expect_err("too much text");
        assert!(said.to_string().contains("bytes of text"), "{said}");
        // A name that no cell can hold is an error, not a crash.
        let long = Series {
            name: "x".repeat(40_000),
            values: vec![],
        };
        assert!(chart_book(&one, &[long]).is_err());
    }
}
