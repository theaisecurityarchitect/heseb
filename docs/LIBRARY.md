# Heseb as a library

Everything the command line does, the crate `heseb` does with bytes and
strings. It opens no files, and it has no `main`. The command line is a thin
layer around it, in `crates/heseb-cli`.

```toml
[dependencies]
heseb = { git = "https://github.com/theaisecurityarchitect/heseb.git", rev = "<commit>" }
# Only for workbooks with a password:
office-lock = { git = "https://github.com/theaisecurityarchitect/heseb.git", rev = "<commit>" }
```

## A new workbook from JSON

```rust
use heseb::{Files, Handed, Limits};

let limits = Limits::default();
let mut files = Files::new();
files.insert("logo.png", png_bytes);          // names the JSON may use
let mut data: &[u8] = data_json_bytes;        // optional: {"name": [rows...], ...}
let handed = Handed { json: Some(&mut data), tables: vec![] };

let book = heseb::parse_with(&json, handed, &limits)?;
let plan = heseb::plan_workbook_with_files(&book, &files, &limits)?;
let xlsx: Vec<u8> = heseb::render_plan(&plan)?.xlsx;
let warnings = heseb::warnings_json(&plan.warnings);
```

Without data and pictures, `heseb::render(&json, &limits)` does all of this
in one call. It gives a `Rendered { xlsx, warnings, calculated }`.

CSV tables are handed over as bytes as well:
`heseb::csv::table(&bytes, heseb::csv::CsvOptions::default())` gives a table.
It goes into `Handed::tables` with its name.

## Checking without a file

`check` is the same as rendering, just without `render_plan`:
`parse_with` followed by `plan_workbook_with_files` (or `heseb::plan(&json,
&limits)`). The plan says whether every formula was calculated
(`plan.calculated`), and it carries the warnings.

Every error is a `heseb::Error`, and `error.to_json()` gives it in a form
for machines:

```json
{"error": "syntax", "message": "...", "line": 3, "column": 7}
{"error": "invalid", "problems": [{"path": "/sheets/0/rows/2/1", "message": "...", "hint": "..."}]}
{"error": "input", "message": "..."}   // an existing workbook could not be read
{"error": "output", "message": "..."}  // the file could not be written
```

`path` is a JSON Pointer into the input. `hint` is there when Heseb can tell
how to put it right. Warnings have the same form (`warnings_json`).

## An existing workbook

```rust
let done = heseb::edit::edit_with_files(&xlsx, &changes_json, handed, &files, &limits)?;
// done.xlsx, done.warnings, done.changed, done.rows_added, done.restyled,
// done.rows_removed, done.recalculated, done.unchecked, done.kept, done.left_to_excel,
// done.currency
let seen: serde_json::Value = heseb::edit::inspect(&xlsx, &limits)?;
```

Where the changes name their workbook themselves, as in
`"edit": "report.xlsx"`, `heseb::edit::edit_named(&changes_json, handed,
&files, &limits)` takes it from `files`, up to 64 MB. `edit_with_files`
accepts the key too, but changes the bytes it was given.

Encrypted workbooks are opened first with
`office_lock::unlock(&bytes, password)`, and
`office_lock::lock(&xlsx, password)` encrypts the result again
(`office_lock::is_locked` tells which it is). `lock` takes its randomness
from the operating system (`getrandom`).

## Schema and examples, part by part

| Command line | Library |
| --- | --- |
| `heseb schema` | `heseb::schema()`: the whole JSON Schema of a new workbook |
| `heseb schema <part>[,<part>...]` | `heseb::parts::schema_of("chart,table")` |
| `heseb example <part>` | `heseb::parts::example("chart")`: a short workbook as JSON text |
| the names of the parts | `heseb::parts::parts()`: pairs of name and what it is for |
| schema of changes | `heseb::edit::schema()`, or `schema_of("edit")`, `"add"`, `"add-chart"`, `"add-pivot"`, `"layout"` |

An unknown part name gives an error that lists the names, together with the
closest one.

## Limits

`heseb::Limits` bounds each call. Its defaults are given in brackets.

- Size of input: `input_bytes` for the JSON (64 MB), `data_bytes` for data
  handed over (512 MB), `template_bytes` for a description with placeholders
  and its data (32 MB), `picture_bytes` for pictures (256 MB). Each file
  handed over may be at most 64 MB, and there may be at most 4096 of them.
- Existing workbooks: `workbook_bytes` for the file (256 MB), and
  `unpacked_bytes` for all parts unpacked together (2 GB). Both are counted
  while unpacking, not taken from what the file says. A part that is read
  several times counts each time, and so does one that was refused or is damaged; once the
  bound is reached, the call ends with an error.
- Counts: `sheets`, `cells`, `merges`, `tables`, `charts`, `series`,
  `drawings`, `pivots`, `names`, `styles`, `text_bytes`.
- `heseb::embedded::chart_book` takes no `Limits`. A chart has up to 100,000
  categories and 255 series, and together up to 1,048,576 values (categories
  times series) and 16 MB of names and categories that are texts.
- Calculation: `calc_steps` (400 million) always applies. `calc_time` is an
  optional wall-clock bound; without it the same input always gives the same
  bytes.
- `closed`: refuses formulas that reach out of the workbook (`WEBSERVICE`,
  `IMAGE`, links other than to pages, mail and places in the workbook).
  Without it they are allowed, and a warning names them. A workbook that is
  changed is looked through as a whole: with `closed` it is refused as
  `invalid` if it still holds anything that reaches out or runs something,
  with a problem for each; without it there is a warning for each. Their
  messages begin with `the workbook holds`, and their `path` is empty, since
  they are not in the JSON. See
  [EDITING.md](EDITING.md#looking-first).

There is no limit on memory itself. Memory follows from the counts: about
170 bytes per cell when writing, and about twice that with a formula in every
row. A sandbox should still set its own limits for memory and time.

## What the library touches

- **Files:** none. Pictures and data come in as bytes.
- **Network:** none. Formulas such as `WEBSERVICE` are written into the
  file, never run.
- **Environment variables:** none.
- **Clock:** only for `calc_time`, when it is set. The date the file was
  created is fixed, or comes from the JSON.
- **Randomness:** only `office_lock::lock`.
- **Threads:** the writer (`rust_xlsxwriter`) puts together each sheet
  in a scoped thread of its own. All of them have ended before the call
  returns. This happens whenever a new workbook is written. It also happens
  when changes add charts, pivot tables, slicers, shapes, filters or a
  layout, because these are written first as a small workbook and then
  joined in. `inspect` and the other changes use no threads.
- **Panics:** none are expected. Broken input ends in an `Error`. This is
  tested with hostile input and with libFuzzer (see CONTRIBUTING.md).
- No `unsafe` code in Heseb (`forbid`).

## Cargo features

Heseb has no features of its own, so there is nothing to switch off. Its
dependencies already come without their default features. Only what is
needed for writing, ZIP, deflate (`zlib-rs`, pure Rust) and JSON is built.

`office-lock` is a crate of its own. A program that needs no passwords
leaves it out, along with AES, SHA and `getrandom`.
