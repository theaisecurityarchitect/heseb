//! Rows taken out of sheets and tables of an existing workbook, and rows put
//! in between others. Files made this way were opened in Excel, with
//! `tools/excel/open.py`: it calculated the same.

use std::collections::BTreeMap;
use std::io::Read;

use heseb::book::{Book, CellKind, ReadLimits};
use heseb::edit::{Edited, edit};
use heseb::{Error, Limits, Problem};
use serde_json::{Value, json};

fn parts(bytes: &[u8]) -> BTreeMap<String, String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("a zip archive");
    let mut out = BTreeMap::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).expect("an entry");
        let mut data = Vec::new();
        f.read_to_end(&mut data).expect("content");
        let name = f.name().expect("a name").into_owned();
        out.insert(name, String::from_utf8_lossy(&data).into_owned());
    }
    out
}

fn render(doc: &Value) -> Vec<u8> {
    heseb::render(&doc.to_string(), &Limits::default())
        .unwrap_or_else(|e| panic!("{e}"))
        .xlsx
}

fn done(file: &[u8], change: &Value) -> Edited {
    edit(file, &change.to_string(), &Limits::default()).unwrap_or_else(|e| panic!("{e}"))
}

fn refused(file: &[u8], change: &Value) -> Vec<Problem> {
    match edit(file, &change.to_string(), &Limits::default()) {
        Err(Error::Invalid(p)) => p,
        Err(e) => panic!("{e}"),
        Ok(_) => panic!("{change} was done"),
    }
}

/// The names of the sheets and the formulas and values in their cells.
fn read(xlsx: &[u8]) -> Vec<(String, BTreeMap<String, String>)> {
    let mut book = Book::open(xlsx, &ReadLimits::default()).expect("a workbook");
    (0..book.sheets.len())
        .map(|i| {
            let sheet = book.sheet(i).expect("a sheet");
            let cells = sheet.cells.iter().map(|c| {
                let v = c.value.map_or("", |v| sheet.slice(v)).to_owned();
                let v = match c.kind {
                    CellKind::Shared => book.strings[v.parse::<usize>().expect("a number")]
                        .text
                        .to_string(),
                    CellKind::Inline => c.inline.as_deref().unwrap_or_default().to_owned(),
                    _ => v,
                };
                let f = c.formula.as_ref().map(|f| format!("={} -> ", f.text));
                (
                    heseb::addr::CellRef::new(c.row, c.col).to_string(),
                    format!("{}{v}", f.unwrap_or_default()),
                )
            });
            (book.sheets[i].name.clone(), cells.collect())
        })
        .collect()
}

fn book() -> Vec<u8> {
    render(&json!({
     "heseb": 1,
     "names": {
      "Rate": 0.19,
      "Total": "=May!$B$14",
      "Items": "=May!$A$6:$A$9"
     },
     "sheets": [
      {
       "name": "May",
       "tables": [
        {
         "at": "A5",
         "name": "Sales",
         "columns": [
          "Item",
          "Amount",
          {
           "name": "Gross",
           "formula": "=[@Amount]*(1+Rate)"
          }
         ],
         "rows": [
          [
           "Desk",
           320
          ],
          [
           "Chair",
           140
          ],
          [
           "Lamp",
           60
          ],
          [
           "Desk",
           80
          ]
         ]
        }
       ],
       "cells": {
        "A1": "Report",
        "A2": {
         "value": "wide",
         "bold": true,
         "fill": "#FFEE00"
        },
        "B2": 7,
        "B3": {
         "value": 8,
         "note": "gone"
        },
        "A11": "Sum",
        "B11": {
         "formula": "=SUM(B6:B9)"
        },
        "A12": "Sum2",
        "B12": {
         "formula": "=SUM(Sales[Amount])+B2"
        },
        "B13": {
         "formula": "=B8*2"
        },
        "B14": {
         "formula": "=SUM(B11:B13)"
        },
        "A16": "link",
        "A17": {
         "value": "go",
         "link": "#May!A12"
        },
        "B17": {
         "value": 1,
         "comment": "hm"
        },
        "A18": {
         "value": "m"
        }
       },
       "merge": [
        "A18:C20"
       ],
       "charts": [
        {
         "type": "column",
         "at": "F2",
         "title": "Sales",
         "series": [
          {
           "name": "Amount",
           "values": "Sales[Amount]",
           "categories": "Sales[Item]"
          }
         ]
        }
       ],
       "validations": [
        {
         "range": "A6:A9",
         "allow": "list",
         "source": "Lists!A1:A3"
        },
        {
         "range": "B17:B17",
         "allow": "whole",
         "min": 0,
         "max": 9
        }
       ],
       "conditional": [
        {
         "range": "B6:B9",
         "formula": "=B6>$B$14/4",
         "bold": true
        }
       ],
       "print": {
        "area": "A1:D20"
       }
      },
      {
       "name": "Lists",
       "rows": [
        [
         "Desk",
         1
        ],
        [
         "Chair",
         2
        ],
        [
         "Lamp",
         3
        ]
       ]
      },
      {
       "name": "Other",
       "rows": [
        [
         "Sum",
         {
          "formula": "=May!B14+Total"
         }
        ],
        [
         "Row",
         {
          "formula": "=ROW(May!B14)"
         }
        ],
        [
         "One",
         {
          "formula": "=May!B9"
         }
        ],
        [
         "Cnt",
         {
          "formula": "=ROWS(Sales[Item])"
         }
        ],
        [
         "Lk",
         {
          "formula": "=SUM(Lists!B1:B3)"
         }
        ]
       ]
      }
     ]
    }))
}

/// The cells of a sheet, by place.
fn cells(xlsx: &[u8], sheet: &str) -> BTreeMap<String, String> {
    let all = read(xlsx);
    let found = all.into_iter().find(|s| s.0 == sheet);
    found.expect("the sheet").1
}

#[track_caller]
fn has(all: &str, wanted: &[&str]) {
    for w in wanted {
        assert!(all.contains(w), "no {w} in {all}");
    }
}

#[track_caller]
fn hasnt(all: &str, wanted: &[&str]) {
    for w in wanted {
        assert!(!all.contains(w), "{w} in {all}");
    }
}

#[test]
fn rows_go_and_come_with_all_that_names_them() {
    let d = done(
        &book(),
        &json!({"heseb": 1,
            "tables": {"Sales": {"add": [["Sofa", 900], ["Bed", 700], ["Cup", 1]], "before": {"Item": "Lamp"}, "remove": [2]}},
            "rows": {
                "May": [{"remove": "1:2"}, {"insert": 3, "before": 19, "like": 2}, {"remove": "12"}],
                "Other": [{"insert": [{"B": "new"}], "before": 1}, {"remove": 3}],
                "Lists": [{"remove": 1}]
            }
        }),
    );
    assert_eq!((d.rows_added, d.rows_removed), (7, 6));
    let may = cells(&d.xlsx, "May");
    let items: Vec<&str> = (4..10).map(|r| may[&format!("A{r}")].as_str()).collect();
    assert_eq!(items, ["Desk", "Sofa", "Bed", "Cup", "Lamp", "Desk"]);
    assert_eq!(may["B11"], "=SUM(B4:B9) -> 2061");
    assert_eq!(may["B12"], "=B8*2 -> 120");
    assert_eq!(may["B13"], "=SUM(B11:B12) -> 2181");
    assert!(may["C5"].ends_with("-> 1071"), "{}", may["C5"]);
    let other = cells(&d.xlsx, "Other");
    assert_eq!(other["B1"], "new");
    assert_eq!(other["B2"], "=May!B13+Total -> 4362");
    assert_eq!(other["B3"], "=ROW(May!B13) -> 13");
    assert_eq!(other["B4"], "=ROWS(Sales[Item]) -> 6");
    assert_eq!(other["B5"], "=SUM(Lists!B1:B2) -> 5");
    let p = parts(&d.xlsx);
    let sheet = &p["xl/worksheets/sheet1.xml"];
    has(
        sheet,
        &[
            "<mergeCell ref=\"A17:C22\"/>",
            "sqref=\"B4:B9\"",
            "<formula>B4&gt;$B$13/4</formula>",
            "<formula1>Lists!A1:A2</formula1>",
            // It led to a row that is gone.
            "location=\"May!A12\"",
            "<row r=\"18\"",
        ],
    );
    has(
        &p["xl/workbook.xml"],
        &["May!$A$4:$A$9", "May!$A$1:$D$22", "May!$B$13"],
    );
    has(
        &p["xl/charts/chart1.xml"],
        &["May!$A$4:$A$9", "May!$B$4:$B$9"],
    );
    has(&p["xl/tables/table1.xml"], &["ref=\"A3:C9\""]);
    has(&p["xl/comments1.xml"], &["ref=\"B1\"", "ref=\"B16\""]);
    // A box cannot begin above the sheet.
    has(
        &p["xl/drawings/vmlDrawing1.vml"],
        &["2, 15, 0, 10, 4, 9, 4, 4", "<x:Row>15<"],
    );
}

#[test]
fn what_stands_in_the_rows_goes_with_them() {
    let d = done(
        &book(),
        &json!({"heseb": 1, "rows": {"May": [{"remove": 3}, {"remove": "16:20"}]}}),
    );
    let p = parts(&d.xlsx);
    let sheet = &p["xl/worksheets/sheet1.xml"];
    hasnt(sheet, &["mergeCell", "hyperlink", "sqref=\"B17\""]);
    has(sheet, &["<dataValidations count=\"1\">"]);
    hasnt(&p["xl/comments1.xml"], &["<comment "]);
    hasnt(&p["xl/drawings/vmlDrawing1.vml"], &["<v:shape "]);
    has(&p["xl/workbook.xml"], &["May!$A$1:$D$14"]);
    // Without one cell of the print area there is none.
    let file = render(
        &json!({"heseb": 1, "sheets": [{"name": "A", "rows": [[1], [2], [3]], "print": {"area": "A2:A3"}}]}),
    );
    let d = done(
        &file,
        &json!({"heseb": 1, "rows": {"A": [{"remove": "2:9"}]}}),
    );
    hasnt(&parts(&d.xlsx)["xl/workbook.xml"], &["definedName"]);
    assert_eq!(cells(&d.xlsx, "A").len(), 1);
}

#[test]
fn a_rule_begins_with_the_first_row_that_is_left() {
    let change = json!({"heseb": 1, "cells": {"Other": {"B3": 0}},
        "tables": {"Sales": {"remove": [{"Item": "Desk"}], "add": [["Sofa", 900], {"Item": "Bed", "Amount": 700}], "before": 1}}});
    let d = done(&book(), &change);
    let p = parts(&d.xlsx);
    has(
        &p["xl/worksheets/sheet1.xml"],
        &["sqref=\"B6:B9\"", "<formula>B6&gt;$B$14/4</formula>"],
    );
    has(&p["xl/charts/chart1.xml"], &["May!$B$6:$B$9"]);
    let may = cells(&d.xlsx, "May");
    assert_eq!(may["A6"], "Sofa");
    assert_eq!(may["A8"], "Chair");
    assert_eq!(may["B11"], "=SUM(B6:B9) -> 1800");
    assert_eq!(may["B13"], "=B9*2 -> 120");
}

#[test]
fn a_table_keeps_an_empty_row() {
    let base = json!({"heseb": 1, "cells": {"Other": {"B3": 0}, "May": {"B13": 9}},
        "tables": {"Sales": {"remove": ["1:4"]}}});
    let d = done(&book(), &base);
    let may = cells(&d.xlsx, "May");
    assert!(!may.contains_key("A6") || may["A6"].is_empty());
    assert!(may["C6"].ends_with("-> 0"), "{}", may["C6"]);
    assert_eq!(may["B8"], "=SUM(B6:B6) -> 0");
    assert_eq!(may["B9"], "=SUM(Sales[Amount])+B2 -> 7");
    has(&parts(&d.xlsx)["xl/tables/table1.xml"], &["ref=\"A5:C6\""]);
    // New rows begin in it.
    let mut change = base;
    change["tables"]["Sales"]["add"] = json!([["Sofa", 900], ["Bed", 700], ["Cup", 1]]);
    let d = done(&book(), &change);
    let may = cells(&d.xlsx, "May");
    assert_eq!((may["A6"].as_str(), may["A8"].as_str()), ("Sofa", "Cup"));
    assert_eq!(may["B10"], "=SUM(B6:B8) -> 1601");
    has(&parts(&d.xlsx)["xl/tables/table1.xml"], &["ref=\"A5:C8\""]);
}

#[test]
fn formulas_of_new_rows_name_the_file_as_it_is() {
    let d = done(
        &book(),
        &json!({"heseb": 1,
            "tables": {"Sales": {"before": 2, "add": [{"Item": "x", "Amount": {"formula": "=LEN([@Item])*B2+B9"}}]}},
            "rows": {"May": [{"insert": [["a", {"formula": "=B14+B2"}]], "before": 16}]}
        }),
    );
    let may = cells(&d.xlsx, "May");
    assert_eq!(may["B7"], "=LEN(Sales[[#This Row],[Item]])*B2+B10 -> 87");
    assert_eq!(may["B17"], "=B15+B2 -> 1508");
}

#[test]
fn rows_are_repeated_next_to_others() {
    let d = done(
        &book(),
        &json!({"heseb": 1, "data": {"l": [{"n": "a"}, {"n": "b"}]},
            "rows": {"Lists": [{"at": 2, "in": "l"}, {"remove": 1}, {"insert": [["z"]], "before": 3}]}}),
    );
    let lists = cells(&d.xlsx, "Lists");
    let a: Vec<&str> = (1..5).map(|r| lists[&format!("A{r}")].as_str()).collect();
    assert_eq!(a, ["Chair", "Chair", "z", "Lamp"]);
    assert_eq!(cells(&d.xlsx, "Other")["B5"], "=SUM(Lists!B1:B4) -> 7");
}

#[test]
fn rows_that_cannot_go_or_come_are_named() {
    let file = book();
    let wrong = [
        (
            json!({"rows": {"May": [{"remove": 5}]}}),
            "the header or the totals",
        ),
        (
            json!({"rows": {"May": [{"remove": "6:9"}]}}),
            "all the data of the table",
        ),
        (
            json!({"rows": {"May": [{"insert": 1, "before": 7}]}}),
            "cut through the table",
        ),
        (
            json!({"rows": {"May": [{"insert": 1, "before": 2}, {"insert": 1, "before": 2}]}}),
            "above row 2 twice",
        ),
        (
            json!({"rows": {"May": [{"insert": 1, "after": 2}]}}),
            "unknown property \"after\"",
        ),
        (
            json!({"rows": {"May": [{"insert": 1}]}}),
            "need the property \"before\"",
        ),
        (
            json!({"rows": {"May": [{"insert": 0, "before": 1}]}}),
            "how many rows",
        ),
        (
            json!({"rows": {"May": [{"remove": 2, "before": 3}]}}),
            "does not go with \"remove\"",
        ),
        (
            json!({"rows": {"May": [{"remove": "B2"}]}}),
            "does not name rows",
        ),
        (
            json!({"rows": {"May": [{"remove": 14}]}}),
            "name(s) stand only for",
        ),
        (
            json!({"rows": {"Lists": [{"remove": "1:3"}]}}),
            "of rules, charts, tables",
        ),
        (json!({"rows": {"Lists": [{"remove": "1:3"}]}}), "Other!B5"),
        (
            json!({"rows": {"Other": [{"insert": 1_048_575, "before": 1}]}}),
            "no room for more rows",
        ),
        (
            json!({"rows": {"Other": [{"insert": 9, "before": 1_048_570}]}}),
            "would end below row",
        ),
        (
            json!({"rows": {"Nope": [{"remove": 1}]}}),
            "no sheet \"Nope\"",
        ),
        (
            json!({"rows": {"May": [{"remove": 3}]}, "cells": {"May": {"A3": 1}}}),
            "row 3 is taken out",
        ),
        (
            json!({"tables": {"Sales": {"remove": [5]}}}),
            "has 4 row(s) of data, not 5",
        ),
        (
            json!({"tables": {"Sales": {"remove": [{"Item": "desk"}]}}}),
            "that holds this",
        ),
        (
            json!({"tables": {"Sales": {"remove": [{"Itm": 1}]}}}),
            "no column \"Itm\"",
        ),
        (
            json!({"tables": {"Sales": {"before": 1}}}),
            "belongs to rows that are added",
        ),
        (json!({"tables": {"Sales": {"remove": [4]}}}), "Other!B3"),
    ];
    for (mut change, message) in wrong {
        change["heseb"] = json!(1);
        let p = refused(&file, &change);
        assert!(
            p.iter().any(|p| p.message.contains(message)),
            "{change}: {p:?}"
        );
    }
    // What stands beside a table would go as well.
    let file = done(
        &file,
        &json!({"heseb": 1, "cells": {"May": {"E7": "side"}}}),
    )
    .xlsx;
    let p = refused(
        &file,
        &json!({"heseb": 1, "tables": {"Sales": {"remove": [2]}}}),
    );
    assert!(p[0].message.contains("E7 beside it"), "{p:?}");
    done(
        &file,
        &json!({"heseb": 1, "rows": {"May": [{"remove": 7}]}}),
    );
    let d = done(
        &file,
        &json!({"heseb": 1, "tables": {"Sales": {"add": [["x", 1]], "before": 3}}}),
    );
    assert_eq!(cells(&d.xlsx, "May")["E7"], "side");
}

#[test]
fn formulas_that_fill_cells_and_pivot_tables_stay_whole() {
    let file = render(&json!({"heseb": 1, "sheets": [
        {"name": "A", "rows": [["k", "v"], ["a", 1], ["b", 2]], "cells": {"D3": {"formula": "=SEQUENCE(3)"}}},
        {"name": "P", "pivots": [{"at": "A3", "source": "A!A1:B3", "rows": ["k"], "values": ["v"]}]}
    ]}));
    let cases = [
        (json!({"A": [{"remove": 4}]}), "some of the cells D3:D5"),
        (
            json!({"A": [{"insert": 1, "before": 5}]}),
            "cut through the cells D3:D5",
        ),
        (json!({"P": [{"remove": 4}]}), "a part of the pivot table"),
        (
            json!({"P": [{"insert": 1, "before": 5}]}),
            "cut through the pivot table",
        ),
    ];
    for (rows, message) in cases {
        let p = refused(&file, &json!({"heseb": 1, "rows": rows}));
        assert!(
            p.iter().any(|p| p.message.contains(message)),
            "{rows}: {p:?}"
        );
    }
    let d = done(
        &file,
        &json!({"heseb": 1, "rows": {"A": [{"remove": "4:5"}, {"remove": 3}], "P": [{"insert": 2, "before": 1}]}}),
    );
    assert!(!cells(&d.xlsx, "A").keys().any(|k| k.starts_with('D')));
    has(
        &parts(&d.xlsx)["xl/pivotTables/pivotTable1.xml"],
        &["ref=\"A5:B8\""],
    );
}
