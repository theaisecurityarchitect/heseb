# Security

The input is treated as hostile, with its data, pictures and the workbooks it
changes: it may come from an AI agent that has been taken over.

- Nothing in the input is executed.
- Heseb opens no network connection, and no file the input names unless the
  caller handed it over.
- Size, nesting, counts, image dimensions and the steps of calculation are
  limited. Reaching a limit is an error or a result left to Excel, not a crash.
- No `unsafe` code in Heseb's own crates.

[docs/THREAT-MODEL.md](docs/THREAT-MODEL.md) lists the threats, what is done
about each, the test that shows it, and what stays open.

## Reporting a vulnerability

Please report it privately, not in a public issue: on GitHub, open the
**Security** tab of this repository and choose **Report a vulnerability**.
Say what input does what, and with which version or commit. A workbook or a
description that shows it helps most; keep personal data out of it.

You get an answer, and the fix comes with a test and a line in the threat
model. Reports about the threat model itself, about threats it misses or
controls that do not hold, are just as welcome.
