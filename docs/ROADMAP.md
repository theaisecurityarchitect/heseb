# Roadmap

The goal: everything a professional Excel workbook can hold, written from
JSON, with formulas that are known to be right.
An item is ticked when it works, is tested and is documented.

## 1. Foundation
- [x] JSON format with a version, a JSON Schema generated from the Rust types, and errors with the path, the reason and a suggestion
- [x] Library API and command line program: `render`, `check`, `schema`
- [x] For models: schemas and examples of single parts, tasks in plain words
      with checks of the workbook that comes out
- [x] Warnings, with the path, for words that have no effect where they stand
- [ ] The tasks tried with a small model
- [x] A small workbook for the numbers of a chart in a Word document or on a slide
- [x] Limits for input size, depth, counts and calculation steps; tests with hostile and randomly broken input
- [x] A [threat model](THREAT-MODEL.md) with a test for each control; formulas that reach out of the workbook are named or refused
- [x] Fuzzing with a coverage-guided fuzzer: six libFuzzer targets in `fuzz/` (see CONTRIBUTING.md), run by hand; about 2.9 million inputs on 2026-12-21 without a find in Heseb
- [x] The same input gives the same bytes
- [x] Files open in Excel without a repair message (eleven files opened by hand on 2026-12-19: the examples, comments, a password, a pivot table, moved rows, a table of 30,000 rows)
- [x] The same in LibreOffice (26.8: the examples and every kind of chart looked at; about 30,000 formulas calculated again there, each difference explained or mended)
- [x] The same in Numbers (15.4: the examples, every kind of chart, pivot tables and 30,000 rows; every cell of the smaller files compared; what Numbers shows otherwise stands in FORMAT.md)
- [x] Rows of tables from JSON data handed over by the caller, for new and for existing workbooks
- [x] The same from CSV
- [x] Large sheets written without a second copy of their cells: half a million rows of five columns take 415 MB at the most (about 170 bytes a cell), with a formula in every row 880 MB
- [x] Data handed over beside the workbook read as it comes in, up to 512 MB: 900,000 rows from 169 MB of JSON take under 1 GB of memory, and were compared with the file value by value

## 2. Cells
- [x] Text, numbers, dates, times, durations, booleans, errors, links, rich text
- [x] Number formats: currencies, percentages, dates and own formats, by language
- [x] Styles by name, fonts, fills, borders, alignment, rotation, wrapping
- [x] Themes: the colours and fonts of the workbook as a whole, and shades of their colours
- [x] Merged cells, row heights, column widths that fit the content, grouping, hiding
- [x] Text that looks like a formula stays text

## 3. Formulas
- [x] Formulas with references to cells, names, tables and other sheets; dynamic arrays
- [x] Every formula checked: syntax, known functions, existing references, circles
- [x] Results calculated and stored, so that viewers without a calculator show them
- [x] Errors in results are reported with the cell
- [x] The less common functions calculated as well: distributions and tests, regression, databases, securities, number systems, complex numbers, units; checked against values worked out by an independent script and against the documentation of Excel
- [x] `LAMBDA` called at once, with parameters that may be left out, and functions handed over by name
- [x] Regular expressions, and `GROUPBY` and `PIVOTBY` in their plain forms
- [x] `GROUPBY` and `PIVOTBY` with subtotals, shares and several functions, compared with results Excel stored in 87 formulas
- [x] `GETPIVOTDATA` for the pivot tables Heseb fills
- [x] `FORECAST.ETS` and its relatives: Excel's way is not published and was worked out from its answers; over 6,000 formulas give the same to ten digits and none another. What is not certain stays with Excel: some seasons it would find by itself, and times at uneven distances
- [x] Results compared with those Excel stored in 352 workbooks of other people: 40,000 formulas are the same, each of the 12 that differ is explained (older versions of Excel, another language, errors stored in an older way)
- [x] The same for every function Heseb calculates: 26,500 formulas were given to Excel itself and 98 in 100 gave the same; the others are left to Excel with the reason, but for 21 that differ, nearly all by the language of that Excel. About 5,600 of them are kept as tests

## 4. Working with data
- [x] Tables with filters, totals, striping; filter buttons on ranges
- [x] Filters on ranges with their conditions set, and the rows hidden
- [x] Filters of tables with conditions; sorting by columns with given
      values, also by calculated columns and over rows with formulas of their own; subtotals that leave out hidden rows (compared with Excel)
- [x] Frozen panes, zoom
- [x] Split views
- [x] Data validation: lists, ranges, messages
- [x] Conditional formatting: rules, colour scales, data bars, icons
- [x] Pivot tables that Excel fills when it opens the file
- [x] Pivot tables with their numbers stored in the file
- [x] Items and lines of pivot tables described in full, so that other programs tell totals from other lines
- [x] Slicers of tables (opened in Excel, where they work)
- [x] Filters of the fields of pivot tables, and names for them; filters by conditions on labels and values and by the top ones (compared with Excel)
- [x] Formulas that read the cells of pivot tables have their results, and pivot tables sum up the cells of others (compared with Excel)
- [x] Slicers of pivot tables, one for several of them too (seen in Excel, where they work)
- [x] Values of pivot tables shown as parts, running totals, ranks and differences (compared with Excel)
- [x] Calculated fields of pivot tables, also reading each other, worked out from the sums as Excel does, with filters, shown-as values, slicers and `GETPIVOTDATA` (about 2,100 cells compared with Excel after it filled the tables again, also added to an existing workbook)
- [x] Timelines over the dates of pivot tables, one for several of them too, choosing whole days, with other filters, groups and calculated fields, also added to existing workbooks, to the pivot tables they have, to copied sheets and to workbooks that count days from 1904, and taken out (about 1,400 cells compared with Excel after it filled the tables again; Excel keeps them joined)
- [x] Fields of pivot tables grouped: dates by years, quarters, months, days, hours, minutes, seconds or so many days, numbers by steps, with filters, slicers and comparisons on the groups (1,900 cells compared with Excel after it filled the tables again, also added to existing workbooks and to those that count days from 1904)
- [x] Sparklines

## 5. Charts and pictures
- [x] Charts: column, bar, line, area, pie, doughnut, scatter, radar, stock, combined
- [x] Bubble charts, with negative sizes and scaled bubbles
- [x] Charts whose cells a name works out, also following the changes of a workbook
- [x] Waterfalls, treemaps, sunbursts, histograms, pareto charts, box plots and funnels (each seen drawn in Excel 16.118 for Mac)
- [x] Axes, titles, legends, labels, trend lines, own colours
- [x] Charts in the colours of a theme of one's own
- [x] Every kind of chart seen drawn in Excel (16.118 for Mac, 32 charts)
- [x] Pictures (PNG, JPEG, GIF, BMP) and text boxes
- [x] Other shapes: lines, arrows, rectangles, ovals and more, with text
- [x] Shapes turned by an angle

## 6. Printing and protection
- [x] Page setup, print areas, repeated titles, headers and footers, page breaks
- [x] Notes, protected sheets and cells
- [x] Comments with authors, dates, answers and "resolved", and people named with `@` (kept as such when Excel saves the file)
- [x] Encryption with a password (AES-256, opened again by an independent script; opened in Excel by hand)
- [x] Files encrypted by Office 2007 and 2010 opened (made after the description of the form, and opened by LibreOffice as well)
- [x] Defined names, document properties

## 7. Templates and existing files
- [x] Placeholders, repetition, conditions and components in descriptions and instructions, in the words of the sister projects
- [x] Placeholders in a given XLSX or XLTX filled: cells, names, rules, headers and footers, text boxes, buttons, titles of charts
- [x] Rows of a given XLSX or XLTX repeated over data
- [x] Rows added to the tables of an existing XLSX
- [x] Rows taken out of tables and sheets, and put in between others
- [x] Looks of cells and columns, widths and heights of an existing XLSX changed
- [x] Charts, pictures, boxes, shapes, rules, small charts, notes, comments and links added to sheets of an existing XLSX and taken out of them (opened in Excel)
- [x] Filters with conditions set on sheets and tables of an existing XLSX, with the rows they hide and the sums of what is seen; tables with totals or without a header laid over cells (compared with Excel)
- [x] Pivot tables and slicers added to sheets of an existing XLSX, slicers also for the pivot tables it has, for their grouped fields and for data from other files, and both taken out (opened in Excel)
- [x] Columns of tables of an existing XLSX renamed, and everything that names them follows (compared with Excel)
- [x] Sheets of an existing XLSX laid out anew: merged cells, tables over cells, view, tab colour, protection, filter buttons, print (opened in Excel)
- [x] What stands below a table moved down when it grows
- [x] Change an existing XLSX by JSON instructions and leave everything else in it untouched
- [x] Workbooks to start from, under `examples`: budget, invoice list, project plan, financial model, dashboard, report
