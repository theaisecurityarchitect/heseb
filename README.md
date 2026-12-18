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
  files beyond those handed over, and limits everywhere.

```sh
heseb render budget.json -o budget.xlsx   # write the workbook
heseb check budget.json                   # only check and calculate it
heseb schema                              # the JSON Schema of the format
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

Heseb is young. What works is ticked in the [roadmap](docs/ROADMAP.md).
