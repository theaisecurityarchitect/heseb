# Asking Excel

Scripts that ask Excel for Mac itself, for where its documentation does not say
what a formula gives. They need Excel, and Python without further packages;
nothing here is needed to build or to use Heseb.

- `ask.py NAME FORMULAS.txt [SHEETS.json]` – what Excel gives beside what Heseb
  gives. `crates/heseb/tests/excel/data.json` is the sheet `D` that the kept
  formulas read.
- `keep.py OUT.tsv COUNT FORMULAS.txt...` – keeps answers on which both agree for
  the test `asked.rs`.
- `takes.py FORMULAS.txt` – which formulas Excel takes at all. Formulas of more
  than 255 characters cannot be judged this way.
- `vary.py` – makes many formulas out of the calls in `calls.txt`, which name
  every function with arguments that fit it.
- `open.py FILE.xlsx...` – opens workbooks, lets Excel calculate and save them,
  and says which cells hold something else afterwards. A file that Excel wants to
  repair is never opened, and the script says so.

Run one of them at a time: two would take the same Excel from each other. Excel
hangs at `MUNIT(1E+10)`.

They write to `target/excel-probe`, open only the workbooks they made, and close
them again.

Excel sometimes does not refresh the pivot tables of the first file of a run:
words such as `Row Labels` then stay in English on an Excel of another
language. Open that file once more.
