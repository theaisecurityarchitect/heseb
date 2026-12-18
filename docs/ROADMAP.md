# Roadmap

The goal: everything a professional Excel workbook can hold, written from
JSON, with formulas that are known to be right.
An item is ticked when it works, is tested and is documented.

## 1. Foundation
- [ ] JSON format with a version, a JSON Schema generated from the Rust types, and errors with the path, the reason and a suggestion
- [ ] Library API and command line program: `render`, `check`, `schema`
- [ ] Limits for input size, depth, counts, pictures and time; hostile input tests and fuzzing
- [ ] The same input gives the same bytes
- [ ] Files open without a repair message in Excel, LibreOffice and Numbers
- [ ] Large tables written in a stream with little memory, also from CSV and JSON data handed over by the caller

## 2. Cells
- [ ] Text, numbers, dates, times, durations, booleans, errors, links, rich text
- [ ] Number formats: currencies, percentages, dates and own formats, by language
- [ ] Styles by name, themes, fonts, fills, borders, alignment, rotation, wrapping
- [ ] Merged cells, row heights, column widths that fit the content, grouping, hiding
- [ ] Text that looks like a formula stays text

## 3. Formulas
- [ ] Formulas with references to cells, names, tables and other sheets; dynamic arrays
- [ ] Every formula checked: syntax, known functions, existing references, circles
- [ ] Results calculated and stored, so that viewers without a calculator show them
- [ ] Errors in results are reported with the cell

## 4. Working with data
- [ ] Tables with filters, totals, striping; sorting and filters on ranges
- [ ] Frozen panes, split views, zoom
- [ ] Data validation: lists, ranges, messages
- [ ] Conditional formatting: rules, colour scales, data bars, icons
- [ ] Pivot tables, slicers
- [ ] Sparklines

## 5. Charts and pictures
- [ ] All common kinds: column, bar, line, area, pie, doughnut, scatter, bubble, radar, stock, combined
- [ ] Axes, titles, legends, labels, trend lines, colours of the theme
- [ ] Pictures, shapes, text boxes

## 6. Printing and protection
- [ ] Page setup, print areas, repeated titles, headers and footers, page breaks
- [ ] Comments and notes, protected sheets and cells, encryption with a password
- [ ] Defined names, document properties

## 7. Templates and existing files
- [ ] Start from a given XLSX or XLTX and fill it
- [ ] Change an existing XLSX by JSON instructions and leave everything else in it untouched
- [ ] Good own templates: budget, invoice list, project plan, financial model, dashboard
