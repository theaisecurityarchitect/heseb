# Contributing

Heseb is meant to be a project of its community. Issues and pull requests are
welcome: a workbook that comes out other than Excel would have it, a formula
Heseb calculates differently, a part of Excel it does not know yet, words in
the docs that are unclear. Vulnerabilities go privately, as
[SECURITY.md](SECURITY.md) says.

A pull request is easiest to take when it does one thing, comes with a test
that shows it, and passes the checks below. Where Heseb gives an answer, it
has to be Excel's: say how you compared it, or leave the cell to Excel.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
cargo deny check
```

- No C or C++ dependencies. A new dependency needs a reason.
- Every feature has a test that looks at the result: the file is read
  back, and shown as a picture where that is possible.
- Every limit has a test that reaches it.
- Code adapted from another project keeps its licence notice and is listed in
  `NOTICE`.
- A roadmap item is ticked when it works, is tested and is documented.

## Fuzzing

`fuzz/` holds targets for libFuzzer, guided by coverage and run with the
AddressSanitizer. It needs a nightly toolchain and `cargo-fuzz`, and is kept
out of the workspace: nothing of it goes into Heseb. libFuzzer is C++; its
sources say Apache-2.0 WITH LLVM-exception, and the crate `libfuzzer-sys`
names NCSA as well.

| Target | What it is given |
| --- | --- |
| `render` | a description in JSON; what comes out has to be readable by Heseb |
| `formula` | one formula, beside the data the formulas compared with Excel use |
| `book` | the parts of a workbook, read |
| `edit` | changes in JSON and the parts of a workbook; what comes out has to be readable |
| `zip` | bytes as they are, read and changed |
| `unlock` | an encrypted Office file, opened with a password |

`book` and `edit` take a workbook as plain text: the changes asked for (for
`edit`), then for each part a line `@@ name` and its bytes. The fuzzer then
changes the XML and not the ZIP around it. The first inputs come from the
examples, the JSON in the docs, the formulas in `crates/heseb/tests/excel`
and the workbooks of the checks in Excel, where they are:

```sh
cargo +nightly run --manifest-path fuzz/Cargo.toml --bin seeds
cd fuzz
cargo +nightly fuzz run render -- -max_total_time=600 -timeout=10 -rss_limit_mb=2048
```

The bounds of the targets (`heseb_fuzz::limits`) are smaller than the usual
ones, so that each input is done quickly. An input that brought a target down
is kept in `fuzz/artifacts`; it becomes a test before it is mended.
