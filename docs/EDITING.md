# Changing existing workbooks

Heseb can take a workbook or a template that already exists, give some of
its cells new content, and write it again. What the changes do not name
stays as it is, byte for byte: looks, column widths, charts, pictures,
macros, and every part Heseb does not know.

```
heseb inspect invoice.xltx
heseb edit invoice.xltx changes.json -o invoice-0042.xlsx
heseb schema edit          # the words of the changes
heseb schema add           # those of pictures, rules, notes and links
heseb schema add-chart     # those of charts and sparklines
heseb schema add-pivot     # those of pivot tables and slicers
heseb schema layout        # those of merged cells, tables over cells, view and print
```

As a library: `heseb::edit::inspect(&bytes, &limits)` and
`heseb::edit::edit(&bytes, json, &limits)`, or `edit_with_files` where
pictures come in. All of them work on bytes in memory,
read no other files and never use the network.

## Looking first

`inspect` prints what a workbook holds, as JSON: the kind of file, every
sheet with the range in use and the number of cells and formulas, the
defined names with what they stand for, and the tables with their columns.
For every sheet it also lists what lies on it: `charts`, `images`,
`text_boxes`, `shapes` and `pivots` with their name, title and place, the names
of `slicers`, and the places of
`notes`, `links`, `validations`, `conditional`, `sparklines` and `merged` cells,
and says what is in `freeze` and whether it is `protected`. It names up
to 200 of a kind; `not_listed` counts the others. A program reads this before it writes its changes.

Under `outside` it counts what reaches out of the workbook or may run: macros,
links to other workbooks, programs and files, data connections, embedded
files, controls, add-ins, and what formulas in cells, names, rules and the
columns of tables ask for: functions such as `WEBSERVICE` or `CALL`, other
workbooks and other programs. Charts bring embedded files of their own, so not everything there is
harmful. Heseb follows and runs none of it, and keeps it when the workbook is
changed. For a workbook from outside this is worth a look.

With `--closed`, changes may not add a formula that reaches out. That counts
for copies as well, where a table or a list grows, for rules that then hold for
more cells, and for formulas that use a name of the workbook that reaches out
or that Heseb cannot read. A copy or such a rule that calls a function Heseb does not know,
such as one of a macro or an add-in, is refused too.

What the workbook held before counts as well. After the changes Heseb looks
through every part of the file for what reaches out of it or runs something:

- formulas in cells, defined names, looks that depend on values, rules for
  input, columns of tables, sparklines, charts and drawings: `WEBSERVICE` and
  its like, functions of add-ins, other workbooks, programs (DDE), and
  `HYPERLINK` to anything but pages, mail and places in the workbook. A sheet
  the workbook does not have and that has a point in its name, as in
  `'x.xlsx'!Total`, is another workbook. What Google Sheets leaves of its own
  functions is looked into, as `IMPORTDATA` runs again once it is opened there
- links to other workbooks, files and programs, pictures and other parts that
  are loaded from outside, data connections, queries (Power Query), pivot
  tables with their source outside, links to XML data, publishing as a web page
- macros and names that stand for them, ActiveX controls, embedded files,
  add-ins, programs in Python, data models
- pictures in SVG that hold a script, a link or anything loaded from outside
- linked data types such as stocks, which a server brings up to date

A relationship to another part counts by its type and by where it leads, not
by the name of the part: each one that leads out of the file is named, however
that is written, except links to pages and mail that are clicked. A text that
is written in pieces, with comments or CDATA in the middle of a word, is read
as one. In a part that is changed it is written as one, and the comments are
left out.

With `--closed` the change is refused if anything of it is left, with a problem for
each that says where it is: `the workbook holds WEBSERVICE in Invoice!B2`. The
hint says how to take it out; what the same change takes out is no reason to
refuse it. A part Heseb cannot read is refused as well, and so is a formula in
a cell, a name or a rule that it cannot read or that calls a function it does
not know, as nobody can tell what they do. A call of a name of the workbook is
known only where that name holds a function, made with `LAMBDA`. Refused for
the same reason are a formula with other elements in it, a reference to a
sheet that is not there, a link of a cell whose target is missing, and a
relationship of a kind Heseb does not know. Without `--closed`
there is a warning for each. Up to 100 are named, the others counted. Links to
pages and mail are not among them. This finds the ways out Heseb knows; it is
no proof that there is no other. `inspect` lists the same under `outside_at`,
as `what` and `where`; `outside_not_listed` counts those beyond 100.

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
optional. `"edit": "invoice.xlsx"` may name the workbook the changes are for:
`heseb::edit::edit_named` takes it from the files handed over. On the command
line, and wherever else the workbook itself is handed over, that one is
changed and the name is not looked at. A key Heseb does not know is an error, with a suggestion.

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

An object holds exactly one of these properties, or only properties of the
look: see [Looks](#looks).

A new formula that points to cells in which nothing stands gives a warning with
the address, as in a new workbook. `"format": "percent"` shows the decimals
that the values of the change need.

A cell keeps the look it has. A cell that did not exist takes the look of
its row or of its column, as it does when somebody types into it. A date
needs a look that shows dates: if the cell has none, Heseb adds one to the
workbook, the look of the cell with one of the date formats Excel has built
in. Those formats follow the language of the reader's Excel. To show dates
in another way, give the cell a `format`.

Texts are written into the cell itself. The list of texts that the cells of
a workbook share is left alone; only filled texts with several looks are added
at its end.

### Looks

```json
{ "heseb": 1, "currency": "EUR",
  "styles": { "head": { "bold": true, "color": "white", "fill": "accent1", "align": "center" } },
  "cells": { "Invoice": {
    "A3:D3": { "style": "head" },
    "C4:D9": { "format": "currency", "border": "thin" },
    "D9": { "bold": true },
    "B1": { "date": "2026-12-18", "format": "d mmmm yyyy" } } },
  "columns": { "Invoice": { "A": 30, "C:D": "auto", "F": { "hidden": true }, "G": { "width": 12, "italic": true } } },
  "row_heights": { "Invoice": { "1": 30, "4:9": 18 } } }
```

The properties are those of [new workbooks](FORMAT.md#styles), and stand beside
the content or alone: alone they leave the content as it is. They are laid over
the look the cell has, so `"bold": true` changes nothing but the weight.
`styles` names looks for `style`, under `cells`, `names` and `columns`, in new
rows of `tables` and in rows put in under `rows`.

- Ranges may overlap as far as looks go: columns come first, then larger
  ranges, then smaller ones. So a cell in a range can be named for itself.
- The first cell of merged cells speaks for all of them.
- A name may stand for several cells if only their look is given.
- `columns` and `row_heights` are as in new workbooks: widths in characters,
  heights in points, `"auto"` for a column as wide as what it shows. The look of
  a column holds for the cells it has and for those to come. `"hidden": false`
  shows a column again. A row of height 0 is hidden, and shown again by another
  height; sums of what is seen follow.
- Looks are changed first: rows that a table grows by, that are repeated or put
  in take them over.
- Theme colours are those of the workbook. The formats `currency` and
  `accounting` use `currency`, else what is usual for `lang` and `region`. If a
  change gives none of the three, the currency is read from the workbook: if the
  cells and columns of the sheets that stay show exactly one, that one is taken,
  spelled as most cells spell it and with its sign on the same side, and the
  result says so (`currency`). `€` and `EUR` are one currency, `NOK` and `SEK`
  two; `kr` goes with either of them. Rates such as `USD/EUR` do not count, and codes
  that are words too, such as `TOP`, only beside what looks like an amount
  (`#,##0.00`) or as Excel itself writes them (`[$TOP]`).
  Amounts are written with two decimals even if the workbook leaves them out,
  except in currencies without, such as the yen. If the cells show none that
  Heseb knows, or several, or have the format of Excel that follows the system
  of the reader, a warning asks to name it, and dollars are written.
- A look stays with the cell, not with its value; for that see conditional
  formats, which [`add`](#add-charts-pictures-shapes-and-rules) puts in.

### `sheets`: the sheets themselves

```json
{ "heseb": 1, "sheets": [
  { "copy": "May", "as": "June" },
  { "rename": "Draft", "as": "Costs" },
  { "add": "Notes", "after": "June" },
  { "move": "Summary", "before": "May" },
  { "remove": "Old" },
  { "hide": "Lists" }
] }
```

The steps are done first and one after the other. Everything else in the
instructions names the sheets as they are called afterwards, so that `cells`
can fill the copy. Each step is one of `add`, `copy`, `rename`, `remove`,
`move`, `hide` and `show`; `copy` and `rename` take the new name as `as`, and
`before` or `after` says where an added, copied or moved sheet goes. Without
them a copy stands behind its sheet and a new one at the end.

- What names a sheet follows its new name: formulas, names, rules, charts,
  links in the workbook and the sources of pivot tables. Names of sheets inside
  texts, as in `INDIRECT("May!A1")`, stay as they are, with a warning.
- A copy has all that the sheet has: content, looks, notes and comments, charts,
  rules, pivot tables and the area to print. What named the sheet itself names
  the copy there. Its tables get names of their own, `Sales2` after `Sales`, and
  a name of the workbook for cells of the sheet gets one of the same name that
  holds on the copy, as in Excel. Slicers and timelines come along and filter
  the copies of their tables and pivot tables; one whose pivot tables stand on
  another sheet filters those, together with the one there is. A sheet with
  a table that takes its rows from a query cannot be copied.
- A sheet is removed only if nothing that stays reads its cells. Formulas in
  cells that do can be given a new content in the same instructions; rules,
  charts and pivot tables on other sheets have to go as well. Names for its
  cells go with it. Where a formula adds up several sheets, such as
  `SUM(Jan:Dec!B2)`, those that are left count.
- In a workbook with macros no sheet can be removed, since the macros hold a
  module for each.
- With `"fill": true`, placeholders in the names of sheets are filled before
  these steps.

### `cells`: content by place

The outer keys are the names of sheets, the inner keys cells such as `B3` or
ranges such as `B3:D9`, up to 100 000 cells at a time. Every cell may be set
once only, also where ranges or names meet. Every cell of a range gets the
same content. A formula is moved along the range as when it is
filled down or across: `{ "F3:F5": { "formula": "=B3*2" } }` puts `=B4*2`
into `F4`.

#### Columns of tables

A new text for a header of a table, given under `cells` or by a placeholder in
it, gives the column that name. Everything that names the column follows:
formulas such as `=SUM(Sales[Amount])`, names, rules, the pivot tables over the
table and the slicers. This is done last, so everything else in the same
instructions calls the column as the file does. Texts that name it, as in
`INDIRECT("Sales[Amount]")` or `GETPIVOTDATA`, stay as they are, with a warning.
Columns may swap their names. A column that a pivot table calculates with in a
field of its own is refused, and so are formulas Heseb cannot read that name the
table.

### `names`: content by name

`{ "TaxRate": 0.07 }` sets the cell the defined name `TaxRate` stands for.
The name must stand for one cell, written with `$` as Excel does. A name
without `$` means another cell for every cell that uses it.

### `tables`: rows added to a table and taken out

```json
{ "heseb": 1, "tables": { "Sales": { "add": [
  ["Desk", 320],
  { "Item": "Chair", "Price": 140 }
] } } }
```

A row is an array in the order of the columns, or an object by column name.
Columns left out, or `null`, stay empty. A calculated column fills itself: its
cells are left out or `null`.

Rows can also come from data, under `data` or from outside with `--data` or `--csv`
(`edit_with_data` or, from any reader, `edit_with_data_from` in the library;
`edit_with` also takes tables in CSV):

```json
{ "heseb": 1,
  "data": { "orders": [{ "article": "Desk", "Price": 320 }] },
  "tables": { "Sales": { "from": "orders", "fields": { "Item": "article" } } } }
```

The columns of the data go to those of the table with the same name; `fields`
says where the names differ. A warning names the columns that get nothing.
Columns the table does not have are left out without a word.

`filter` says what the filter of the table shows, in place of what it showed:
`{ "Region": { "only": ["East"] } }`, with the conditions
[FORMAT.md](FORMAT.md#filters) has; `true` stands for buttons without
conditions, `false` for none. Filters are set once everything else is done, so
they see the new rows and the new results. Rows that do not pass are hidden,
the others are shown, and sums of what is seen, such as `SUBTOTAL`, are worked
out again.

- The rows go below the last row of data. Rows at the end of the table that
  hold nothing but formulas are filled first, so a template may have a table
  with one empty row.
- New cells look as those of the last row of data. Where that row has a
  formula, the new rows carry it on; a formula that the same instructions set
  there counts, in a calculated column only if they set one in every row. If
  they set a value there, a column that is not calculated carries on nothing. In a column of dates, a text such as
  `"2026-01-31"` becomes a date; in a column of times, one such as `"14:30"`
  becomes a time.
- The totals row moves down.
- What names all the data rows of the table by place follows the table, such
  as `B2:B9` or the totals cell `B10`: formulas, defined names, the printed
  area, conditional formats, rules for input, links inside cells, lists to
  choose from, charts, sparklines and the sources of pivot tables.
- A formula in the rows of data, or beside them, may name cells that go along
  with its row, as `SUM(B$2:B9)` in row 9 does. Heseb compares it with the
  formula in the row next to it: what both name alike follows the table, what
  goes along with the row stays. So `=B2/B10` in every row finds the totals
  where they have gone, in the new rows as well. What is left from a row on,
  as `SUM(B3:B$9)`, reaches to the new end.
- A list of running totals below the table or on another sheet stays as it
  is: its last sum ends with the row it ended with, like those before it. It
  is known by the formula before: up to eight rows above, or eight columns to
  the left; for the first of a list the one after it counts. A list there of what is left from a row on reaches to the new
  end; one such sum alone stays, with a warning.
- In a table with one row of data, a chart that shows the one cell of a
  column shows the whole column afterwards, and a sum in the totals row adds
  it up. Other formulas and names that name this one cell stay with it.

These stay as they are, and most of them with a warning:

- references to some of the rows, without a warning;
- references that take in cells beside the table, such as `A2:H9` for a table
  in `A1:E9`, whole rows such as `2:9`, and cells of several sheets at once;
- references without `$` in defined names, in the formula kept for a
  calculated column, and in rules for cells in several rows: they mean other
  cells for every cell;
- links on pictures and shapes, without a warning.

If the cells below the table are empty, as many rows as it grows, nothing
else moves. If something stands there, Heseb puts whole rows into the sheet
above it, as Excel does when a person inserts rows: everything from there on
moves down with its heights, looks, merged cells, rules, notes, charts and
tables, and all references follow. A range around the new rows takes them
in. As many rows are put in as the table grows by, so that it keeps its
distance, and a warning says where.
What stands beside the table at that height moves as well; the warning says
if that tears a block of cells apart.

The places in the instructions are always those of the file as it was handed
in: `"A12"` is the cell that was in A12, wherever it stands afterwards. The
same holds for the cells their formulas name: they follow the tables as if
they had been in the file, and a list of running totals is known by its
neighbours in the file and in the instructions. A formula that is in the file
is compared only with others in the file: to go on with a list of which it
holds one cell, set that cell as well. Two things are special in a
new row: a range from a fixed row down to the own one or to a new one before
it, such as `B$2:B7` in the new row 7, means these rows wherever they stand in
the end; and a range that would
come to name its own cell stays as it is. So `=B5` means the totals if those were in B5, also
in a new row that takes their place; there `[@Price]` names a cell of the own
row.

A filter that hides rows is not applied to the new ones, and
rows that are hidden stay hidden; warnings say so.

With `before` the new rows go above a row of data instead of below the last
one, and `remove` takes rows of data out:

```json
{ "heseb": 1, "tables": { "Sales": {
  "remove": [2, "5:7", { "Item": "Chair" }],
  "add": [["Sofa", 900]], "before": { "Item": "Lamp" } } } }
```

A row of data is named by its number, counted from 1 below the header in the
file as it was handed in, or by what it holds. `remove` takes out every row
that holds this, with texts the same to the letter; `before` means the first.
A row that is not there is an error.

- Rows go and come as whole rows of the sheet: what is below moves up or down.
  If something stands beside the table in a row that goes, that is an error;
  `rows` takes it out together with the rest.
- A table always has a row of data. If all are taken out, an empty one is
  left, which new rows fill first.
- Rows put in above the first one count as data for everything that names all
  the rows of data.
- Formulas in rows put in between name cells by their place in the file as it
  was handed in; a cell of the own row is `[@Price]`.

### `rows`: rows put into sheets and taken out

```json
{ "heseb": 1, "rows": { "Invoice": [
  { "remove": "5:7" },
  { "insert": 2, "before": 12 },
  { "insert": [["Discount", -20], { "B": { "formula": "=B4*2" } }], "before": 15 }
] } }
```

`insert` is how many rows to put in, or the rows with their cells: each an
array from column A on, or an object by column. They take the looks and the
height of the row above them, or of the row `like` names. All rows are named as
in the file that was handed in, and are taken out and put in together.

Everything follows as in Excel: formulas, names, rules, merged cells, links,
notes, charts, page breaks and tables. A range loses the rows that are taken
out and takes in those put in between its first and its last one. A rule that
was written for a row that goes is written for the next one. Merged cells of
which one cell is left are no longer merged. A chart in rows that go keeps its
size.

Where Excel would leave `#REF!` behind, Heseb refuses:

- a formula of which a reference loses all its cells. A formula that gets new
  content under `cells` does not count;
- a defined name, a rule, a chart or a pivot table that loses them. The print
  area just goes;
- rows with the header or the totals of a table, or with all its data; with a
  part of a pivot table; with some of the cells an array formula or a data
  table fills, or with the inputs of one;
- rows put in where they would cut through one of these, or through rows that
  are repeated.

The same key takes rows to repeat for a list: see
[Repeating rows](#repeating-rows-over-data).

### `link`, `note` and `comment` of a cell

A cell in `cells` or `names` may get a link, a note or a comment, alone or
with new content, in the words of new workbooks:

```json
{ "heseb": 1, "cells": { "Orders": {
  "B2": { "note": "Agreed by phone" },
  "B3": { "comment": { "author": "Ann", "comment": "Is this right?" } },
  "B4": { "link": "https://example.org/lamps" },
  "B5": { "value": "Total", "link": { "to": "#Summary!A1", "tip": "All orders" } }
} } }
```

They take the place of those the cell has; a cell has a note or a comment, not
both. A link gives the cell the look of a link, and an empty cell gets the
address as its text. Cells of rows that come in with the same change cannot
have them; a second change can give them.

### `add`: charts, pictures, shapes and rules

```json
{ "heseb": 1, "add": { "Orders": {
  "charts": [{ "type": "column", "data": "A1:B9", "at": "G2", "title": "Orders" }],
  "images": [{ "src": "logo.png", "at": "G20" }],
  "validations": [{ "range": "C2:C9", "allow": "whole", "min": 1, "max": 100 }],
  "conditional": [{ "range": "C2:C9", "when": ">", "value": 5, "bold": true }]
} } }
```

By sheet, and with every word [FORMAT.md](FORMAT.md) has for `charts`,
`images`, `text_boxes`, `shapes`, `validations`, `conditional` and
`sparklines`. Pictures are handed over with `--file`, as for new workbooks.
This is done last: the places are those of the finished sheet, after rows
have come in or gone, and charts show what the cells then are.

- Rules for input and small charts take the place of those the same cells
  have. Where an old rule holds for more cells, it stays for the others.
- New looks that depend on values count before those the sheet has.
- A file in the strict form of the standard gets none of it.

### `add`: pivot tables, slicers and timelines

```json
{ "heseb": 1, "add": { "Summary": {
  "pivots": [{ "name": "Revenue", "source": "Orders", "at": "A3", "rows": ["Region"],
    "values": [{ "field": "Amount", "function": "sum" }] }],
  "slicers": [{ "pivot": "Revenue", "column": "Region", "at": "E3" }]
} } }
```

With every word [FORMAT.md](FORMAT.md) has for `pivots` and `slicers`. A pivot
table sums up a table or a range of the finished workbook, with the rows this
change adds, and its numbers are in the file. The cells it fills have to be
free. Where the source holds a formula Heseb has no result for, the numbers
that need it stay empty until Excel opens the file, with a warning.

A slicer filters a table of its sheet, a pivot table that comes in with it, or
one the workbook already has; where several sheets have one of the same name,
`"May!Revenue"` says which. On one that is there, the slicer may filter grouped
fields as well, by the name Excel gives them, such as `"Years (Date)"`, and
fields whose data come from another file; then its buttons are the labels the
file lists, and a field without a list is refused. Excel has no slicers for
fields a pivot table calculates, and those for data models and cubes have to
be inserted in Excel. A sheet has to be there already; `sheets` can add one in
the same change.

`timelines` filter pivot tables that come in with them, or ones the workbook
has, with every word of [Timelines](FORMAT.md#timelines). On one that is
there, a timeline shows the days the pivot table counts: all of them, or
those its filter of the column lets through between two days; its numbers
stay. A pivot table that filters the column otherwise, by labels it hides or
by another kind of filter, is refused, and so are columns the file does not
know to hold only dates. A column of a pivot table has one slicer or one
timeline; another timeline for the same pivot tables shows the same days.

### `layout`: merged cells, tables, view, protection, print

```json
{ "heseb": 1, "layout": { "Orders": {
  "tables": [{ "range": "A3:D20", "name": "Orders", "style": "medium9" }],
  "merge": ["A1:D1"], "unmerge": "F1:H4",
  "freeze": "B4", "zoom": 120, "gridlines": false, "tab_color": "accent2",
  "protect": { "allow": ["select-unlocked", "sort"] },
  "print": { "orientation": "landscape", "fit": { "width": 1 }, "repeat_rows": "3:3",
    "footer": { "center": "Page {page} of {pages}" } }
} } }
```

By sheet. What is not named stays as it is, also inside `print`: with only
`{ "margins": { "top": 1 } }` the other margins and the paper stay. This is done
last, after `add`; the places are those of the finished sheet.

| Property | Meaning |
| --- | --- |
| `merge`, `unmerge` | Cells to merge; merged cells to take apart (`true` for all, or those that touch the cells named). Only the first cell of merged ones may hold something. |
| `tables` | Tables laid over cells that are there: `range` with its header row, and, if wanted, `name`, `style`, `filter`, `banded_rows`, `banded_columns`, `first_column`, `last_column`. The cells keep their content and looks. The header has a text of its own for every column. `totals` says that the last row holds totals, texts or formulas; `"header": false` that there is no header, and the columns are then called `Column1`, `Column2` and so on. `filter` takes conditions as well. |
| `freeze`, `split` | As in [FORMAT.md](FORMAT.md); `false` for neither. |
| `zoom`, `gridlines`, `show_zeros`, `right_to_left` | The view. |
| `tab_color`, `protect` | The colour of the tab and the protection; `false` takes them away. |
| `filter` | Buttons over a range with its header row, such as `"A3:D20"`, or `false`; with conditions as for new sheets: `{ "range": "A3:D20", "columns": { "Region": { "only": ["East"] } } }`, see [Filters](FORMAT.md#filters). |
| `print` | Every word of `print` in FORMAT.md. `false` takes away `area`, `repeat_rows`, `repeat_columns`, `fit`, `scale`, `header` and `footer`. |

Formulas can name a new table from the next change on.

### `remove`: taken out of a sheet

```json
{ "heseb": 1, "remove": { "Orders": {
  "charts": ["Orders by month"], "images": true,
  "notes": "B2:B9", "validations": ["C2:C9", "E1"]
} } }
```

`true` means all of a kind. `charts`, `images`, `text_boxes` and `shapes` go
by the title or the name `inspect` gives; a name that is not there, or is
there twice, is an error. `notes` (and comments), `links`, `validations`,
`conditional` and `sparklines` go by their cells. `pivots`, `slicers` and `timelines` go by
their names; a pivot table takes its cells along, and the slicers and timelines
that filter nothing else, with a warning. A pivot table whose timeline goes
counts all days again: Excel fills it anew when it opens the file, while other
programs show the numbers of the days the timeline chose. Where a slicer or
another timeline still filters its source, Excel does that only once the
pivot table is refreshed. A warning says which. Of a rule for more cells the rest stays. The places are those of the finished sheet. What is taken
out goes before anything is added, so a chart can be replaced in one change,
and nothing of it is left in the file.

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
   for formulas with a name Heseb cannot follow, for all in
   workbooks that calculate with the numbers as shown, and for circles in
   workbooks that let them run.
4. The file tells Excel to calculate everything when it opens. Excel then
   fills in what was removed.

Some formulas cannot be compared: those the file has no result for, as in
files of programs that do not calculate, and those that ask for the time.
Heseb calculates them, and says in a warning how many there are. Data tables
(what-if analysis) are always left to Excel, and so is what reads them.

A formula stored plainly means what it meant when it was written: where one
value is expected and a range stands, the cell in the row or the column of the
formula counts. Excel shows an `@` there. Heseb calculates it that way.

So a stored result in the written file is either one Heseb calculated or one
that was in the file and whose inputs did not change. It is never a number
known to be out of date; what depends on the time of day is as old as the
file until Excel opens it. `SUBTOTAL` and `AGGREGATE` leave out the rows that
are hidden in the file or by a height of 0 in the changes; no filter is run
again. The price: after step 3 some cells may be empty in
programs that do not calculate, until the file has been opened and saved in
Excel. Heseb names those cells in a warning, and the report of `edit --json`
counts them: `changed`, `restyled`, `rows_added`, `rows_removed`, `recalculated`, `unchecked`,
`kept`, `left_to_excel`. `currency` is the one read from the workbook, or null.

Charts hold a copy of the numbers and labels they draw, and shapes that show a
cell a copy of its text. Where the cells say something else now, the copies are
written anew as Excel writes them, so that previews and other programs draw
the right picture: what is hidden is left out unless the chart shows it, and
a result that is left to Excel is missing. Where a name works the cells out,
as with `OFFSET` and `COUNTA` for a list that grows, the chart has those it
gives now. Charts nothing has changed for stay
byte for byte. Pivot tables over cells that change are filled anew by Excel
when it opens the file; a warning names them, as other programs show the old
numbers, and formulas that read them are left to Excel.

New formulas are checked as in a new workbook: unknown functions, missing
sheets and names, and formulas that need their own result are errors.

## Filling placeholders

A workbook made by hand in Excel can hold placeholders in its texts, such as
`Offer for {{customer.name}}`. With `"fill": true` they are filled:

```json
{ "heseb": 1, "fill": true, "lang": "en",
  "data": { "customer": { "name": "Example Ltd" }, "net": 1250.5, "day": "2026-12-19" },
  "let": { "gross": "net * 1.19" } }
```

Filled are the texts of cells and those inside formulas, headers and footers,
notes and comments, text boxes, shapes, buttons and diagrams (SmartArt), what
stands for a picture where it cannot be seen, the titles in charts and the
names of their series, defined names, conditional formats, rules for input with
their choices and messages, the addresses and tips of links, and the
properties of the document such as its title. The words are those of [new
workbooks](FORMAT.md#placeholders-and-repetition), without `each`, `if` and
`components`, which belong to the JSON; the instructions themselves may use
all of them, whether `fill` is given or not.

- A cell that holds nothing but one placeholder takes the kind of the value:
  `{{net}}` becomes a number and keeps the number format of the cell. `null`
  empties the cell. In a cell that shows dates, a text such as `"2026-12-19"`
  becomes a date.
- In a formula, placeholders stand in its texts: `="Offer for {{customer.name}}"`.
  A text there that is nothing but one placeholder takes the kind of the value,
  so `="{{net}}"*1.19` becomes `=1250.5*1.19`. What the data gives cannot end
  the text it stands in. The same holds for the formulas of defined names,
  conditional formats and rules for input.
- The choices a list for input holds itself are one text with commas. A comma
  in a value begins another choice there.
- In the address of a link, such as `https://example.org/offers/{{no}}`, a value
  is written so that it stays one part of the address. Only an address that
  begins with a placeholder leads where the data says, and it has to begin with
  `https://`, `http://` or `mailto:`.
- Formulas that read a filled cell are calculated again.
- Where parts of a text have looks of their own, they keep them. A placeholder
  takes the look of the part it begins in.
- A cell given content under `cells` or `names` is not filled.
- A text from the data stays a text: it never becomes a formula, a code in a
  header or another placeholder.
- A placeholder without a value is an error that names the place, such as
  `/fill/Offer/B3`, `/fill/Offer/header`, `/fill/Offer/notes`,
  `/fill/Offer/drawings`, `/fill/Offer/charts`, `/fill/Offer/rules`,
  `/fill/Offer/buttons`, `/fill/names/Greeting`, `/fill/sheets` or
  `/fill/properties`. Nothing is written then.
- A header or footer holds 255 characters with its codes.
- A placeholder in the header of a table gives the column its name, and all that
  names the column follows, see [Columns](#columns-of-tables).

## Repeating rows over data

A template often has one row that stands for all the items of an offer. `rows`
repeats it, with the words of `each`:

```json
{ "heseb": 1, "fill": true,
  "data": { "customer": { "name": "Example Ltd" },
    "items": [{ "text": "Desk", "qty": 2, "price": 320 }, { "text": "Chair", "qty": 4, "price": 140 }] },
  "rows": { "Offer": [{ "at": 5, "in": "items", "as": "it", "index": "n" }] } }
```

Row 5 of the sheet `Offer` may then hold `{{n}}`, `{{it.text}}`, `{{it.qty}}`
and a formula such as `=C5*D5`. `at` names one row or several that are repeated
together, such as `"5:6"`, by their place in the file as it was handed in. `in`
is the list, `as` the name of the entry (`item` if left out) and `index` the
name of a counter that begins at 1.

- The copies are put in right below; everything under them moves down, as with
  tables that grow. Looks, heights, merged cells, fixed content, conditional
  formats and rules for input are those of the repeated rows.
- What names all the repeated rows takes in the copies: `=SUM(E5:E5)`, also
  `=SUM(E5)` outside of the rows, ranges over several columns such as `A5:E5`,
  defined names, the data of charts, the print area and the filter of the
  sheet. A formula that reads one cell of them, `=E5`, stays with the first
  copy, with a warning.
- The formulas in the rows go along as when they are filled down. A cell
  outside that all copies mean needs a `$`, such as `B$1`; where it is missing,
  a warning says so. The row right above is the one exception, so that a
  balance can go on from the entry before.
- Of several rows that are repeated together, `=SUM(E5:E6)` takes in all, while
  `=SUM(E5)` stays with the first, with a warning. A range that begins with
  the second of them and ends below, `=SUM(E6:E9)`, takes in the copies
  as a whole, also with a warning. A rule for some of these
  rows needs a range for each copy; beyond 1000 copies, or where
  many rules come together, they do not get it, and a warning says so.
- If the list has no entries, the rows stay and are left empty, with a warning.
- The cells of these rows are filled with or without `"fill": true`, and cannot
  be given content under `cells`.
- Notes, links, pictures and charts in the rows stay with the first copy.
- Rows that hold a part of a table, of a pivot table or of an array formula over
  several cells cannot be repeated, nor rows that cut through merged cells. A
  table takes its rows by `from`.

A problem in a copy is named by the place in the template and the number of the
entry from 0, such as `/rows/Offer/0/B5/17`.

## What is turned down

- A cell inside merged cells that is not their first cell.
- Some but not all cells of an array formula that fills several cells.
- A cell of a data table (what-if analysis).
- A header of a table that is empty, a formula or the name of another column.
- A new formula whose result fills several cells. Where Heseb cannot
  calculate the formula and so cannot tell, it is written to fill one cell,
  with a warning.
- Rows for a table that has no room below it where no rows can be put in:
  they would cut through another table, a pivot table or the cells an array
  formula fills, push content off the end of the sheet, or the sheet has
  something Heseb does not know that may name its cells.
- Rows for a table with a totals row in which a cell has a note, or takes
  the inputs of a data table.
- Files with a sheet whose rows or cells are out of order, files in which
  one part is two things, and files that are not well-formed. Heseb does not repair files.
- Files protected with a password, unless it is handed over: see
  [Passwords](#passwords).

## Passwords

`heseb render`, `edit` and `inspect` take `--password-file <file>`, a text file
with the password in its first and only line, without control characters such
as a tab. `render` and `edit` encrypt what
they write with it, `edit` and `inspect` open what is encrypted with it. The
password is not part of the JSON, and not an argument others could see in a
list of running programs. To give a file another password or none, open and
save it in Excel.

The form is that of a current Office: AES with 256 bits, the password hashed
100,000 times with SHA-512, and a seal that shows changes. Files that hash with
SHA-256 or SHA-384 are opened as well, and those of Office 2007 and 2010, which
hash with SHA-1; what is written back has the current form. Files of Office
2007 have no seal: a change made without the password is not noticed. A lost
password cannot be recovered. This
is done by the crate `office-lock`, which programs that use Heseb as a library
call themselves, before or after Heseb.

## Limits

The file is read within the same bounds as input for new workbooks: size,
number of parts, unpacked size, sheets, cells and calculation steps. The
changes may name as many cells as a workbook may have. Work that grows with
the size of the file times the number of changes is bounded as well; a
change that goes beyond is an error, never a hang. Up to 20 000 cells get a
note, a comment or a link at a time.
