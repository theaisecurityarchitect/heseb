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

Heseb is at its very beginning. What works is ticked in the
[roadmap](docs/ROADMAP.md).
