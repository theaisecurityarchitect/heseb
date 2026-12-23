# The workbook format

A workbook is one JSON object. This page describes version 1 of the format.
The exact shape, as a JSON Schema, is printed by `heseb schema`. `heseb schema
<part>` prints only what belongs to one part, such as `table` or `table,chart`,
and `heseb example <part>` a short workbook that shows it; a wrong name lists
them all.

```json
{
  "heseb": 1,
  "sheets": [
    { "name": "Budget", "rows": [
      ["Item", "Cost"],
      ["Rent", 1200],
      ["Food", 450.5],
      [{ "value": "Total", "bold": true }, { "formula": "=SUM(B2:B3)", "format": "currency" }]
    ] }
  ]
}
```

Unknown properties are errors, and so is everything else Heseb cannot make
sense of. An error names the place as a JSON Pointer, says what is wrong and,
where it can, how to put it right:

```
/sheets/0/rows/3/1: the formula =SUMM(B2:B3): SUMM is not a function Excel knows (did you mean SUM?)
```

## The workbook

| Property | Meaning |
| --- | --- |
| `heseb` | The version of the format. Must be `1`. |
| `sheets` | The sheets, at least one. |
| `info` | `title`, `author`, `subject`, `keywords`, `comment`, `company`, `manager`, `category`, `status`, `date`, and `custom` properties of your own. |
| `lang`, `region` | Language and region, such as `"de"` and `"CH"`. They decide how the named formats `date` and `currency` come out. |
| `currency` | A code such as `"EUR"`, or a sign of your own. |
| `now` | The moment `TODAY()` and `NOW()` give, such as `"2026-01-31"`. Without it, formulas that ask for the time are left for Excel to calculate. |
| `theme` | The colours and fonts of the workbook as a whole; see below. |
| `styles` | Styles by name; see below. |
| `names` | Defined names: `"TaxRate": "=0.19"`, `"Input": "Settings!B1"`, or `{ "refers", "sheet", "comment" }`. |
| `data` | Data by name, for tables that take their rows `from` it and for [placeholders](#placeholders-and-repetition). |
| `let`, `components` | Values calculated from the data, and pieces used many times; see [below](#placeholders-and-repetition). |
| `active` | The name of the sheet shown first. |

Without `info.date` the file says it was made on 2000-01-01, so that the
same input always gives the same bytes.

## Placeholders and repetition

With data, a description is a template: the same one serves every customer.

```json
{ "heseb": 1, "lang": "en",
  "data": { "customer": "Example Ltd", "items": [{ "text": "Desk", "qty": 2, "price": 320 }] },
  "let": { "net": "sum(items.*.qty * items.*.price)" },
  "sheets": [{ "name": "Offer", "rows": [
    ["Offer for {{customer}}"],
    { "type": "each", "in": "items", "as": "it", "index": "n",
      "content": [["{{n}}. {{it.text}}", "{{it.qty}}", "{{it.price}}"]] },
    { "type": "if", "test": "net > 500", "content": [["Free delivery"]] },
    ["Net", null, "{{net}}"]
  ] }] }
```

The words are those of all sister projects and come from the crate
`medu-template`; its `docs/TEMPLATES.md` describes them in full: paths,
calculation, the formats `number`, `currency`, `percent`, `date` and others,
`default`, `each`, `if`, `let` and `components` with `use`.

- A text that is nothing but one placeholder takes the kind of the value: a
  number stays a number. With a format, such as `{{net | currency:EUR}}`, it is
  a text; to calculate with it in Excel, give the cell a number format instead.
- `each`, `if` and `use` may stand in any list: rows, cells, sheets, charts.
- Placeholders are looked for only if there is `data`, `let` or `components`,
  or data is handed over. `\\{{` in JSON stands for two braces meant as text.
- **Texts from the data never become formulas.** In a formula they may stand
  between quotation marks, `"=\"Dear {{name}}\""`, or in the name of a sheet
  between single quotes, and quotes in them are doubled; anywhere else they are
  an error. Numbers may stand anywhere in a formula. In a cell a text such as
  `=1+1` from the data stays a text.
- The data gives texts, numbers and lists of them, no objects: a cell with a
  link, a style or a whole sheet is written in the description, with
  placeholders for what it holds.
- A template and its data are needed in memory as a whole and may have 32 MB
  together. Larger data fills tables by `from`, in a description without
  placeholders.

## The theme

```json
"theme": {
  "name": "House",
  "colors": { "accent1": "#0b6e4f", "accent2": "#d98e04", "text2": "#12303b" },
  "fonts": { "heading": "Georgia", "body": "Verdana" }
}
```

`colors` are `text`, `background`, `text2`, `background2`, `accent1` to
`accent6` and `link`; those left out stay as in Excel. Charts without colours
of their own, the looks of tables, and every cell that names a colour of the
theme follow it, also when somebody chooses another theme in Excel. Cells
without a font take the `body` font; `"font": "heading"` takes the other.
Fonts are named, not shipped: the computer that shows the workbook has to
have them.

## Sheets

| Property | Meaning |
| --- | --- |
| `name` | The name on the tab: up to 31 characters, without `/ \ ? * : [ ]`. |
| `rows` | The content, row after row, starting at `at` (by default `A1`). Rows look as their cells say; a list with a header belongs in `tables`, which set the header off by themselves. |
| `cells` | Cells by their place: `"D5": 12`, `"D2:D20": { "formula": "=B2*C2" }`. |
| `columns` | Widths, looks and hiding of columns: a list from column A on, or an object by letters such as `"A"` and `"C:E"`. |
| `row_heights` | Heights in points by row number: `{ "1": 30, "5:9": 18 }`. |
| `merge` | Ranges to merge, such as `"A1:D1"`. |
| `tables`, `charts` | See below. |
| `freeze` | The first cell that scrolls: `"A2"` keeps the first row in place. |
| `split` | The first cell after a split of the window, such as `"A20"` or `{ "rows": 19 }`: both parts scroll on their own. Not together with `freeze`. |
| `zoom`, `gridlines`, `show_zeros`, `tab_color`, `hidden`, `right_to_left` | How the sheet is shown. `hidden` is `true`, `false` or `"very"`. |
| `style` and style properties | The look of every cell with content, and under that of the rows and columns that have a look. To colour empty cells as well, give the look to columns, such as `"A:Z"`. |

### Rows

A row is an array of cells; the position in the array is the column. `null`
leaves a cell alone. A row can also be an object with `cells` and with
`height`, `hidden`, `level` (for grouping, 0 to 7), `collapsed`, `style` and
style properties for the whole row.

### Cells

A cell is `null`, a text, a number, `true` or `false`, or an object with one
content:

| Property | Meaning |
| --- | --- |
| `value` | A text, a number, `true` or `false`. |
| `formula` | A formula; see below. |
| `date`, `time`, `datetime` | `"2026-01-31"`, `"14:30"`, `"2026-01-31T14:30"`. |
| `duration` | `"1:30"`, `"36:00:00"`, `"90m"`, `"1.5h"` or `"PT1H30M"`. |
| `error` | An error value such as `"#N/A"`. |
| `rich` | Text in pieces: `["plain ", { "text": "bold", "bold": true }]`. |

and with `link`, `note`, `comment`, `style`, `colspan`, `rowspan` and style
properties.

**A text is always text.** `"=1+1"`, `"+49 30 1234"` and `"0042"` are stored
as they are written; nothing in a text is ever calculated. Only `formula`
makes a formula. Heseb warns when a text reads like a formula.

A link starts with `https://`, `http://` or `mailto:`, or with `#` for a
place in the workbook, such as `"#Budget!A1"`. Nothing else is accepted.

A `note` is a text that shows when the mouse rests on the cell. A `comment` is
one people can answer. It is a text, or an object:

```json
{ "value": 4200, "comment": { "comment": "Is this before tax?", "author": "Eleanor Whitcombe",
  "date": "2026-12-01T09:30:00Z", "replies": [{ "comment": "Yes.", "author": "Ada Lovelace" }] } }
```

| Property | Meaning |
| --- | --- |
| `comment` | What is said. |
| `author` | Who says it, 1 to 255 characters on one line. By default the first `author` of `info`, and "Author" if there is none. People are told apart by their name. |
| `date` | `"2026-01-31"` or `"2026-01-31T12:00:00Z"`, in universal time. By default the `date` of `info`; without any, none is stored. |
| `resolved` | `true` marks the matter as settled. |
| `replies` | Answers in order, each with `comment`, `author`, `date`, `mentions`. Up to 100. |
| `mentions` | People the text names with `@`: `["Ada Lovelace"]` for a text with `@Ada Lovelace` in it. Up to 100. |

A cell has a note or a comment, not both, and a workbook up to 20 000 comments
and answers. An Excel that does not know such comments shows them as a note.
Excel marks people named with `@`. It sends them no message: that
only happens when somebody types the comment in Excel. In an existing
workbook, a name the workbook already knows is that person.

Under `cells`, a range puts the same cell into each of its cells. A formula is
moved along as when it is filled down or across in Excel: `"D2:D20":
{ "formula": "=B2*C2" }` puts `=B3*C3` into D3. Parts fixed with `$` stay.
A cell described twice gets both looks; two contents for one cell are an
error. But a key written twice in one JSON object is JSON's own affair: the
last one counts.

A cell with `colspan` or `rowspan` is merged with the cells beside or below
it. Those cells stay `null`.

Columns are as wide as their content needs, unless a width is given. A text
alone in its row, such as a title, does not widen its column.

## Styles

A style is a set of properties with a name. A cell, row, column, table
column or sheet names styles with `style` and can add properties of its own.
A style may build on others with `extends`. The style named `default`
applies to every cell.

```json
"styles": {
  "default": { "font": "Aptos", "size": 11 },
  "money": { "format": "#,##0.00" },
  "total": { "extends": "money", "bold": true, "border": { "top": "thin", "bottom": "double" } }
}
```

| Property | Meaning |
| --- | --- |
| `font`, `size` | The font family and its size in points. |
| `bold`, `weight`, `italic`, `strike` | The cut of the font. |
| `underline` | `true`, `"single"`, `"double"`, `"accounting"`, `"double-accounting"`. |
| `script` | `"super"` or `"sub"`. |
| `color` | The colour of the text: `"#1F3864"`, `"rgb(31, 56, 100)"` or a CSS name. |
| `fill` | The fill: a colour, or `{ "pattern", "color", "background" }`. |
| `border` | A line style for all sides, or an object with `top`, `bottom`, `left`, `right`, `diagonal_up`, `diagonal_down`; each a style such as `"thin"`, `"medium"`, `"thick"`, `"double"`, `"dashed"`, `"dotted"`, `"hair"`, or `{ "style", "color" }`. |
| `align`, `valign` | `"left"`, `"center"`, `"right"`, `"justify"`, and `"top"`, `"middle"`, `"bottom"`. |
| `wrap`, `shrink`, `rotate`, `indent` | How text sits in the cell. |
| `format` | The number format: a name or a format code. A bare minus in the code of a number is written as `\-`, as Excel does when it saves; it looks the same. |
| `locked`, `hide_formula` | For protected sheets. |

Looks lie on top of each other in this order, later ones winning: the
`default` style, the sheet, the column, the row, the table column, the named
styles of the cell, the properties of the cell.

### Colours

A colour is `"#1a2b3c"`, `"#abc"`, `"rgb(20, 40, 60)"`, a name such as
`"navy"`, or a colour of the theme: `text`, `background`, `text2`,
`background2`, `accent1` to `accent6`. An object gives a shade of a colour:
`{ "base": "accent1", "lighter": 0.8 }` or `{ "base": "#1f3864", "darker":
0.25 }`, by any share from 0 to 1. A shade of a colour of the theme stays one:
it follows when somebody changes the theme in Excel. The shades that Excel's
own palette shows are, for `text2` and the accents, `lighter` by 0.8, 0.6 and
0.4 and `darker` by 0.25 and 0.5.

### Number formats

A format is a name or a format code as in Excel, such as `"#,##0.00"`,
`"0.0%"` or `"yyyy-mm-dd"`. Format codes are written the English way, with a
point for decimals; Excel shows them the way of the reader's language.

The names: `general`, `integer`, `number`, `currency`, `accounting`,
`percent`, `percent1`, `percent2`, `date`, `date-long`, `time`,
`time-seconds`, `datetime`, `duration`, `scientific`, `fraction`, `text`,
`year-month`. `date` and `currency` follow `lang`, `region` and `currency`.
`percent` shows as many decimals as the values need: 0.19 is 19% and 0.036 is
3.6%. A given value that needs more than four, such as 0.1234567, shows two; a
calculated one that does not come out even with two, such as a third, shows one,
or two below 1%. The cells of a column that have the format show the same
number of decimals. `percent1` and `percent2` always
show one and two, `"0%"` none. In axes, labels and pivot tables, and under
`conditional`, `percent` shows none.
Dates, times and durations get their format by themselves.

## Formulas

Formulas are written as in Excel in English: function names in English,
arguments separated by commas, numbers with a point. The leading `=` may be
left out.

Every formula is checked before anything is written: that it can be read,
that its functions exist and get the right number of arguments, that the
sheets, names, tables and columns it refers to exist, and that formulas do
not need each other in a circle. Any of these is an error.

A formula that reads a cell or a range in which nothing stands, and a name that
stands for one, give a warning with the address, and with a number close by if
there is one: mostly it is a slip by a row or a column. Nothing is said where
the formula asks about the cell (`A1=""`, `A1>0`, `ISBLANK`, `COUNTA`), where
the cell has a rule for input or is not locked, of a gap in a list, where
another formula of the column reads the same way and finds something, and of
references to columns of tables.
Ten formulas and ten names are told one by one, the others are counted.

A word that is right in itself but has no effect where it stands, such as an
axis for a pie chart or `count` for a condition that does not count, gives a
warning with its path.

Every formula is then calculated, and the result is stored with it, so that
programs that show a workbook without calculating show the right values. A
result that is an error value, such as `#DIV/0!`, is reported as a warning
with its cell. What Heseb cannot calculate is reported as a warning too and
left to Excel, which calculates everything again when it opens the file:

- `RAND`, `RANDBETWEEN`, `RANDARRAY`, and `TODAY` and `NOW` without `now`
- functions that ask a server or read something outside the cells: the
  `CUBE…` functions, `WEBSERVICE`, `IMAGE`, `STOCKHISTORY`, `RTD`,
  `TRANSLATE`, `DETECTLANGUAGE`, `COPILOT`, `INFO`, and `CELL` when it is
  asked for more than the row, the column, the contents, the type or the
  address of a cell it is given
- functions that follow the language of the system: `ASC`, `DBCS`,
  `PHONETIC`, `USDOLLAR`, and the functions that count bytes, such as `LENB`,
  for letters beyond ASCII
- `MID` and `REPLACE` where they cut a sign in two that takes two places, such
  as most emoji; `LEFT` and `RIGHT` count it whole, as in Excel
- `FILTERXML` and `EUROCONVERT`
- `FORECAST.ETS` and its relatives when they are to find the season by
  themselves and it is not plain (give the season: `12` for months, `0` for
  none), and for times at uneven distances
- `LINEST` and its relatives when the variables depend on each other
- `ODDLPRICE` and `ODDLYIELD` when the last coupon falls on the last day of a
  month, and `AMORLINC` and `AMORDEGRC` for a part of the first period

`REGEXTEST`, `REGEXEXTRACT` and `REGEXREPLACE` are calculated with a search
of Heseb's own that reads patterns as PCRE2 does, which Excel uses: groups,
also with names, looks ahead and behind, references back, lazy and possessive
repeats, flags such as `(?i)`, kinds of letters such as `\p{L}`. `\w` takes
"é" and "ß" as letters, and upper and lower case are known beyond A to Z. A
pattern that is not valid gives `#VALUE!`, as in Excel. Rarer things are left
to Excel with the reason: patterns that call themselves, `\K`, groups with
alternatives numbered anew (`(?|…)`), conditions in the replacement, and
searches that take too long.

`CODE` and `CHAR` number the letters beyond ASCII as Excel for Windows does;
Excel for Mac numbers them otherwise. `UNICODE` and `UNICHAR` are the same
everywhere.

Whole columns such as `A:A` count with all their rows, also in `VSTACK`,
`TAKE` and `SCAN`. `A1:.A99`, `A1.:A99` and `A1.:.A99` leave out the empty
cells at the end, at the beginning or at both. `TEXT` shows numbers as Excel
does, with fractions, exponents and conditions, and months and days in the
language a format names: `"[$-407]mmmm"` is German. A text that says a number,
such as `"12.5"`, is shown as that number. A format for which the result is not
known, such as `"@"` for a number with many digits, is left to Excel, and so are
amounts such as `"€5"` and dates with the names of months read from a text,
which depend on the region of the system.
Where the size of a result is not known, as with `RANDARRAY`, formulas that read
the empty cells below it or beside it are left to Excel as well.

Numbers are treated as Excel treats them, which is not always what
arithmetic says. Digits after the fifteenth are cut off when a number is read.
`ROUND`, `INT`, `TRUNC`, `CEILING` and their relatives look at fifteen digits
only, so that `INT(19.99*100)` is 1999. `MOD` gives `#NUM!` once the quotient is
above about 1.1E+12. Functions that search step by step for their result, such
as `XIRR`, `YIELD` and `RATE`, agree with Excel to about eight digits.

These rules were found by asking Excel for Mac (16.118, in German) itself: of
26,500 formulas over every function Heseb calculates, 26,056 gave the same, 412
were left to Excel, and 21 differed, nearly all because a German Excel writes
some texts in its language. What a formula gives in a text may depend on the
language in this way: formats such as `"yyyy"` in `TEXT`, and references in
the R1C1 form in `INDIRECT` and `ADDRESS`.

`WEBSERVICE`, `IMAGE`, `RTD`, the `CUBE…` functions, `STOCKHISTORY`,
`TRANSLATE`, `DETECTLANGUAGE` and `COPILOT` send what they are given out of
the workbook once Excel calculates them, and `HYPERLINK` may lead to a file or
a program. A warning names them. With `--closed`, or `closed` in the limits of
the library, they are errors; `HYPERLINK` is then allowed where its address
begins with a text such as `"https://"` or `"mailto:"`, or names a place in
the workbook as `"#Sheet!A1"`. After a `"#"` the text must hold the sheet
already if more is joined on: `"#Sheet!A"&B1`.

`GROUPBY` and `PIVOTBY` are calculated with one or several functions, such as
`SUM`, `HSTACK(SUM,AVERAGE)`, `PERCENTOF` or a `LAMBDA` of one or two
parameters: over one or several columns of groups and of values, with totals,
subtotals over two levels, shares of rows, columns or parents, sorted by groups
or by results, filtered. The layout follows results that Excel itself stored:
87 formulas from practice workbooks of other authors give the same cells. An
Excel in another language uses its own words for "Total" and "Grand Total" once
it calculates. What no such workbook shows is left to Excel, with the reason:
among others totals across several columns of values, totals of functions below
each other (`VSTACK`), subtotals over three levels, groups that do not lie in
each other, and groups with equal results sorted by these results.

A `LAMBDA` can be called at once, `LAMBDA(x,x+1)(5)`, can have parameters
that may be left out, `LAMBDA(x,[y],IF(ISOMITTED(y),x,x+y))`, and functions
that take a `LAMBDA` also take the name of a function, `BYROW(B2:D9,SUM)`.
A `LAMBDA` under `names` may call itself. Where a formula goes deeper into
itself than about 50 calls, its result is left to Excel.

Formulas can refer to cells and ranges (`B2`, `$B$2`, `B2:C9`, `B:B`), other
sheets (`Data!B2`, `'My sheet'!B2`, `Jan:Dec!B2`), names, and tables
(`Sales[Amount]`, `[@Amount]` in the same row, `Sales[#Totals]`). Formulas
that give several values, such as `=SORT(A2:A9)`, fill the cells below and
beside them, as in Excel. References to other workbooks are not accepted.

## Tables

A table is a block of rows under a header. Excel shows it with filter
buttons and stripes, and formulas can name its columns.

```json
{ "name": "Orders", "at": "A3",
  "columns": [
    { "name": "Item", "total_label": "Total" },
    { "name": "Net", "format": "currency", "total": "sum" },
    { "name": "Tax", "formula": "=[@Net]*TaxRate", "format": "currency", "total": "sum" }
  ],
  "rows": [["Desk", 320], ["Chair", 140]] }
```

| Property | Meaning |
| --- | --- |
| `name` | The name used in formulas. By default `Table1`, `Table2` and so on. |
| `at` | The top left cell. By default below what the sheet already holds. |
| `columns` | The columns: a name, or an object with `name`, `field`, `formula`, `total`, `total_label`, `total_formula`, `width`, `style`, `header_style` and style properties. |
| `rows` | The rows: arrays in the order of the columns, or objects by column name. |
| `from` | The name of data under `data` to take the rows from, instead of `rows`. `field` says which key of the data a column shows. |
| `totals` | Whether there is a totals row. By default there is one when a column has a total. |
| `style` | `"light1"` to `"light21"`, `"medium1"` to `"medium28"`, `"dark1"` to `"dark11"`, or `"none"`. |
| `filter` | Whether the header has filter buttons (it has by default), or an object with what is shown by column; see [Filters](#filters). |
| `sort` | The columns the rows are sorted by, the most important first: a name, `{ "column": "Net", "descending": true }`, or a list of these. |
| `header`, `banded_rows`, `banded_columns`, `first_column`, `last_column` | Parts of the look. |

A column with a `formula` is calculated in every row; its cells are left out
of the rows. `total` is one of `sum`, `average`, `count`, `count-numbers`,
`min`, `max`, `stddev`, `var`.

A heading stands like its column: to the right over numbers and dates, to the
left over texts. The same goes for a row of nothing but texts that is bold or
kept in place by `freeze`, right above its data, outside of tables. An `align`
or `indent` of your own, in `header_style` or in the style of the cell, always
wins.

In a column with a date format, a text such as `"2026-01-31"` becomes a
date. That is the one place where a text does not stay text, because JSON
data has no dates of its own.

Rows need not be written out. `from` takes them from `data`, which holds
lists of objects, or columns and rows:

```json
{ "heseb": 1,
  "data": { "orders": [{ "article": "Desk", "net": 320 }, { "article": "Chair", "net": 140 }] },
  "sheets": [{ "name": "Orders", "tables": [{ "from": "orders",
    "columns": [{ "name": "Item", "field": "article" }, { "name": "Net", "field": "net", "total": "sum" }] }] }] }
```

Data can also come from outside: `heseb render book.json --data data.json -o
book.xlsx`, or `parse_with_data` in the library. The file holds an object like
`data`, and is laid over the `data` of the workbook: the same workbook serves
every month with the numbers of that month. Such a file is read row by row
and is never in memory as a whole, unless the workbook has placeholders, so
large tables belong there; in the
library, `parse_with_data_from` takes any reader.

A table in CSV comes with `--csv orders=orders.csv`, as often as there are
tables, and becomes the list `orders`; it replaces a list of that name in
`data`. Two columns of the same name are an error, also where nothing uses
them. For a table with `from`, the fields carry the names written in the
first line. Placeholders name them as `--csv` does in Medu, with `_` for what
cannot stand in a path: `Unit price` is `{{it.Unit_price}}`. Comma,
semicolon, tab or bar counts if it gives every line as many cells as the
first; where two do, `--separator ";"` (or `tab`) decides. The text has to be
UTF-8. Where placeholders are filled, the names must also differ in this form.
A column whose cells with digits are all written like numbers holds numbers;
`007` is always a text, and so is `=1+1`. Where `1.234` could be read in two
ways and no other cell settles it, reading stops until `--decimal ,` (or `.`)
says how the numbers are written. A code such as `1.10` looks like a number
too: `--csv-text orders.Code` keeps that column as it is written. An empty
cell stays empty. In the library, `csv::table` reads such a table and `parse_with`
takes it.

`sort` puts the rows in order when the file is made: numbers, then texts,
then true and false; empty cells come last either way, and equal rows keep
their order. Texts are ordered as in a dictionary: signs, digits, letters, and
"Ä" beside "A"; hyphens and apostrophes count only where texts are the same
without them. That is the order Microsoft describes. Excel for the Mac has
another one for signs and counts hyphens and apostrophes, so a formula whose
result hangs on that, such as `="co-op"<"coop"`, is left to the Excel that
opens the file. So is one for which two texts are the same only to some: Excel
for the Mac takes "ß" for "ss", and a space that does not break for any other.
Languages that order their letters otherwise, such as Swedish,
are not told apart. Calculated columns can be sorted by as well, if what they
give does not change with the order, as a running total does. A formula in a
cell of the table is written for the place its row has in the input; where it
names a row of the table it follows that row, and it cannot name some of them
at once. In tables that join an existing workbook only columns with given
values can be sorted by.

## Charts

```json
{ "type": "column", "at": "E2", "title": "Revenue by month", "data": "A1:C13" }
```

`data` names a block of cells with the categories in its first column and
the name of a series at the top of each further column. Instead of it,
`series` lists them one by one:

```json
{ "type": "line", "series": [
  { "name": "Revenue", "values": "Sales[Revenue]", "categories": "Sales[Month]" },
  { "name": "Margin", "values": "Sales[Margin]", "categories": "Sales[Month]", "axis": "secondary" }
] }
```

| Property | Meaning |
| --- | --- |
| `type` | `column`, `bar`, `line`, `area`, `pie`, `doughnut`, `scatter`, `bubble`, `radar`, `stock`, and the [kinds of 2016](#the-kinds-of-2016) `waterfall`, `treemap`, `sunburst`, `histogram`, `pareto`, `box-plot`, `funnel`. |
| `at`, `width`, `height` | The cell of the top left corner, and the size in pixels. |
| `title`, `legend`, `labels`, `alt` | The title, the place of the legend (`right`, `left`, `top`, `bottom`, `top-right` or `false`), labels at the points, and a description. |
| `stacked` | `true`, or `"percent"`. |
| `x_axis`, `y_axis`, `y2_axis` | `title`, `min`, `max`, `step`, `format`, `gridlines`, `reverse`, `log`, `hidden`. |
| `colors` | The colours of the series in turn; of the slices in a pie. |
| `hole`, `gap`, `overlap`, `smooth`, `markers`, `style` | Details of the kind. |

A series has `name` (a text, or a cell as `"=Data!B1"`), `values`,
`categories` (the x values in a scatter or bubble chart), `sizes` (in a
bubble chart), `type` (a `line` on a `column` chart makes a combined chart of
two kinds), `axis`, `color`, `line_width`,
`smooth`, `markers`, `labels` and `trendline`.

`x_axis` is always the axis of the categories and `y_axis` that of the
values, also in a `bar` chart, where the categories run up the side.

A `stock` chart takes three series in the order high, low, close, or four in
the order open, high, low, close. It draws a line from high to low for every
category; with three series the close is marked, with four a bar runs from
open to close. If the categories are dates, the axis is a date axis.

A `bubble` chart has the x values of a series in `categories`, the y values
in `values` and the sizes in `sizes`, all three of the same length. As `data`,
its block has the x values in the first column and then two columns per
series: the y values and the sizes. Bubbles with a negative size are drawn
only with `"negative_bubbles": true`, without a fill. `bubble_scale` makes all
of them larger or smaller, from 1 to 300 per cent.

```json
{ "type": "bubble", "series": [
  { "name": "Products", "categories": "B2:B9", "values": "C2:C9", "sizes": "D2:D9", "labels": "size" }
] }
```

`labels` is `true` for the values, a text naming the parts (`value`,
`category`, `series`, `percent` in pie and doughnut charts, `size` in bubble
charts), or an object with these parts, `format` and `position`. The places
depend on the kind: `center`, `inside-end`, `inside-base` and, unless stacked,
`outside-end` for columns and bars; `center`, `above`, `below`, `left`, `right`
for lines, points, bubbles and stocks; `center`, `inside-end`, `outside-end`,
`best-fit` for a pie; none for the others. An object that names no part, such
as `{ "format": "0%" }`, shows the value.

### The kinds of 2016

```json
{ "type": "waterfall", "data": "A1:B6", "totals": ["Start", "End"], "colors": ["#2e7d32", "#c62828", "#546e7a"] },
{ "type": "treemap", "data": "A1:C20" },
{ "type": "histogram", "data": "D1:D200", "bin_width": 5 },
{ "type": "box-plot", "data": "A1:C60", "quartiles": "inclusive" }
```

Excel 2016 and newer versions draw these charts. Other programs, LibreOffice
and Numbers among them, do not know them and show a box that says so. Excel
works out the steps, ranges and quarters itself; Heseb checks what it can
without drawing: that the cells are there, that totals are categories of the
chart and that the words fit the kind.

| `type` | What it shows | Words of its own |
| --- | --- | --- |
| `waterfall` | How a sum comes about step by step. | `totals`: the categories that stand on the axis, by name or by the cell of their value. `connectors`: `false` for no lines between the columns. `colors`: for what rises, what falls and the totals. |
| `treemap`, `sunburst` | Parts of parts, as tiles or rings. All columns of `data` but the last are levels, the outermost first, up to 8; an empty cell repeats the one above. | `headings` of a treemap: `banner`, `overlapping` or `none`. `colors`: for the parts of the first level. |
| `histogram` | How often values occur. `data` is one column with a header. | `bins` (their number) or `bin_width`; `underflow`, `overflow`: all values up to or above this in one range. |
| `pareto` | What counts most, with the share summed up. Categories are added up and sorted; without them ranges are counted as in a histogram. | As for a histogram, if there are no categories. |
| `box-plot` | How values spread, for each category and series. | `quartiles`: `exclusive` (the default) or `inclusive`, as QUARTILE.EXC and QUARTILE.INC. `mean`, `outliers`: `false` hides them. `mean_line`, `inner_points`: `true` shows them. |
| `funnel` | What is left from step to step. | |

Only a box plot has more than one series. `title`, `legend`, `labels`, `alt`,
`gap`, the size and, where there are some, the axes are said as for other
charts; a logarithmic or turned axis and a second one there are not.

Number formats in these charts have a catch: Excel reads points and commas in
them as they are typed in its own language, so `#,##0.0` shows nonsense in a
German Excel. Without a `format` the numbers look as in their cells, and that is
right everywhere. A format with such signs is written for the language of the
workbook, and a warning says so.

Maps coloured by country or region are not among them: Excel asks a server for
the shapes of the land, and Heseb makes no files that need one.

## Pictures

```json
"images": [
  { "src": "logo.png", "at": "F1", "width": 160, "alt": "The company logo" },
  { "src": "data:image/png;base64,iVBORw0KGgo...", "at": "A20", "alt": "" }
]
```

A picture is a PNG, JPEG, GIF or BMP. `src` is the name of a file the caller
handed over (`--file` on the command line, `Files` in the library), or a
`data:` address with the file in base64. Heseb never opens a file or a web
address because the JSON names it; a name that was not handed over is an
error. What kind of picture a file is, is told from its content, not from
its name.

| Property | Meaning |
| --- | --- |
| `src` | The name of a file handed over, or a `data:` address. |
| `at` | The cell of the top left corner. By default A1. |
| `width`, `height` | The size in pixels. With one of them the other follows from the picture's shape; with none the picture has its own size. |
| `alt` | A description for people who cannot see the picture; `""` marks a picture that is only decoration. |
| `link` | Where a click leads, as for a cell. |

The pixels are stored as they are, and once, however often the file is used.
What else the file tells is left out: the place and time of a photo, the
camera, comments, previews, and what follows behind its end. Colours, density
and how a JPEG is to be turned stay. A colour profile keeps its name, but not
what it says about the device it was made for.

## Text boxes

```json
"text_boxes": [
  { "text": "All amounts in EUR.\nAs of 31 March.", "at": "H2", "width": 220, "height": 60,
    "fill": "#fff8dc", "line": false, "align": "center middle" }
]
```

A text box floats above the cells.

| Property | Meaning |
| --- | --- |
| `text` | The text. `\n` starts a new line. |
| `at`, `width`, `height` | The cell of the top left corner, and the size in pixels (240 by 96 by default). |
| `font`, `size`, `bold`, `italic`, `underline`, `color` | The look of the text. |
| `fill` | The colour inside, or `false` for a box one can see through. |
| `line`, `line_width` | The colour of the line around, or `false` for none, and its width in points. |
| `align` | `left`, `center` or `right`, and `top`, `middle` or `bottom`. |
| `alt` | A description for people who cannot see the box, up to 255 characters as for charts and pictures. |

## Shapes and lines

```json
"shapes": [
  { "shape": "rounded", "text": "Goal reached", "at": "H6", "width": 160, "height": 48,
    "fill": "accent1", "color": "white", "bold": true },
  { "shape": "line", "at": "F3", "to": "H6", "end": "triangle", "line_width": 1.5 }
]
```

`shape` is one of `rect`, `rounded`, `ellipse`, `triangle`, `diamond`,
`arrow_right`, `arrow_left`, `arrow_up`, `arrow_down`, `chevron`, `pentagon`,
`star`, `hexagon`, `cloud`, `callout`, `heart`, `plus`, `pill` and `line`, or
one of the DrawingML names Heseb knows, such as `flowChartDecision`,
`flowChartTerminator`, `leftBrace` or `cube`.

A shape takes the properties of a text box. Its text is optional and stands in
the middle. Without a `fill` one can see through it, and it has a thin line;
with a fill it has none unless `line`, `line_width` or `dash` ask for one.
`dash` is `solid`, `dotted`, `dashed`, `dash-dotted` or `long-dashed`.

A `line` runs from the top left corner of the cell `at` to that of the cell
`to`, in any direction, and moves with these cells. Instead of `to` it can have
a `width` and a `height` in pixels; without a height it is level. `start` and
`end` are `none`, `arrow`, `triangle`, `circle` or `diamond`. The colour of a
line is `line`; it has no text and no properties of text.

`rotate` turns a shape with its text around its middle, clockwise in degrees:
`"rotate": 90` stands it on its right side. `at`, `width` and `height` are
those before it is turned. A shape that would then stand above or left of
the sheet is moved in, as far as a quarter turn needs it. A line is not turned;
it says where it ends.

## Rules for input

`validations` on a sheet say what people may type into cells.

```json
"validations": [
  { "range": "A2:A50", "allow": "list", "values": ["open", "done"] },
  { "range": "B2:B50", "allow": "whole", "min": 1, "max": 100,
    "error": { "title": "Quantity", "text": "From 1 to 100, please." } },
  { "range": "C2:C50", "allow": "date", "min": "2026-01-01" },
  { "range": "D2:D50", "allow": "custom", "formula": "=LEN(D2)=4" }
]
```

`allow` is `list`, `whole`, `decimal`, `date`, `time`, `text-length`,
`custom` or `any`. A list has `values`, or a `source` of cells such as
`"Lists!A1:A9"`. The others have bounds: `min` and `max` (alone or
together), `equal`, `not_equal`, `greater`, `less`, or `outside` with two
values. A bound is a number, a date or a time, or a formula starting with
`=`. `prompt` is shown when the cell is selected, `error` when a value is
refused; `error_style` is `stop`, `warning` or `information`. `blank` and
`dropdown` are on by default. Several ranges are given as a list.

## Looks that depend on values

`conditional` on a sheet gives cells a look when a condition holds, or
shows their values as colours, bars or icons. Each entry has a `range` and
exactly one of `when`, `formula`, `scale`, `bar` and `icons`.

```json
"conditional": [
  { "range": "D2:D99", "when": "<", "value": 0, "color": "#9C0006", "fill": "#FFC7CE" },
  { "range": "A2:F99", "formula": "=$F2=\"late\"", "bold": true },
  { "range": "E2:E99", "scale": ["#F8696B", "#FFEB84", "#63BE7B"] },
  { "range": "C2:C99", "bar": "#638EC6" },
  { "range": "B2:B99", "icons": "3-arrows" }
]
```

`when` is one of `=`, `<>`, `>`, `>=`, `<`, `<=` (with `value`), `between`
and `not-between` (with `min` and `max`), `blank`, `not-blank`, `error`,
`not-error`, `duplicate`, `unique`, `top` and `bottom` (with `count` and
`percent`), `above-average`, `below-average`, `contains`, `not-contains`,
`begins-with`, `ends-with` (with a text as `value`), and the times
`yesterday`, `today`, `tomorrow`, `last-7-days`, `last-week`, `this-week`,
`next-week`, `last-month`, `this-month`, `next-month`.

The look is given with `style` and style properties. Excel lets a condition
change colours, bold, italic, underline, strike, the fill, borders and the
number format, but not the font, its size or the alignment.

## Sparklines

```json
"sparklines": [{ "at": "N2:N13", "data": "B2:M13", "type": "line", "high": true }]
```

`at` is a cell, or a row or column of cells for one sparkline each; `data`
then has a row or a column for each of them. `type` is `line`, `column` or
`win-loss`. `color`, `line_width`, `markers`, `high`, `low`, `first`,
`last`, `negative`, `axis` and `same_scale` set the details.

## Filters

`"filter": "A1:F200"` puts filter buttons on the first row of a range that
is not a table. An object also says what the filter lets through:

```json
"filter": { "range": "A1:F200", "columns": {
  "Region": { "only": ["East", "West"] },
  "Amount": { "when": ">=", "value": 1000 },
  "Day":    { "when": "between", "min": { "date": "2026-01-01" }, "max": { "date": "2026-03-31" } }
} }
```

A column is named by its header in the first row of the range, or by its
letter. It has either `only` or `when`:

- `only` lists what is shown: texts as the cells show them, and numbers;
  `null` stands for empty cells. Upper and lower case count as the same.
- `when` is one of `=`, `<>`, `>`, `>=`, `<`, `<=` (with `value`: a number, a
  text, or a date as `{ "date": "2026-03-01" }`), `between` and `not-between`
  (with `min` and `max`), `contains`, `not-contains`, `begins-with`,
  `not-begins-with`, `ends-with`, `not-ends-with` (with a text as `value`),
  `blank` and `not-blank`. In a text, `*` and `?` mean themselves.

A row is shown if it passes in every column. Heseb hides the other rows
itself, also where the values come from formulas, so the file opens already
filtered; in Excel the filter can be changed or cleared as usual. Let the
range end with the last row of the content.

A table takes the same conditions, without a range:

```json
"filter": { "Region": { "only": ["East"] }, "Net": { "when": ">", "value": 100 } }
```

`SUBTOTAL`, and with it the totals row of a table, leaves out the rows a
filter hides. Formulas are calculated first, then rows are hidden, then
everything is calculated once more if a formula minds hidden rows.

`contains`, `begins-with`, `ends-with` and their opposites look at texts; a
number never contains anything, as in Excel. Where the result of a formula is
not known here, for example because it asks for the time and no `now` is given,
the row stays visible and a warning says how many there are. A row hidden by
hand inside a filter that is at work counts as hidden by the filter, since a
file cannot tell the two apart.

## Slicers

```json
"slicers": [
  { "table": "Sales", "column": "Region", "at": "H2" },
  { "table": "Sales", "column": "Year", "at": "H16", "width": 260, "height": 90,
    "buttons": 3, "title": "Which year?", "style": "dark2" }
]
```

A slicer shows a button for each value of a column. With `table` it filters a
table of the same sheet, with `pivot` pivot tables; these are described
below. A table needs its header row and its filter buttons; what its
`filter` lets through is what the slicer shows as chosen. `width` and
`height` are in pixels (192 by 256 unless given), as is `button_height` (25);
`buttons` says how many stand side by side. A slicer is 8 to 10000 pixels wide
and high. `title` is a text, or `false` for
none; by default it is the name of the column. `style` is `light1` to `light6`
or `dark1` to `dark6`. Excel shows slicers of tables since 2013; programs that
do not know them show a box with the name of the column.

```json
"slicers": [
  { "pivot": "Revenue", "column": "Region", "at": "H2" },
  { "pivot": ["Revenue", "Orders"], "column": "Year", "at": "H16" }
]
```

`pivot` is the `name` of a pivot table, which may stand on another sheet, or a
list of several that are filtered together; these have the same source. The
column is any of the source, also one that stands nowhere in the pivot table.
What the `filter` of the pivot tables lets through is what the slicer shows as
chosen, so all of one slicer have the same `filter` for its column. Two
slicers for the same column of a pivot table name the same pivot tables.

## Timelines

```json
"timelines": [
  { "pivot": ["Revenue", "Orders"], "column": "Day", "at": "H2",
    "level": "quarters", "title": "When?", "style": "light2" }
]
```

A timeline is a bar of dates over which people choose the days a pivot table
counts, from one day to another. `pivot` names one pivot table or several of
the same source, as for slicers; `column` is a column of the source that holds
dates, also one that stands nowhere in the pivot table. Empty cells may be among
them, other texts and numbers not. `level` is what the bar shows: `years`,
`quarters`, `months` (unless given) or `days`. `width` and `height` are in
pixels (480 by 144 unless given), `title` is a text or `false`, `style` is
`light1` to `light6` or `dark1` to `dark6`. A timeline is shown by Excel since
2013; other programs show a box with the name of the column.

The days chosen are those the pivot tables' `filter` names for the column, and
only as `between`, by whole days:

```json
"filter": { "Day": { "when": "between", "min": { "date": "2026-01-01" }, "max": { "date": "2026-03-31" } } }
```

A time on the last day counts, as in Excel. Without a `filter` all days count.
The days begin on 1 March 1900, as Excel counts them, and in a workbook that
counts from 1904 on 1 January 1904. The pivot tables of one timeline choose
the same days. A pivot table has one timeline for a column, and no slicer for
it as well, but may have timelines for several columns; the other filters of
the table work after the days are chosen, as a `top` filter does. Pivot tables with a timeline are written for Excel 2013 and later.

## Pivot tables

```json
"pivots": [
  { "source": "Sales", "at": "A3",
    "rows": ["Region"], "columns": ["Item"], "filters": ["Month"],
    "values": [{ "field": "Volume", "function": "sum", "name": "Total volume", "format": "#,##0" }],
    "style": "medium4", "layout": "tabular" }
]
```

A pivot table sums up a table or a range, and people can rearrange it in
Excel.

| Property | Meaning |
| --- | --- |
| `name` | The name, by which slicers call it. Without one it is `PivotTable1`, `PivotTable2` and so on, in the order of the file. |
| `source` | A table by its name, or a range with its header row, such as `"Data!A1:D200"`. Every column needs a header, and no two the same. |
| `at` | The cell of the top left corner. Filter fields stand there, and the table two rows below them. |
| `rows`, `columns`, `filters` | The fields down the side, across the top, and those that filter the whole table, by their headers. A field stands in one place. An object such as `{ "field": "Date", "by": "months" }` puts values together, see below. |
| `filter` | The labels that count, by field: `{ "Region": { "only": ["East", "West"] } }`. `null` stands for empty cells. |
| `values` | The fields summed up: a header, or `{ "field", "function", "name", "format", "show_as" }`. The functions are `sum`, `count`, `average`, `max`, `min`, `product`, `count-numbers`, `stdev`, `stdevp`, `var`, `varp`. |
| `calculated` | Fields worked out from others by a formula, by name, see below. |
| `style` | `light1` to `light28`, `medium1` to `medium28`, `dark1` to `dark28`, or `none`. |
| `layout` | `compact`, `outline` or `tabular`. |
| `row_totals`, `column_totals` | Whether each row and each column ends with a total. |

With `show_as` a value shows something else than its number, such as its part
of the whole:

```json
"values": [
  { "field": "Amount", "name": "Total" },
  { "field": "Amount", "name": "Part", "show_as": "percent-of-total" },
  { "field": "Amount", "name": "Change", "show_as": "percent-difference", "along": "Year", "from": "previous" }
]
```

| `show_as` | What is shown |
| --- | --- |
| `percent-of-total`, `percent-of-row`, `percent-of-column` | The part of the grand total, or of the total of the row or the column. |
| `percent-of-parent-row`, `percent-of-parent-column` | The part of the group around it. |
| `percent-of-parent` | The part of the group of the field `along`. |
| `difference`, `percent-difference`, `percent-of` | How it compares with another label of the field `along`: `from` is the label, or `previous`, which holds if it is left out, or `next`. |
| `running-total`, `running-percent` | What has come together up to this label of `along`, as a number or as a part. |
| `rank-smallest`, `rank-largest` | The place among the labels of `along`. |
| `index` | The weight of the cell: cell × grand total ÷ (total of the row × total of the column). |

`along` is a field in `rows` or `columns`, and may be left out if there is
only one. Parts have the format `0.00%` unless `format` says otherwise. Places
that have nothing to compare with stay empty, as in Excel. What
`GETPIVOTDATA` gives for such a value is left to Excel.

### Groups

A field may put its values together instead of showing each: dates by a part
of them, numbers by steps.

```json
"rows": [
  { "field": "Date", "by": "years" },
  { "field": "Date", "by": "months" }
],
"columns": [{ "field": "Age", "by": 10, "from": 20, "to": 79 }]
```

| Property | Meaning |
| --- | --- |
| `field` | The header of a column of numbers or dates. Empty cells may stand among them; texts may not. |
| `by` | For dates `years`, `quarters`, `months`, `days`, `hours`, `minutes` or `seconds`, or a number of days, such as 7 for weeks. For other numbers the size of the steps. |
| `from`, `to` | Where the groups begin and end: a number, or a date as `{ "date": "2026-01-01" }`. By default the lowest and the highest value. |

A column counts as dates if its cells have a date format. One column may be
put together in several ways, each a field of its own, such as years and
months; the column itself may stand in the table as well. Steps go with no
other groups of the same column. All groups of a column begin and end at the
same place.

Each part of a date is a field of its own named after the column, such as
`Months (Date)`, or `Monate (Date)` with `"lang": "de"`; `filter`, `along` and
slicers know it by either name. Numbers put together keep the name of their
column. The labels are those of Excel: `Jan` to `Dec`, `Qtr1` to `Qtr4`,
years, days as `1-Jan`, and for steps `0-9`, `10-19` and so on; a last step
that ends right at `to` takes it in, as `20-30`. Values before the start are
`<20` and after the end `>79`, and empty cells stand among those before, or
are `(blank)` if the groups begin at the lowest value. Only groups that hold
something are shown.

`filter` picks groups by `only`, with the labels as Excel writes them in
English or German, `Q1` for a quarter or a year as a number; by `top` and
`bottom`; or by a condition on a value with `by`. `difference` and its kin
compare with a group by its label in `from`. What `GETPIVOTDATA` gives for a
group is left to Excel; the totals of a table with groups it gives.

A pivot table with groups has a source of its own in the file, shared with
others that have the same source and the same groups. A slicer filters only
pivot tables with the same groups.

### Calculated fields

A calculated field is a formula over the columns of the source, and over other
calculated fields. It is summed up like a column in `values`, by its name:

```json
"calculated": {
  "Revenue": "=Qty*Price",
  "Margin": "=(Revenue-Cost)/Revenue",
  "Per unit": "=IFERROR(Revenue/'Units sold',0)"
},
"values": ["Revenue", { "field": "Margin", "format": "0.0%" }]
```

As in Excel, the formula is worked out from the sums: for each place of the
table every column it reads is summed up first, and then the formula is
applied to those sums. So `Qty*Price` for East is the sum of the quantities
times the sum of the prices, not the sum of each row's product, and the grand
total is worked out the same way from the totals. Empty sums count as 0, a
condition gives 1 or 0, and dividing by 0 gives `#DIV/0!`.

Names with spaces, or that look like a cell such as `A1`, stand in quotes:
`'Units sold'`. The formula reads fields only, not cells, and calls the
functions Heseb knows, newer ones too; a field may not read itself, also not
through others. Refused are lists such as `{1,2}`, functions that work on
cells, such as `ROW`, `INDIRECT` and `GETPIVOTDATA`, those that take only
ranges, such as `SUMIF` and `MAXIFS`, which Excel does not open there, and
those that change by the moment, such as `RAND` and `TODAY`.
A pivot table has up to 64 calculated fields. They are summed up only: they
stand in no `rows`, `columns` or `filters`, have no other function than `sum`
and no slicer. `filter` by `top` or a condition with `by` takes their numbers
like others, and `show_as` too. `GETPIVOTDATA` gives them, worked out from
the sums the same way.

A pivot table with calculated fields has a source of its own in the file,
shared with others that have the same source, groups and calculated fields.
A slicer filters only pivot tables with the same ones.

### What Excel does with them

Heseb works out the numbers and puts them into the cells, so that programs
that do not calculate pivot tables show them too. **Excel works them out again
when it opens the file** and may lay out details its own way; it then asks to
save the file on closing. Labels stand in order: numbers, texts, then
`(blank)` for empty cells. Texts are in the order of the alphabet, names of
months and weekdays in that of the year and the week if a field has nothing
else. The words around them, such as `Grand Total` and
`Sum of Volume`, are English, or German with `"lang": "de"`. If a column of
the source is headed `Sum of Volume` already, the heading is numbered, as
`Sum of Volume2`.

Formulas may read the cells of a pivot table, and have their result in the
file. A pivot table may also sum up the cells of another one: with the layout
`tabular` the headings of that one are the names of its fields. What is in a
circle, such as a source with a formula that reads its own pivot table, stays
without numbers until Excel opens the file, and a warning says so. Formulas
that look for the words around the labels, such as `Grand Total`, find nothing
once Excel has put them into its own language. Surer are
`GETPIVOTDATA("Amount",Sum!$A$3,"Region","North")` and reading the source with
`SUMIFS` and the like. The second argument of `GETPIVOTDATA` is the top left
corner of the table, below its filters; what the table does not show gives
`#REF!`. A pivot table stays empty until Excel opens the file, also with a
warning, if its source holds formulas Heseb does not calculate.

The file also lists the labels of each field and says of each line whether it
is a group, its total or the grand total, so that programs that read the table
without its source can tell them apart.

Heseb works out how far the table can grow from the labels in the source,
and reports whatever stands in that room, since Excel refuses to fill a
pivot table over other content. On a protected sheet Excel cannot work the
table out again; it keeps the numbers of the file, and Heseb warns.

`filter` picks labels of a field that stands in `rows`, `columns` or
`filters`, or that a slicer filters by. The other labels are left out of the
table and of its totals, and of what `GETPIVOTDATA` gives; in Excel they can be
ticked again. Upper and lower case count as the same, and a number may be given
as the cell shows it. A label the source does not hold is an error. Instead
of `only`, a condition picks the labels, with the words filters of tables have:

| Filter | What is shown |
| --- | --- |
| `{ "when": "begins-with", "value": "North" }` | The labels that begin with it. |
| `{ "when": ">=", "value": { "date": "2026-02-01" } }` | The dates from then on. |
| `{ "when": "top", "value": 5, "by": "Total" }` | The five labels with the highest `Total`, and those equal to the last of them. `bottom` takes the lowest. |
| `{ "when": ">", "value": 1000, "by": "Total" }` | The labels whose `Total` is greater. |

`by` is the heading or the field of one of the `values`; `top` and `bottom`
take the first one if it is left out. The numbers compared are those of a label in the whole table, after
the filters of other fields. Which labels these are is settled when the file
is made, as if somebody had ticked them: labels that come into the source
later are shown. A pivot table with a filter or a slicer
has to be worked out by Heseb, so a source with formulas Heseb does not
calculate is an error there.

## Printing

```json
"print": { "orientation": "landscape", "paper": "a4", "fit": { "width": 1, "height": 0 },
  "repeat_rows": "1:1", "footer": { "center": "Page {page} of {pages}" } }
```

| Property | Meaning |
| --- | --- |
| `orientation`, `paper` | `portrait` or `landscape`; `a3`, `a4`, `a5`, `b4`, `b5`, `letter`, `legal`, `tabloid`, `executive`. |
| `margins` | `left`, `right`, `top`, `bottom`, `header`, `footer`, in centimetres. |
| `scale` or `fit` | A size in per cent, or the pages to fit to; 0 means as many as needed. |
| `area`, `repeat_rows`, `repeat_columns` | What is printed, and what is repeated on every page. |
| `header`, `footer` | `left`, `center`, `right`. In them `{page}`, `{pages}`, `{date}`, `{time}`, `{file}` and `{sheet}` are filled in. |
| `gridlines`, `headings`, `center_horizontally`, `center_vertically`, `black_and_white`, `across_first`, `first_page` | Details. |
| `breaks_after_rows`, `breaks_after_columns` | Where new pages start: row numbers and column letters. |

A chart or a picture should not be cut in two by the edge of a page. Heseb
estimates where the pages end (for A4 and Letter if no `paper` is named). If
nothing is said of `scale`, `fit`, `area` or breaks, it starts a new page
before the drawing, or prints the sheet somewhat smaller, but not under half
its size. Where you did say something, that stays, and a warning names the
drawing that would be cut and says what to do. It is an estimate: the printer, its fonts and
heights of rows that Excel sets by itself can move an edge. Shapes and text
boxes are not looked at, and neither is a drawing below row 200,000 or, over
all sheets, after a million rows were measured.

Headings and pages are arranged in new workbooks only; changes to a workbook
that exists leave both as they are.

## Protection

`"protect": true` protects a sheet: locked cells cannot be changed. Cells
are locked unless their style says `"locked": false`. With an object,
`allow` lists what stays possible (`select-locked`, `select-unlocked`,
`format-cells`, `format-columns`, `format-rows`, `insert-columns`,
`insert-rows`, `insert-links`, `delete-columns`, `delete-rows`, `sort`,
`filter`, `pivot`, `objects`, `scenarios`) and `password` sets a password
for removing the protection.

Protection guards against changes by accident. Excel stores the password of
a sheet in a way that is easy to undo; it keeps nobody out who wants in, and
the content of the file stays readable.

## Limits

A workbook may have up to 1000 sheets, 4 million cells with content, 1000
tables, 500 charts, 200 pivot tables and 2000 pictures and text boxes; pictures may come to
256 MB together; a cell holds up to 32767 characters and a formula up
to 8192. The input may be 64 MB; cells, rows and other parts written as objects take
more memory, so that about 2.6 million of them fit. Data handed over beside it may be 512 MB, with
up to 8 million values and rows in all data together. The calculation stops after a fixed number
of steps; what is left is calculated by Excel. All texts, comments, notes and
formulas in the cells may come to 512 MB, where a range counts the text in
each of its cells, and so may the labels that all pivot tables read. In data given as objects
up to 4 million values may be missing before the last one of their row, in all
data together. A
program that uses the library can set its own limits.

## In other programs

Heseb writes for Excel. Its files were also opened in LibreOffice and in
Numbers, and their values compared. Numbers shows these things otherwise,
whatever program wrote the file:

- Rules of conditional formats that are formulas are dropped, such as the bars
  of a schedule drawn with cells. Rules that compare a cell with a value stay.
- Stacked lines are drawn unstacked and charts of share prices as lines.
- Slicers are missing; what they hid stays hidden.
- Pivot tables are made anew, with the words and the looks of Numbers.
- Formulas it does not know keep their value and are formulas no longer, such
  as `GROUPBY` and `REGEXEXTRACT`. Some it knows it calculates in its own way:
  `SUM("5",TRUE)` is an error there.
- Values follow the language of the Mac: `TEXTJOIN` with numbers and `FIXED`
  give a decimal comma on a German one, and `VALUE("1,234.5")` fails there.

LibreOffice shows no slicers either. It leaves a filter of a pivot table out of
account if the field stands nowhere in the table, and counts all labels then.
