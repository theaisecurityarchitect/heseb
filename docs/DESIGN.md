# Design

Decisions that hold until there is a good reason to change them.

1. **The input is data.** No general programming language. Repetition and
   conditions over supplied data are bounded.
2. **Simple by default, complete on demand.** A few words give a good-looking
   result. Everything can be adjusted.
3. **A writer behind our own model.** `rust_xlsxwriter` (MIT or Apache-2.0,
   pure Rust, about twenty packages) is the first candidate for writing new
   files. It stays behind our JSON model, so that it can be replaced.
   Changing existing files is our own work. So are the plain cells of sheets
   with more than 20,000 of them: the writer would hold each a second time. A
   test writes every example both ways and compares the files.
4. **Formulas are checked and calculated**, by a calculator of our own that
   never reaches outside the workbook. What it cannot calculate, it says.
5. **Never execute or write macros, external links or data connections.**
