//! The plan: what a workbook description comes to before it is written.

use heseb::build::{Content, Plan};
use heseb::formula::Value;
use heseb::{Error, Limits};

fn plan(json: &str) -> Plan {
    match heseb::plan(json, &Limits::default()) {
        Ok(p) => p,
        Err(e) => panic!("{e}"),
    }
}

fn problems(json: &str) -> Vec<String> {
    match heseb::plan(json, &Limits::default()) {
        Ok(_) => panic!("expected problems"),
        Err(Error::Invalid(p)) => p.iter().map(ToString::to_string).collect(),
        Err(e) => panic!("{e}"),
    }
}

fn result(p: &Plan, sheet: usize, cell: &str) -> Value {
    let c = heseb::addr::CellRef::parse(cell).unwrap();
    match &p.sheets[sheet].cells[&(c.row, c.col)].content {
        Content::Formula(f) => f.result.clone().expect("calculated"),
        Content::Number(n) => Value::Num(*n),
        Content::Text(s) => Value::text(s),
        Content::Bool(b) => Value::Bool(*b),
        Content::Spilled(v) => v.clone(),
        other => panic!("{cell}: {other:?}"),
    }
}

#[test]
fn rows_and_formulas() {
    let p = plan(
        r#"{ "heseb": 1, "sheets": [{ "name": "Budget", "rows": [
            ["Item", "Cost"],
            ["Rent", 1200],
            ["Food", 450.5],
            [{ "value": "Total", "bold": true }, { "formula": "=SUM(B2:B3)", "format": "currency" }]
        ] }] }"#,
    );
    assert_eq!(result(&p, 0, "B4"), Value::Num(1650.5));
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    assert!(p.calculated);
    let c = &p.sheets[0].cells[&(3, 1)];
    assert_eq!(
        p.styles[c.style as usize].format.as_deref(),
        Some("\"$\"#,##0.00")
    );
    let Content::Formula(f) = &c.content else {
        panic!()
    };
    assert_eq!(f.text, "SUM(B2:B3)");
}

#[test]
fn text_that_looks_like_a_formula_stays_text() {
    let p = plan(
        r#"{ "heseb": 1, "sheets": [{ "name": "S", "rows": [["=1+1", "=cmd|' /C calc'!A0", "+1", "@x"]] }] }"#,
    );
    assert_eq!(result(&p, 0, "A1"), Value::text("=1+1"));
    assert!(matches!(
        p.sheets[0].cells[&(0, 1)].content,
        Content::Text(_)
    ));
    assert_eq!(p.warnings.len(), 1, "{:?}", p.warnings);
    assert!(p.warnings[0].message.contains("looks like a formula"));
}

#[test]
fn fill_down_and_tables() {
    let p = plan(
        r#"{ "heseb": 1, "sheets": [{ "name": "Sales",
            "rows": [["Qty", "Price", "Sum"], [2, 10], [3, 20], [4, 30]],
            "cells": { "C2:C4": { "formula": "=A2*B2" }, "E1": { "formula": "=SUM(Orders[Total])" } },
            "tables": [{ "name": "Orders", "at": "G1",
                "columns": ["Item", { "name": "Net", "format": "number" },
                    { "name": "Total", "formula": "=[@Net]*1.19", "total": "sum" }],
                "rows": [["A", 100], ["B", 200]] }]
        }] }"#,
    );
    assert_eq!(result(&p, 0, "C2"), Value::Num(20.0));
    assert_eq!(result(&p, 0, "C4"), Value::Num(120.0));
    assert_eq!(result(&p, 0, "I2"), Value::Num(119.0));
    assert_eq!(result(&p, 0, "I4"), Value::Num(357.0));
    assert_eq!(result(&p, 0, "E1"), Value::Num(357.0));
    let t = &p.sheets[0].tables[0];
    assert!(t.totals);
    assert_eq!(
        t.columns[2].formula.as_deref(),
        Some("Orders[[#This Row],[Net]]*1.19")
    );
}

#[test]
fn dates_and_spills() {
    let p = plan(
        r#"{ "heseb": 1, "lang": "de", "now": "2026-03-01", "sheets": [{ "name": "S", "rows": [
            [{ "date": "2026-01-31" }, { "formula": "=A1+1", "format": "date" }, { "formula": "=TODAY()" }],
            [{ "formula": "=SEQUENCE(3)" }]
        ] }] }"#,
    );
    assert_eq!(result(&p, 0, "A1"), Value::Num(46053.0));
    assert_eq!(result(&p, 0, "B1"), Value::Num(46054.0));
    assert_eq!(result(&p, 0, "C1"), Value::Num(46082.0));
    assert_eq!(result(&p, 0, "A4"), Value::Num(3.0));
    let a1 = &p.sheets[0].cells[&(0, 0)];
    assert_eq!(
        p.styles[a1.style as usize].format.as_deref(),
        Some("dd.mm.yyyy")
    );
    let Content::Formula(f) = &p.sheets[0].cells[&(1, 0)].content else {
        panic!()
    };
    assert!(f.dynamic);
    assert_eq!(f.text, "_xlfn.SEQUENCE(3)");
}

#[test]
fn mistakes_are_found() {
    let p = problems(
        r#"{ "heseb": 1, "sheets": [{ "name": "S", "rows": [
            [{ "formula": "=SUMM(A2:A3)" }, { "formula": "=Other!A1" }, { "formula": "=1+" }, { "formula": "=A1;2" }],
            [{ "value": 1, "formula": "=1" }, { "style": "nope" }, { "format": "0.00.00E" }, { "link": "file:///etc/passwd" }]
        ], "cells": { "A1": 5 } }] }"#,
    );
    let all = p.join("\n");
    assert!(
        all.contains("/sheets/0/rows/0/0/formula") || all.contains("/sheets/0/rows/0/0"),
        "{all}"
    );
    assert!(all.contains("SUM"), "{all}");
    assert!(all.contains("Other"), "{all}");
    assert!(all.contains("one content"), "{all}");
    assert!(all.contains("no style named \"nope\""), "{all}");
    assert!(all.contains("not a number format"), "{all}");
    assert!(all.contains("a link starts with"), "{all}");
    assert!(all.contains("already has content"), "{all}");
}

#[test]
fn circles_and_error_results() {
    let p = problems(
        r#"{ "heseb": 1, "sheets": [{ "name": "S", "rows": [[{ "formula": "=B1" }, { "formula": "=A1" }]] }] }"#,
    );
    assert!(p[0].contains("circle"), "{p:?}");
    let p = plan(
        r#"{ "heseb": 1, "sheets": [{ "name": "S", "rows": [[{ "formula": "=1/0" }, { "formula": "=RAND()" }]] }] }"#,
    );
    assert_eq!(p.warnings.len(), 2, "{:?}", p.warnings);
    assert!(p.warnings.iter().any(|w| w.message.contains("#DIV/0!")));
    assert!(!p.calculated);
}

#[test]
fn schema_is_made() {
    let s = heseb::schema();
    let text = serde_json::to_string(&s).unwrap();
    assert!(text.contains("\"Sheet\""));
    assert!(text.len() > 10_000);
}

/// What changes nothing is said, each with its path; what does is not.
#[test]
fn words_without_effect_are_named() {
    let told = |sheet: &str| -> Vec<String> {
        let rows = r#""rows": [["a", 1, 4], ["b", 2, 5]]"#;
        let p = plan(&format!(
            r#"{{ "heseb": 1, "sheets": [{{ "name": "S", {rows}, {sheet} }}] }}"#
        ));
        let idle = p
            .warnings
            .iter()
            .filter(|w| w.message.contains("changes nothing"));
        idle.map(|w| w.path.trim_start_matches("/sheets/0").to_owned())
            .collect()
    };
    let chart = |rest: &str| {
        told(&format!(
            r#""charts": [{{ "at": "F1", "series": [{{ "values": "B1:B2", "categories": "A1:A2" }}], {rest} }}]"#
        ))
    };
    let c = |words: &[&str]| -> Vec<String> {
        words.iter().map(|w| format!("/charts/0/{w}")).collect()
    };
    assert_eq!(
        chart(
            r#""type": "column", "x_axis": { "min": 1, "title": "x" }, "y_axis": { "min": 0 }, "y2_axis": { "title": "z" }, "gap": 50"#
        ),
        c(&["y2_axis", "x_axis/min"])
    );
    assert_eq!(
        chart(r#""type": "pie", "y_axis": { "min": 0 }, "gap": 50"#),
        c(&["y_axis", "gap"])
    );
    assert_eq!(chart(r#""type": "line", "overlap": 50"#), c(&["overlap"]));
    let when = |rest: &str| {
        told(&format!(
            r#""conditional": [{{ "range": "B1:B2", {rest} }}]"#
        ))
    };
    let w = |words: &[&str]| -> Vec<String> {
        words
            .iter()
            .map(|w| format!("/conditional/0/{w}"))
            .collect()
    };
    assert_eq!(
        when(r##""when": "top", "count": 3, "percent": true, "fill": "#ff0000""##),
        w(&[])
    );
    assert_eq!(
        when(
            r##""when": "duplicate", "count": 3, "value": 2, "fill": "#ff0000", "locked": false"##
        ),
        w(&["locked", "value", "count"])
    );
    assert_eq!(when(r#""icons": "3-flags", "reverse": true"#), w(&[]));
    assert_eq!(
        told(r#""validations": [{ "range": "B1", "allow": "any", "error_style": "warning" }]"#),
        ["/validations/0/error_style"]
    );
    assert_eq!(
        told(
            r#""columns": { "A": { "collapsed": true }, "B:C": { "level": 1, "collapsed": true } }"#
        ),
        ["/columns/A/collapsed"]
    );
    let free = r#""cells": { "D1": { "value": 1, "locked": false } }"#;
    assert_eq!(told(free), ["/sheets/0".trim_start_matches("/sheets/0")]);
    assert!(told(&format!(r#"{free}, "protect": true"#)).is_empty());
    let table = |rest: &str| {
        told(&format!(
            r#""tables": [{{ "name": "T", "at": "H1", "columns": ["M", {{ "name": "V", "total": "sum" }}], "rows": [["a", 1]]{rest} }}]"#
        ))
    };
    assert!(table("").is_empty());
    assert_eq!(table(r#", "totals": false"#), ["/tables/0/columns/1/total"]);
}

/// A stock chart has days along its axis, which count, or names.
#[test]
fn a_stock_chart_counts_days_only() {
    let told = |first: &str| {
        let p = plan(&format!(
            r#"{{ "heseb": 1, "sheets": [{{ "name": "S", "rows": [[{first}, 3, 1, 2], [{first}, 4, 2, 3]],
            "charts": [{{ "type": "stock", "at": "F1", "x_axis": {{ "step": 2 }}, "series": [
              {{ "values": "B1:B2", "categories": "A1:A2" }},
              {{ "values": "C1:C2", "categories": "A1:A2" }},
              {{ "values": "D1:D2", "categories": "A1:A2" }}] }}] }}] }}"#
        ));
        p.warnings
            .iter()
            .filter(|w| w.path.ends_with("/step"))
            .count()
    };
    assert_eq!(told(r#"{ "date": "2026-01-05" }"#), 0);
    assert_eq!(told(r#""Monday""#), 1);
}
