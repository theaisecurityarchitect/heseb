//! Existing workbooks: read, filled and changed.

use heseb::Limits;
use heseb::book::{Book, CellKind, FormulaKind, ReadLimits};

fn example(name: &str) -> Vec<u8> {
    let path = format!("{}/../../examples/{name}.json", env!("CARGO_MANIFEST_DIR"));
    let json = std::fs::read_to_string(path).expect("an example");
    heseb::render(&json, &Limits::default())
        .unwrap_or_else(|e| panic!("{e}"))
        .xlsx
}

#[test]
fn a_workbook_is_read() {
    let file = example("invoices");
    let mut book = Book::open(&file, &ReadLimits::default()).expect("a workbook");
    assert_eq!(book.kind, heseb::book::BookKind::Workbook);
    assert!(!book.date1904);
    assert!(book.sheets.iter().all(|s| s.cells && s.state == "visible"));
    assert!(!book.strings.is_empty());
    let table = book.tables.first().expect("a table").clone();
    assert!(table.header && !table.columns.is_empty(), "{table:?}");
    let sheet = book.sheet(table.sheet).expect("a sheet");
    assert!(sheet.ordered && sheet.prefix.is_empty());
    // Every cell stands where its span says, and says what it holds.
    let mut formulas = 0;
    for c in &sheet.cells {
        let xml = sheet.slice(c.span);
        assert!(xml.starts_with("<c r=\""), "{xml}");
        assert!(xml.ends_with("</c>") || xml.ends_with("/>"), "{xml}");
        assert!(xml.contains(&format!("r=\"{}\"", heseb::addr::CellRef::new(c.row, c.col))), "{xml}");
        if let Some(f) = &c.formula {
            formulas += 1;
            assert!(sheet.slice(f.span).starts_with("<f"), "{}", sheet.slice(f.span));
            assert!(matches!(f.kind, FormulaKind::Normal | FormulaKind::Array { .. }));
            assert!(!f.text.is_empty());
        }
        if c.kind == CellKind::Shared {
            let i: usize = sheet.slice(c.value.expect("an index")).parse().expect("a number");
            assert!(i < book.strings.len());
        }
    }
    assert!(formulas > 10, "{formulas}");
    // The header of the table reads as the table says.
    let head = sheet.cell(table.range.r1, table.range.c1).expect("the first header");
    let i: usize = sheet.slice(head.value.expect("v")).parse().expect("index");
    assert_eq!(book.strings[i].text, table.columns[0]);
    for r in &sheet.rows {
        assert!(sheet.slice(r.span).starts_with("<row "));
    }
}
