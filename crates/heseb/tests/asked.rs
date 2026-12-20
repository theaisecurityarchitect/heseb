//! Formulas with the results Excel itself gave them.
//!
//! Each line of the files in `tests/excel` is a formula and, after tabs, the
//! cells it fills in Excel 16 for Mac, rows parted by `;`. They were
//! made by writing a workbook with Heseb, having Excel calculate and save it,
//! and reading the stored results.

use std::sync::Arc;

use heseb::addr::CellRef;
use heseb::formula::engine::{Engine, Outcome};
use heseb::formula::{Value, parse};

fn same(got: &Value, want: &str) -> bool {
    match got {
        Value::Num(n) => want
            .parse::<f64>()
            .is_ok_and(|w| (n - w).abs() <= 1e-9 * w.abs().max(1e-3)),
        Value::Text(t) => serde_json::from_str::<String>(want).is_ok_and(|w| w == **t),
        Value::Bool(b) => want == if *b { "true" } else { "false" },
        Value::Err(e) => want == e.to_string(),
        Value::Empty => want.is_empty() || want == "\"\"",
        _ => false,
    }
}

fn check(lines: &str) {
    let mut wrong = Vec::new();
    let mut count = 0;
    for line in lines.lines() {
        let mut parts = line.split('\t');
        let formula = parts.next().unwrap();
        let mut eng = Engine::new();
        eng.add_sheet("S");
        let expr = parse(formula).unwrap_or_else(|e| panic!("{formula}: {e:?}"));
        eng.set_formula(0, CellRef::parse("A1").unwrap(), Arc::new(expr), None);
        eng.calculate();
        count += 1;
        if let Outcome::Unknown(why) = &eng.formulas[0].outcome {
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
