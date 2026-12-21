# Heseb

Write Excel workbooks from JSON.

*Heseb* is Egyptian for to count and to reckon. A scribe of accounts was a
*sesh heseb*.

An AI agent, or any other program, describes a workbook as JSON: sheets,
cells, tables, formulas, charts. Heseb checks it, formulas included, says
exactly what is wrong, and writes an XLSX file that people can go on working
with in Excel.

- **Rust only.** A library and a small command line program. No browser, no
  JavaScript, no external program.
- **Few dependencies.**
- **Safe with hostile input.** Nothing in the input is executed. No network, no
  files beyond those handed over, and limits everywhere. The
  [threat model](docs/THREAT-MODEL.md) says what is covered and what is not.

```sh
heseb render budget.json -o budget.xlsx   # write the workbook
heseb check budget.json                   # only check and calculate it
heseb schema                              # the JSON Schema of the format
heseb schema table,chart                  # only what belongs to these parts
heseb example chart                       # a short workbook that shows one
heseb render budget.json --data march.json -o march.xlsx  # with rows from elsewhere
heseb render budget.json --csv costs=costs.csv -o march.xlsx  # or from a table in CSV
heseb render report.json -o report.xlsx --file logo.png   # with a picture
```

```json
{ "heseb": 1, "sheets": [{ "name": "Budget", "rows": [
  ["Item", "Cost"],
  ["Rent", 1200],
  ["Food", 450.5],
  ["Total", { "formula": "=SUM(B2:B3)", "format": "currency" }]
] }] }
```

The format is described in [docs/FORMAT.md](docs/FORMAT.md); there are
workbooks to start from in [examples](examples).

A model that cannot read the whole schema at once, which is long, asks for an
example and the schema of a part. [evals](evals/tasks.json) holds tasks in plain
words to try models with. `python3 -I evals/check.py prepare FOLDER` makes a
folder for each, and `check FOLDER` looks whether the `result.xlsx` a model left
there does what was asked. `selftest` sends right and wrong answers through the
same check.

## Existing workbooks

Heseb also changes workbooks and templates that already exist. The changes
name cells, columns, rows, tables and sheets, and give them new content or new
looks. Sheets can get charts, pictures, shapes, rules, notes and links, and
lose them; their cells can be merged or made a table, and their view, their
protection and the way they are printed can be changed. Everything else in the file stays as it is, and the formulas are
calculated again.

```sh
heseb inspect invoice.xltx                                 # sheets, names, tables
heseb edit invoice.xltx changes.json -o invoice-0042.xlsx  # change
heseb schema edit                                          # the JSON Schema of the changes
heseb schema add                                           # that of pictures, rules and notes to add
heseb schema add-chart                                     # that of charts
heseb schema add-pivot                                     # that of pivot tables and slicers
heseb schema layout                                        # that of merged cells, tables, view and print
```

```json
{ "heseb": 1,
  "cells": { "Invoice": { "B1": { "date": "2026-12-18" }, "B3": 20, "C4": { "formula": "=C3*10" } } },
  "names": { "TaxRate": 0.07 } }
```

See [docs/EDITING.md](docs/EDITING.md), also for what is left to Excel.

## As a library

```rust
let json = std::fs::read_to_string("budget.json")?;
let rendered = heseb::render(&json, &heseb::Limits::default())?;
std::fs::write("budget.xlsx", &rendered.xlsx)?;
```

`heseb::edit::edit` changes an existing workbook, given as bytes, and
`heseb::edit::inspect` says what it holds. `heseb::plan` checks and calculates without writing a file. Pictures are
handed over in a `heseb::Files` (`render_with_files`); the library itself
opens no files. [docs/LIBRARY.md](docs/LIBRARY.md) describes the whole interface, its limits and what it touches.

Programs that write Word documents or slides can ask for the small workbook
that holds the numbers of a chart, and for the cells the chart points at:

```rust
use heseb::embedded::{Label, Series, chart_book};
let book = chart_book(
    &[Label::Text("Q1".into()), Label::Text("Q2".into())],
    &[Series { name: "Sales".into(), values: vec![Some(10.0), Some(12.5)] }],
)?;
// book.xlsx, book.categories == "Sheet1!$A$2:$A$3", book.values[0] == "Sheet1!$B$2:$B$3"
```

Heseb is young. What works is ticked in the [roadmap](docs/ROADMAP.md).

## Contributing and security

Issues and pull requests are welcome; [CONTRIBUTING.md](CONTRIBUTING.md) says
how. Vulnerabilities are reported privately, as [SECURITY.md](SECURITY.md)
says, and the [threat model](docs/THREAT-MODEL.md) is public with the code.

## License

MIT or Apache-2.0, at your choice. See [NOTICE](NOTICE) for code that came
from elsewhere.
