# Changing existing workbooks

Heseb can take a workbook or a template that already exists, give some of
its cells new content, and write it again. What the changes do not name
stays as it is, byte for byte: looks, column widths, charts, pictures,
macros, and every part Heseb does not know.

```
heseb inspect invoice.xltx
heseb edit invoice.xltx changes.json -o invoice-0042.xlsx
heseb schema edit
```

As a library: `heseb::edit::inspect(&bytes, &limits)` and
`heseb::edit::edit(&bytes, json, &limits)`. Both work on bytes in memory,
read no other files and never use the network.

## Looking first

`inspect` prints what a workbook holds, as JSON: the kind of file, every
sheet with the range in use and the number of cells and formulas, the
defined names with what they stand for, and the tables with their columns.
A program reads this before it writes its changes.

## The changes

```json
{
  "heseb": 1,
  "cells": {
    "Invoice": {
      "B1": { "date": "2026-12-18" },
      "B3": 20,
      "C4": { "formula": "=C3*10" },
      "A9:D9": null
    }
  },
  "names": { "TaxRate": 0.07 },
  "now": "2026-12-18T09:00:00"
}
```

`heseb` is the version of the format and must be 1. Everything else is
optional. A key Heseb does not know is an error, with a suggestion.

### Content

New content is written as in a new workbook:

| JSON | The cell holds |
| --- | --- |
| `null` | nothing; the cell keeps its look |
| `"text"` | a text; a text that starts with `=` stays text, with a warning |
| `12.5` | a number |
| `true`, `false` | a truth value |
| `{ "value": … }` | the same as the plain value |
| `{ "formula": "=SUM(B2:B9)" }` | a formula, as in Excel in English |
| `{ "date": "2026-01-31" }` | a date |
| `{ "time": "14:30" }` | a time of day |
| `{ "datetime": "2026-01-31T14:30:00" }` | a date with a time |
| `{ "duration": "36:15:00" }` | a length of time |
| `{ "error": "#N/A" }` | an error value |

An object holds exactly one of these properties.

A cell keeps the look it has. A cell that did not exist takes the look of
its row or of its column, as it does when somebody types into it. A date
needs a look that shows dates: if the cell has none, Heseb adds one to the
workbook, the look of the cell with one of the date formats Excel has built
in. Those formats follow the language of the reader's Excel. To show dates
in another way, give the cell that look in the template.

Texts are written into the cell itself. The list of texts that the cells of
a workbook share is left alone.

### `cells`: content by place

The outer keys are the names of sheets, the inner keys cells such as `B3` or
ranges such as `B3:D9`, up to 100 000 cells at a time. Every cell may be set
once only, also where ranges or names meet. Every cell of a range gets the
same content. A formula is moved along the range as when it is
filled down or across: `{ "F3:F5": { "formula": "=B3*2" } }` puts `=B4*2`
into `F4`.

### `names`: content by name

`{ "TaxRate": 0.07 }` sets the cell the defined name `TaxRate` stands for.
The name must stand for one cell, written with `$` as Excel does. A name
without `$` means another cell for every cell that uses it.

### `now`

The moment `NOW()` and `TODAY()` give. Without it, formulas that ask for the
time keep their stored results if nothing else they read has changed, and are
left to Excel otherwise. With it they are calculated; one that Heseb cannot
calculate is left to Excel.

## Formulas after a change

A file stores, for every formula, the result it had when the file was saved.
Programs that do not calculate show those stored results. After a change
they would be wrong, so Heseb calculates the workbook again.

It does so with care, since no calculator matches Excel in everything:

1. Heseb first calculates the workbook as it stands and compares its
   results with the stored ones, for an array formula in all its cells.
   Where they differ, Heseb does not trust itself with that formula.
2. Then it calculates with the changes. A formula it can calculate, and did
   calculate as the file says, gets its new result.
3. A formula Heseb cannot calculate, or does not trust itself with, keeps
   its stored result if nothing it reads has changed, directly or through
   other formulas. Otherwise its stored result is removed. That holds also
   for formulas with a name Heseb cannot follow, in workbooks that count
   dates from 1904 or calculate with the numbers as shown, and for circles in
   workbooks that let them run.
4. The file tells Excel to calculate everything when it opens. Excel then
   fills in what was removed.

Some formulas cannot be compared: those the file has no result for, as in
files of programs that do not calculate, and those that ask for the time.
Heseb calculates them, and says in a warning how many there are. Data tables
(what-if analysis) are always left to Excel, and so is what reads them.

So a stored result in the written file is either one Heseb calculated or one
that was in the file and whose inputs did not change. It is never a number
known to be out of date; what depends on the time of day is as old as the
file until Excel opens it. `SUBTOTAL` and `AGGREGATE` leave out the rows that
are hidden in the file; a change does not hide or show rows, also where a
filter would. The price: after step 3 some cells may be empty in
programs that do not calculate, until the file has been opened and saved in
Excel. Heseb names those cells in a warning, and the report of `edit --json`
counts them: `changed`, `recalculated`, `unchecked`,
`kept`, `left_to_excel`.

New formulas are checked as in a new workbook: unknown functions, missing
sheets and names, and formulas that need their own result are errors.

## What is turned down

- A cell inside merged cells that is not their first cell.
- Some but not all cells of an array formula that fills several cells.
- A cell of a data table (what-if analysis).
- A new text for the header of a column of a table.
- A new formula whose result fills several cells.
- Files with a sheet whose rows or cells are out of order, files in which
  one part is two things, and files that are not well-formed. Heseb does not repair files.
- Files protected with a password to open them.

## What is not done yet

- Placeholders such as `{{customer}}` are not filled yet. They will follow
  the words for data and templates that all sister projects share.
- Rows cannot be added to or removed from tables, and sheets cannot be
  added, removed or renamed.
- Looks cannot be changed, apart from the date looks described above.
- Charts keep the numbers stored for their drawing until Excel opens the
  file and reads the cells again. The same holds for pivot tables.
- In a workbook that counts dates from 1904, formulas are not calculated
  here; those the changes touch are left to Excel.
- Whether Excel opens the written files without a message has not been
  checked on this project's own machine: the checks so far read the files
  back, test their XML and look at them in Quick Look.

## Limits

The file is read within the same bounds as input for new workbooks: size,
number of parts, unpacked size, sheets, cells and calculation steps. The
changes may name as many cells as a workbook may have. Work that grows with
the size of the file times the number of changes is bounded as well; a
change that goes beyond is an error, never a hang.
