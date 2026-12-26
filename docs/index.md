---
slug: ""
title: "Quickstart"
description: "Install F-Office and convert, inspect, or edit your first Microsoft Word (.docx) document in under a minute."
section: "Getting Started"
order: 1
---

F-Office is a free and open source layout engine for Microsoft Word (`.docx`) documents. It edits Word files and draws their pages with the line and page breaks that Word for Windows gives them, on a machine that has neither Word nor Windows. It comes as a command line tool, an MCP server for coding agents, a Rust library and packages for the browser, all under the MIT license.

This page installs the command line tool, `foffice`, and then uses it on a first document, which takes about a minute. The commands make a blank file and list its paragraphs and tables. Then they convert the file to PDF and PNG and check its structure. A table further down points to the guide for each other way to use F-Office.

## Install the CLI

Choose your platform or package manager:

### macOS & Linux

```sh
curl -LsSf https://f-office.org/install.sh | sh
```

### Windows (PowerShell)

```powershell
iex (irm https://f-office.org/install.ps1)
```

### Rust (`cargo-binstall` or `cargo`)

```sh
cargo binstall f-office-cli
# or build from source:
cargo install f-office-cli
```

## Your first 60 seconds

Create a blank document, read its block addresses, convert it to PDF and PNG, and compare changes:

```sh
# 1. Create a blank .docx file
foffice new report.docx --page letter

# 2. List paragraphs and tables with their addresses (p1, t1/r1/c1/p1, ...)
foffice read report.docx

# 3. Render to PDF or page PNGs
foffice convert report.docx --to pdf --outdir out
foffice convert report.docx --to png --pages 1 --dpi 144 --outdir out

# 4. Validate OOXML structure and references
foffice check report.docx
```

## Pick your integration

For copy-paste recipes across React, Next.js, Vite, vanilla web apps, batch PDF conversion, and Node.js, read the [Integration Guide](integrate.md) ([f-office.org/dev/integrate](https://f-office.org/dev/integrate)).

| Surface                 | Package / Command                        | Best for                                                                    |
| ----------------------- | ---------------------------------------- | --------------------------------------------------------------------------- |
| **Integration Guide**   | [Integration Guide](integrate.md)        | Choosing a package and embedding F-Office in React, Next.js, Vite, or Node  |
| **CLI**                 | `foffice`                                | Converting `.docx` to PDF/PNG, scripted edits, visual diffs, CI validation  |
| **Coding agents (MCP)** | `foffice mcp --allow .`                  | Giving Claude Code, Cursor, or Codex structured Word read/edit/render tools |
| **Rust library**        | `cargo add f-office`                     | Embedding layout, PDF export, and DOCX editing directly in Rust services    |
| **Browser & React**     | `@f-office/docs-react`, `@f-office/core` | Rendering `.docx` files locally in the browser with WebAssembly             |
| **Feature matrix**      | [Feature Coverage](https://f-office.org/dev/features) | Checking exact support across Word features, charts, equations, and scripts |

## Verify against Microsoft Word

Want to check how F-Office renders a specific `.docx` file compared to Microsoft Word for Windows? Drop it into [Fidelity Check](https://f-office.org/check) for a side-by-side, pixel-by-pixel page comparison, or try rendering locally in your browser with [F-Office Docs](https://f-office.org/docs).
