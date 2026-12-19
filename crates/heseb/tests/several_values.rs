//! Ranges that reach beyond the filled cells, formulas written plainly, and
//! other things that were wrong until Heseb was compared with results that
//! Excel had stored. The data here is made up for the tests.

use std::sync::Arc;

use heseb::addr::CellRef;
use heseb::formula::engine::{Engine, Outcome};
use heseb::formula::{Value, parse};

/// Calculates a formula beside A1:A4 = 3, blank, 5, "x" and B1:B4 = 1..4.
/// `None` is what is left to Excel.
fn value(formula: &str) -> Option<Value> {
    let mut eng = Engine::new();
    eng.add_sheet("S");
    for (at, v) in [
        ("A1", Value::Num(3.0)),
        ("A3", Value::Num(5.0)),
        ("A4", Value::text("x")),
        ("B1", Value::Num(1.0)),
        ("B2", Value::Num(2.0)),
        ("B3", Value::Num(3.0)),
        ("B4", Value::Num(4.0)),
    ] {
        eng.set_value(0, CellRef::parse(at).unwrap(), v);
    }
    let at = CellRef::parse("H9").unwrap();
    let expr = parse(formula).unwrap_or_else(|e| panic!("{formula}: {e:?}"));
    eng.set_formula(0, at, Arc::new(expr), None);
    eng.calculate();
    let known = !matches!(eng.formulas[0].outcome, Outcome::Unknown(_));
    known.then(|| eng.sheets[0].slot(at.row, at.col).unwrap().value.clone())
}

fn shows(formula: &str, want: &str) {
    let got = match value(formula) {
        None => "left to Excel".to_owned(),
        Some(Value::Num(n)) => n.to_string(),
        Some(Value::Text(t)) => t.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Err(e)) => e.as_str().to_owned(),
        Some(other) => format!("{other:?}"),
    };
    assert_eq!(got, want, "{formula}");
}

/// The values of a formula, row by row.
fn all(formula: &str, want: &str) {
    shows(
        &format!("TEXTJOIN(\"|\",FALSE,IFERROR({formula},\"!\"))"),
        want,
    );
}

#[test]
fn ranges_keep_their_empty_end() {
    shows("ROWS(A1:A9)", "9");
    shows("ROWS(VSTACK(A1:A6,B1:B6))", "12");
    shows("ROWS(A:A)", "1048576");
    all("VSTACK(B3:B5,7)", "3|4||7");
    all("TAKE(B1:B6,-3)", "4||");
    all("DROP(B1:B6,3)", "4||");
    shows("INDEX(VSTACK(B1:B900,\"end\"),901)", "end");
    shows("SUM(ROW(B1:B2000))", "2001000");
    shows("SUM((B1:B5000=\"\")*1)", "4996");
    shows("SUMPRODUCT((A:A=\"\")*1)", "1048573");
    shows("COUNTA(TOCOL(A1:A40,1))", "3");
    shows("XMATCH(\"\",A1:A9&\"\")", "2");
}

#[test]
fn ranges_without_their_empty_ends() {
    shows("ROWS(B1:.B99)", "4");
    shows("ROWS(TRIMRANGE(B1:B99))", "4");
    shows("SUM(B.:.B)", "10");
    all("A1:.A20", "3||5|x");
}

#[test]
fn stacks_are_not_filled_up() {
    all("HSTACK({1;2},9)", "1|9|2|!");
    all("VSTACK({1,2},9)", "1|2|9|!");
}

#[test]
fn lambdas_begin_with_what_they_have() {
    shows("REDUCE(,{2,3,4},LAMBDA(a,b,a*b))", "24");
    all("SCAN(0,{2,3,4},LAMBDA(a,b,a+b))", "2|5|9");
}

#[test]
fn limits_of_a_frequency_keep_their_order() {
    all("FREQUENCY({1,2,3,4,5,6},{4,2})", "2|2|2");
}

#[test]
fn numbers_are_the_same_to_fifteen_digits() {
    shows("0.1+0.2=0.3", "true");
    shows("1000000000000001=1000000000000002", "true");
    shows("100000000000001=100000000000002", "false");
}

#[test]
fn texts_that_say_a_number() {
    shows("\"1/2\"+0", "left to Excel");
    shows("\"1 1/2\"+0", "1.5");
    shows("DATEVALUE(\"March 5, 2024\")", "45356");
    shows("TIMEVALUE(\"6:30 PM\")", "0.7708333333333334");
    shows("\"12%\"*100", "12");
    shows("\"soon\"+1", "#VALUE!");
}

#[test]
fn expressions_for_one_place() {
    shows("SINGLE(B9:B12)", "0");
    shows("@B1:B4", "#VALUE!");
}

#[test]
fn searches_in_whole_columns() {
    shows("MATCH(4,B:B,0)", "4");
    shows("XLOOKUP(\"x\",A:A,B:B)", "4");
    shows("XLOOKUP(99,B:B,A:A,\"none\")", "none");
    shows("XLOOKUP(1,B1:B4,A1:A3)", "#VALUE!");
    all("INDEX(B1:B4,{4;1})", "4|1");
}

#[test]
fn numbers_in_formats() {
    shows("TEXT(0.75,\"# #/#\")", "3/4");
    shows("TEXT(-1.5,\"[h]:mm\")", "#VALUE!");
    shows("TEXT(2/3,\"General\")", "0.666666667");
    shows("TEXT(PI(),\"@\")", "left to Excel");
    shows("TEXT(TRUE,\"0;0;0;<@>\")", "<TRUE>");
}
