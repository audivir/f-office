---
slug: "agents"
title: "Agents & Editing Workflow"
description: "How AI agents read, surgically edit, redline, and visually verify Microsoft Word (.docx) documents using block addresses, MCP tools, or the CLI."
section: "Guides"
order: 5
---

AI agents work reliably on Word documents when they edit stable block addresses instead of rewriting raw OOXML XML by hand. F-Office reads paragraphs, tables, headers, and footers into deterministic addresses, applies atomic edits without disturbing untouched styles or images, and renders changed pages to PNG so the agent can verify its own work visually.

This page shows the structured editing model, real JSON edit and redline examples, the four-step visual verification loop, live co-editing with open editor tabs, and the built-in CLI skill. To connect an agent over MCP (hosted OAuth 2.1 or local stdio), see [MCP Server](mcp.md). For full command flags and exit codes, see [CLI Reference](cli.md).

## Why structured addresses beat raw XML

Unzipping a `.docx` and asking a model to rewrite `word/document.xml` routinely breaks relationships, numbering definitions, styles, or tracked-change IDs. Instead, `read` returns every block with a 1-based address:

```text
p1              [Heading1]   Mutual Non-Disclosure Agreement
p2              [Normal]     This Agreement is entered into as of January 1, 2026...
t1/r1/c1/p1     [TableHead]  Party
t1/r1/c2/p1     [TableHead]  Notice Address
t1/r2/c1/p1     [Normal]     Acme Corp.
t1/r2/c2/p1     [Normal]     100 Main St, Suite 400
```

Every untouched paragraph, table, style, header, footer, footnote, image, and XML relationship stays byte-for-byte intact around the blocks the agent edits.

## The four-step edit loop

Whether an agent uses MCP tools or the command-line tool, the same four steps produce clean, verified Word documents:

1. **Read (`read`):** Fetch block addresses (`p1`, `t1/r2/c2/p1`) and existing text/styles.
2. **Edit (`edit`):** Apply a JSON list of targeted operations—with `expect` or `text` guards so stale edits fail safely instead of corrupting the wrong block.
3. **Check layout impact (`diff`):** Compare the edited file against the original to see which pages shifted or overflowed.
4. **Inspect visually (`convert`):** Render only the changed pages to PNG so a multimodal agent can check spacing, page breaks, and tables with its own eyes.

### Example: surgical edits with `edits.json`

Create an edit list targeting exact addresses:

```json
[
  {
    "op": "replace",
    "at": "p1",
    "text": "Mutual Non-Disclosure Agreement",
    "value": "Mutual Non-Disclosure Agreement (2026)"
  },
  {
    "op": "replace",
    "at": "t1/r2/c2/p1",
    "text": "100 Main St, Suite 400",
    "value": "250 Market St, Floor 12"
  }
]
```

Apply the edits, validate the output package, and inspect the changed pages:

```sh
# 1. Read structure and addresses
foffice read proposal.docx --format json

# 2. Apply surgical edits to a new file
foffice edit proposal.docx --out proposal-v2.docx --edits edits.json

# 3. Validate OOXML schemas and relationships
foffice check proposal-v2.docx

# 4. Check which pages moved and render them as PNGs
foffice diff proposal.docx proposal-v2.docx --outdir diff-out
foffice convert proposal-v2.docx --to png --pages 1-2 --dpi 144 --outdir preview
```

Every `edit` call is atomic (all operations apply or none do) and checks package integrity before writing the result.

## Redlining two versions

When a user asks for a redline comparing a draft against an original contract, use `redline` (via MCP or CLI) to generate a standard Word tracked-changes document (`w:ins` / `w:del`) that opens cleanly in Microsoft Word and F-Office Docs:

```sh
foffice redline original.docx revised.docx --out redline.docx --author "Legal Review"
foffice convert redline.docx --to png --pages 1-3 --dpi 144 --outdir redline-preview
```

## Live co-editing in the browser or Desktop app

When connected via the [hosted MCP server](mcp.md) (with [F-Office Docs](https://f-office.org/docs) open) or local MCP alongside [F-Office Desktop](https://f-office.org/download), an agent can drive the live editor view while collaborating with a human:

1. Call `status` to see which document and page the user currently has open.
2. Apply targeted `edit` calls to the active document (or `open` a newly created file so it appears immediately in the user's window).
3. Call `focus` with a page number or block address (such as `t1/r2/c2/p1`) to scroll the user's screen straight to the change.

## Shell-first agents (`foffice skill`)

For agents that operate primarily through a shell (such as Pi, Claude Code, Codex CLI, OpenCode, Gemini CLI, or custom workflows), emit the built-in skill guide:

```sh
foffice skill
```

When running the command-line tool from an agent harness, `--format agent` is selected automatically whenever standard agent environment variables are present, returning unclipped tab-separated tables to `stdout` and structured diagnostics to `stderr`. Always sandbox workspace access with `--allow <DIR>`—any path outside allowed folders fails immediately with exit code `16`.
