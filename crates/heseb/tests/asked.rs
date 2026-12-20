//! Formulas with the results Excel itself gave them.
//!
//! Each line of the files in `tests/excel` is a formula and, after tabs, the
//! cells it fills in Excel 16 for Mac, rows parted by `;`. They were
//! made by writing a workbook with Heseb, having Excel calculate and save it,
//! and reading the stored results.

use std::sync::Arc;

use heseb::addr::CellRef;
use heseb::formula::engine::{Engine, Outcome};
use heseb::formula::{ErrKind, Value, parse};

fn same(got: &Value, want: &str) -> bool {
    match got {
        Value::Num(n) => want
            .parse::<f64>()
            .is_ok_and(|w| (n - w).abs() <= 1e-9 * w.abs().max(1e-3)),
        Value::Text(t) => {
            serde_json::from_str::<String>(want).is_ok_and(|w| w == **t)
                || (t.is_empty() && want.is_empty())
        }
        Value::Bool(b) => want == if *b { "true" } else { "false" },
        // Excel stores #CALC! as #VALUE! in the cells of a file.
        Value::Err(e) => want == e.to_string() || (*e == ErrKind::Calc && want == "#VALUE!"),
        Value::Empty => want.is_empty() || want == "\"\"",
        _ => false,
    }
}

/// The sheet `D` that some of the formulas read.
fn data(eng: &mut Engine) {
    let d = eng.add_sheet("D");
    let doc: serde_json::Value = serde_json::from_str(include_str!("excel/data.json")).unwrap();
    for (at, v) in doc["sheets"][0]["cells"].as_object().unwrap() {
        let at = CellRef::parse(at).unwrap();
        if let Some(f) = v.get("formula") {
            let expr = parse(f.as_str().unwrap()).unwrap();
            eng.set_formula(d, at, Arc::new(expr), None);
        } else if let Some(t) = v.as_str() {
            eng.set_value(d, at, Value::text(t));
        } else {
            eng.set_value(d, at, Value::Num(v.as_f64().unwrap()));
        }
    }
}

fn check(lines: &str) {
    check_as(lines, false);
}

/// Where days are counted from 1904 only the first cell of a result is kept.
fn check_as(lines: &str, from_1904: bool) {
    let mut wrong = Vec::new();
    let mut count = 0;
    for line in lines.lines() {
        let mut parts = line.split('\t');
        let formula = parts.next().unwrap();
        let mut eng = Engine::new();
        eng.add_sheet("S");
        let expr = parse(formula).unwrap_or_else(|e| panic!("{formula}: {e:?}"));
        data(&mut eng);
        eng.from_1904 = from_1904;
        let asked = eng.formulas.len();
        eng.set_formula(0, CellRef::parse("A1").unwrap(), Arc::new(expr), None);
        eng.calculate();
        count += 1;
        if let Outcome::Unknown(why) = &eng.formulas[asked].outcome {
            wrong.push(format!("{formula}: left open, {why}"));
            continue;
        }
        let (mut row, mut col) = (0, 0);
        for want in parts {
            if want == ";" {
                (row, col) = (row + 1, 0);
                continue;
            }
            let got = eng.sheets[0]
                .slot(row, col)
                .map_or(Value::Empty, |s| s.value.clone());
            if !same(&got, want) {
                wrong.push(format!("{formula}: {got:?} for {want} at {row}, {col}"));
            }
            col += 1;
        }
    }
    assert!(count > 0);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn forecasts_are_those_of_excel() {
    check(include_str!("excel/forecasts.tsv"));
}

#[test]
fn groups_are_those_of_excel() {
    check(include_str!("excel/groups.tsv"));
}

#[test]
fn arrays_are_those_of_excel() {
    check(include_str!("excel/arrays.tsv"));
}

/// Every function with many kinds of arguments, a part of 26,000 formulas.
#[test]
fn every_function_is_that_of_excel() {
    check(include_str!("excel/every.tsv"));
}

/// Questions asked about one thing each, such as what `INT` does with what
/// rounding leaves, and regular expressions.
#[test]
fn single_questions_are_answered_as_excel_does() {
    check(include_str!("excel/asked.tsv"));
}

/// Formulas with days in a workbook that counts them from 1904.
#[test]
fn days_from_1904_are_those_of_excel() {
    check_as(include_str!("excel/from1904.tsv"), true);
}
