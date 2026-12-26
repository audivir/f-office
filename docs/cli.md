---
slug: "cli"
title: "CLI Reference"
description: "Complete guide to the foffice command-line tool: commands, block addresses, output formats, configuration, and exit codes."
section: "Reference"
order: 3
---

`foffice` is the command line tool of F-Office. It makes new Word (`.docx`) files, reads and edits existing ones, converts them to PDF or PNG and compares two files page by page. It also checks the structure of a file and serves a local preview in the browser, and `foffice mcp` runs it as an MCP server for coding agents. For the same input it always gives the same output, so you can use it in scripts and in CI.

This page lists every command with examples. It then explains block addresses and the output formats, and it ends with the exit codes. A block address, such as `p12` or `t2/r4/c1`, names one paragraph, table, row or cell of a document.

## Commands

| Command                  | Purpose                                                                    |
| ------------------------ | -------------------------------------------------------------------------- |
| `foffice new <file>`     | Create a valid blank `.docx` document (`--page letter` or `a4`)            |
| `foffice read <file>`    | Print paragraphs and tables with their block addresses (`--at <addr>`)     |
| `foffice edit <file>`    | Apply a JSON edit list cleanly while preserving untouched package XML      |
| `foffice convert <file>` | Export pages to PDF (`--to pdf`) or PNG (`--to png --dpi 144 --pages 1-3`) |
| `foffice redline <a> <b>` | Generate a Word-for-Windows-compatible tracked-change redline DOCX        |
| `foffice diff <a> <b>`   | Render both files and report exact page regions that changed               |
| `foffice check <file>`   | Validate OOXML schemas, relationships, and package integrity               |
| `foffice config`         | Show active layout, printer, timezone, and font settings                   |
| `foffice serve`          | Serve a local F-Office Docs browser preview for documents on disk          |
| `foffice mcp`            | Expose `foffice` commands as Model Context Protocol tools over stdio       |
| `foffice skill`          | Print or install the F-Office skill guide for AI coding agents             |
| `foffice update`         | Check for or install the latest published CLI release                      |

## Common examples

```sh
# Convert an entire document to PDF
foffice convert report.docx --to pdf --outdir out

# Render pages 2 through 4 as 144 DPI PNGs
foffice convert report.docx --to png --pages 2-4 --dpi 144 --outdir out

# Inspect only the second table as JSON
foffice read report.docx --at t2 --format json

# Compare two revisions visually and exit 1 if any page differs
foffice diff v1.docx v2.docx --outdir diff-out

# Override a layout configuration value on a single run
foffice convert report.docx --to pdf --set printer.dots_per_inch=1200
```

For benchmarking F-Office against Microsoft Word (matching Word for Windows references, supplying matching `--fonts`, and aligning `--markup`), see [`BENCHMARKING.md`](../BENCHMARKING.md).

## Block addresses

Every paragraph, table, row, and cell in the document body has a 1-based address:

```text
p12                  12th paragraph of the body
t2                   2nd table of the body
t2/r4/c1             1st cell of the 4th row of table 2
t2/r4/c1/p1          1st paragraph inside that cell
t2/r4/c1/t1/r1/c1/p1 Nested table paragraph inside a cell
```

Grammar:

```text
block = "p" N | "t" N ["/r" N ["/c" N ["/" block]]]
```

Pages are also 1-based across all flags (`--pages 1-3`) and outputs.

## Output formats (`--format`)

Data is always written to `stdout`; hints, warnings, and errors go to `stderr`.

| Mode    | Behavior                                                                                                                                                                                               |
| ------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `human` | Readable lines; default in interactive terminals                                                                                                                                                       |
| `agent` | Unclipped tab-separated values with a header line; selected automatically when agent environment variables (`CLAUDECODE`, `CODEX_SANDBOX`, `CURSOR_AGENT`, `GEMINI_CLI`, `AI_AGENT`, etc.) are present |
| `json`  | Single JSON value on `stdout`, JSON-line warnings/errors on `stderr`                                                                                                                                   |
| `quiet` | Only addresses or written file paths, one per line, no warnings                                                                                                                                        |

## Exit codes

| Code | Meaning                                                                |
| ---- | ---------------------------------------------------------------------- |
| `0`  | Success                                                                |
| `1`  | `diff` found changed/added/removed pages, or `check` reported an error |
| `2`  | Invalid CLI usage, flag, page range, or address                        |
| `3`  | Input file could not be read                                           |
| `4`  | Input is not a valid `.docx` package or could not be laid out          |
| `5`  | No fonts found in a build without bundled open fonts                   |
| `6`  | A `--fonts` folder could not be read                                   |
| `7`  | Output file already exists and `--overwrite` was not passed            |
| `8`  | Output file or folder could not be written                             |
| `9`  | `--pages` referenced a page past the end of the document               |
| `10` | `--at` named a block address not present in the document               |
| `11` | PDF or PNG rendering failed                                            |
| `12` | Layout profile or font environment failed to load                      |
| `13` | Edit list was not valid JSON or contained an invalid operation         |
| `14` | Edit could not be applied or resulting document failed to open         |
| `15` | A safety limit was exceeded (for example `--dpi` above 600)            |
| `16` | Requested path fell outside folders allowed by `--allow`               |
| `17` | Network request or release download failed                             |
