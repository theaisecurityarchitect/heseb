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

/// How far across a cell stands, and how far it is moved in.
fn stands(p: &heseb::Plan, sheet: usize, at: &str) -> (Option<heseb::style::HAlign>, Option<u8>) {
    let at = heseb::addr::CellRef::parse(at).expect("a place");
    let cell = p.sheets[sheet]
        .cells
        .get(&(at.row, at.col))
        .expect("a cell");
    let style = &p.styles[cell.style as usize];
    (style.align.and_then(|a| a.h), style.indent)
}

#[test]
fn headings_stand_like_their_columns() {
    use heseb::style::HAlign::{Center, Left, Right};
    let json = r#"{ "heseb": 1, "sheets": [
      { "name": "T", "tables": [{ "at": "A1", "columns": ["Item", { "name": "Day", "format": "date" }, "Net",
          { "name": "Twice", "formula": "=[@Net]*2" }, { "name": "Own", "header_style": [], "align": "center" }],
          "rows": [["Desk", "2026-01-31", 5, null, 1], ["Lamp", "2026-02-01", 6, null, 2]] },
        { "at": "H1", "filter": false, "columns": ["Net"], "rows": [[1]] }] },
      { "name": "R", "styles": {}, "rows": [
          [{ "value": "Region", "bold": true }, { "value": "Net", "bold": true }, { "value": "Left", "bold": true, "align": "left" }, { "value": "Sum", "bold": true }],
          ["North", 5, 6, { "formula": "=B2*2" }]] },
      { "name": "F", "freeze": "A2", "rows": [["Region", "Net"], ["North", 5]] },
      { "name": "P", "rows": [["Client", "Miller"], ["Net", 5]] }] }"#
        .replace(r#""styles": {}, "#, "")
        .replace(r#""header_style": [], "#, "");
    let p = heseb::plan(&json, &Limits::default()).expect("a plan");
    // Beside the button of the filter there is room for the text.
    assert_eq!(stands(&p, 0, "A1"), (None, None));
    assert_eq!(stands(&p, 0, "B1"), (Some(Right), Some(2)));
    assert_eq!(stands(&p, 0, "C1"), (Some(Right), Some(2)));
    assert_eq!(stands(&p, 0, "D1"), (Some(Right), Some(2)));
    assert_eq!(stands(&p, 0, "E1"), (Some(Center), None));
    assert_eq!(stands(&p, 0, "H1"), (Some(Right), None));
    assert_eq!(stands(&p, 1, "A1"), (None, None));
    assert_eq!(stands(&p, 1, "B1"), (Some(Right), None));
    assert_eq!(stands(&p, 1, "C1"), (Some(Left), None));
    assert_eq!(stands(&p, 1, "D1"), (Some(Right), None));
    assert_eq!(stands(&p, 2, "B1"), (Some(Right), None));
    // A text over a number is not always its heading.
    assert_eq!(stands(&p, 3, "B1"), (None, None));
}

#[test]
fn no_page_cuts_a_chart() {
    let sheet = |at: &str, size: &str, more: &str| {
        let json = format!(
            r#"{{ "heseb": 1, "sheets": [{{ "name": "S", "columns": {{ "A:C": 16 }}, "rows": [["a", 1], ["b", 2]],
            "charts": [{{ "type": "column", "data": "A1:B2", "at": "{at}", {size} }}]{more} }}] }}"#
        );
        let p = heseb::plan(&json, &Limits::default()).expect("a plan");
        let warned = p
            .warnings
            .iter()
            .any(|w| w.message.contains("edge of a page cuts"));
        (p.sheets[0].print.clone(), warned)
    };
    let usual = r#""width": 480, "height": 280"#;
    // It fits as it is.
    let (print, warned) = sheet("A4", usual, "");
    assert_eq!((print, warned), (heseb::build::PlanPrint::default(), false));
    // Too far to the right: the print is made smaller.
    let (print, warned) = sheet("E2", usual, "");
    assert!(!warned);
    assert!(
        print.scale.is_some_and(|s| (60..80).contains(&s)),
        "{print:?}"
    );
    assert!(print.row_breaks.is_empty() && print.column_breaks.is_empty());
    // Across the lower edge: it starts a new page.
    let (print, warned) = sheet("A40", usual, "");
    assert!(!warned);
    assert_eq!((print.scale, &print.row_breaks[..]), (None, &[39u32][..]));
    // Far away the sheet would be too small to read.
    let (print, warned) = sheet("W2", usual, "");
    assert!(!warned);
    assert_eq!(
        (print.scale, &print.column_breaks[..]),
        (None, &[22u32][..])
    );
    // Higher than a page.
    let (print, warned) = sheet("A4", r#""width": 480, "height": 1200"#, "");
    assert!(!warned);
    assert!(print.scale.is_some_and(|s| s < 100), "{print:?}");
    // Nothing helps, or the author has said how it is printed.
    assert!(sheet("A4", r#""width": 480, "height": 3000"#, "").1);
    let (print, warned) = sheet("E2", usual, r#", "print": { "scale": 100 }"#);
    assert!(warned && print.scale == Some(100));
    assert!(!sheet("E2", usual, r#", "print": { "scale": 60 }"#).1);
    assert!(
        !sheet(
            "E2",
            usual,
            r#", "print": { "fit": { "width": 1, "height": 0 } }"#
        )
        .1
    );
    let (print, warned) = sheet(
        "E2",
        usual,
        r#", "print": { "orientation": "landscape", "paper": "a4" }"#,
    );
    assert!(!warned && print.scale.is_none(), "{print:?}");
}

#[test]
fn pages_fall_well_among_several_charts() {
    let look = |charts: &[(&str, u32, u32)], more: &str| {
        let charts: Vec<String> = (charts.iter())
            .map(|(at, w, h)| {
                format!(
                    r#"{{ "type": "column", "data": "A1:B2", "at": "{at}", "width": {w}, "height": {h} }}"#
                )
            })
            .collect();
        let json = format!(
            r#"{{ "heseb": 1, "sheets": [{{ "name": "S", "rows": [["a", 1], ["b", 2]],
            "charts": [{}]{more} }}] }}"#,
            charts.join(",")
        );
        let p = heseb::plan(&json, &Limits::default()).expect("a plan");
        let hint = (p.warnings.iter())
            .find(|w| w.message.contains("edge of a page cuts"))
            .map(|w| w.hint.clone().expect("a hint"));
        (p.sheets[0].print.clone(), hint)
    };
    // The order in which they are given makes no difference.
    for charts in [["A41", "E39"], ["E39", "A41"]] {
        let (print, hint) = look(&charts.map(|at| (at, 250, 280)), "");
        assert_eq!((&print.row_breaks[..], hint), (&[38u32][..], None));
    }
    for charts in [["A41", "A91"], ["A91", "A41"]] {
        let (print, hint) = look(&charts.map(|at| (at, 480, 280)), "");
        assert_eq!(hint, None);
        assert_eq!(print.row_breaks[0], 40, "{print:?}");
        assert!(print.row_breaks.len() == 1, "{print:?}");
    }
    // Two that lie beside each other for a part are higher than a page.
    let (print, hint) = look(&[("A1", 480, 900), ("B40", 480, 280)], "");
    assert!(
        hint.is_none() && print.scale.is_some_and(|s| s > 70),
        "{print:?}"
    );
    // Fitted to one page across, nothing is cut across, whatever the width.
    for width in (1000..2000).step_by(16) {
        let fit = r#", "print": { "paper": "a4", "fit": { "width": 1, "height": 0 } }"#;
        assert_eq!(look(&[("A4", width, 280)], fit).1, None, "{width}");
    }
    // The hint holds: with what it says nothing is cut.
    let (_, hint) = look(&[("A40", 480, 280)], r#", "print": { "scale": 100 }"#);
    assert_eq!(
        hint.as_deref(),
        Some(r#"in "print" say "breaks_after_rows": [39], and leave out "scale""#)
    );
    let (_, hint) = look(
        &[("A40", 480, 280)],
        r#", "print": { "breaks_after_rows": [39] }"#,
    );
    assert_eq!(hint, None);
    let (_, hint) = look(&[("A4", 480, 280)], r#", "print": { "area": "A1:C10" }"#);
    assert!(hint.expect("a hint").contains("\"area\""));
    // At the ends of a sheet there is no page to be cut by.
    for at in ["XFD1", "A199995"] {
        assert_eq!(look(&[(at, 480, 280)], "").1, None, "{at}");
    }
    // Repeated rows that fill a page, and charts all the way down.
    let ats: Vec<String> = (1..=240).map(|i| format!("A{}", i * 800)).collect();
    let far: Vec<(&str, u32, u32)> = ats.iter().map(|a| (a.as_str(), 480, 280)).collect();
    let (_, hint) = look(&far, r#", "print": { "repeat_rows": "1:100" }"#);
    assert!(hint.is_some());
}

#[test]
fn headings_leave_room_for_a_filter_and_keep_an_indent() {
    let json = r#"{ "heseb": 1, "sheets": [
        { "name": "S", "filter": "A1:B3", "rows": [[{ "value": "Region", "bold": true }, { "value": "Net", "bold": true }], ["a", 1], ["b", 2]] },
        { "name": "T", "rows": [[{ "value": "Region", "bold": true }, { "value": "Net", "bold": true, "indent": 1 }], ["a", 1], ["b", 2]] }] }"#;
    let p = heseb::plan(json, &Limits::default()).expect("a plan");
    let look = |si: usize| {
        let s = &p.styles[p.sheets[si].cells[&(0, 1)].style as usize];
        (s.align.and_then(|a| a.h), s.indent)
    };
    assert_eq!(look(0), (Some(heseb::style::HAlign::Right), Some(2)));
    assert_eq!(look(1), (None, Some(1)));
}

#[test]
fn a_wrong_start_says_the_way_out() {
    let first = |json: &str| match heseb::plan(json, &Limits::default()) {
        Err(Error::Invalid(p)) => {
            assert_eq!(p.len(), 1, "{p:?}");
            (
                p[0].path.clone(),
                p[0].message.clone(),
                p[0].hint.clone().unwrap_or_default(),
            )
        }
        other => panic!("{other:?}"),
    };
    // A name that no sheet may have is not proposed.
    let (_, _, hint) = first(r#"{ "heseb": 1, "sheets": { "A/B": { "rows": [[1]] } } }"#);
    assert!(hint.contains("\"Sales\""), "{hint}");
    let (path, message, hint) =
        first(r#"{ "heseb": 1, "sheets": { "Costs": { "rows": [[1]] } } }"#);
    assert_eq!(path, "/sheets");
    assert!(message.contains("expected a list of sheets"), "{message}");
    assert!(
        hint.contains(r#""sheets": [{ "name": "Costs", "rows": ["#),
        "{hint}"
    );
    // What the hint shows can be taken as it is.
    let example = hint.split_once("write ").expect("an example").1;
    heseb::render(
        &format!(r#"{{ "heseb": 1, {example} }}"#),
        &Limits::default(),
    )
    .expect("a workbook");
    for key in ["cells", "add", "tables", "layout"] {
        let (_, message, hint) = first(&format!(r#"{{ "heseb": 1, "{key}": {{ "S": {{}} }} }}"#));
        assert!(
            message.contains(key) && message.contains("changes to a workbook"),
            "{message}"
        );
        assert!(hint.contains(r#""edit": "report.xlsx""#), "{hint}");
    }
    let (path, message, _) = first(r#"{ "heseb": 1, "edit": "a.xlsx", "cells": {} }"#);
    assert_eq!(path, "/edit");
    assert!(message.contains("changes to \"a.xlsx\""), "{message}");
    let file = heseb::render(
        r#"{ "heseb": 1, "sheets": [{ "name": "S" }] }"#,
        &Limits::default(),
    )
    .expect("one");
    let e = heseb::edit::edit(
        &file.xlsx,
        r#"{ "heseb": 1, "sheets": { "S": {} } }"#,
        &Limits::default(),
    );
    assert!(
        e.expect_err("refused")
            .to_string()
            .contains(r#"[{ "copy": "May""#)
    );
}
