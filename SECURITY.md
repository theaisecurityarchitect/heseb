# Security

The input, with its pictures and fonts, is treated as hostile: it may come from
an AI agent that has been taken over.

- Nothing in a document is executed.
- Heseb opens no network connection, and no file a document names unless the
  caller handed it over.
- Size, nesting, page count, image dimensions and time are
  limited. Reaching a limit is an error, not a crash.
- No `unsafe` code in Heseb's own crates.

Report vulnerabilities privately to the maintainer, not in public issues.
