---
slug: "agents"
title: "Agents, Editing & MCP"
description: "Give AI coding agents deterministic Word reading, surgical editing, and visual verification through MCP or the CLI."
section: "Guides"
order: 4
---

F-Office is designed for coding agents that need to read, edit, and visually verify Word documents without Microsoft Word installed.

## Connect via MCP

`foffice mcp` exposes F-Office's commands as Model Context Protocol (MCP) tools over `stdin`/`stdout`. Always pass `--allow <DIR>` to sandbox every file read and write to your workspace:

### Claude Code

```sh
claude mcp add foffice -- foffice mcp --allow .
```

### Generic MCP client JSON

```json
{
  "mcpServers": {
    "foffice": {
      "command": "foffice",
      "args": ["mcp", "--allow", "."]
    }
  }
}
```

### Install the agent skill

You can also emit the built-in skill instructions for agents that drive `foffice` directly in the shell:

```sh
foffice skill
```

## The read → edit → diff → render loop

Agents work best with F-Office in four deterministic steps:

1. **Inspect structure (`read`):** Fetch block addresses (`p1`, `p2`, `t1/r2/c3/p1`) with `--format agent` or `--format json`.
2. **Apply surgical edits (`edit`):** Pass a JSON list of targeted edits by address. Untouched paragraphs, styles, headers, images, and XML parts round-trip unchanged.
3. **Check layout impact (`diff`):** Compare the edited `.docx` against the original to see which pages shifted or overflowed.
4. **Visually inspect (`convert`):** Render changed pages as PNGs (or return them directly from the MCP `convert` tool when no output path is specified) so multimodal agents can inspect the final pages with their own eyes.

```sh
# 1. Read document structure
foffice read proposal.docx --format json

# 2. Apply structured edits to a new file
foffice edit proposal.docx --out proposal-v2.docx --edits edits.json

# 3. Verify which pages changed
foffice diff proposal.docx proposal-v2.docx --outdir diff-check

# 4. Render updated pages for visual inspection
foffice convert proposal-v2.docx --to png --pages 1-2 --dpi 144 --outdir preview
```

## Why structured addresses matter

Instead of rewriting raw OOXML XML by hand—which frequently corrupts relationships, styles, or numbering—agents address blocks directly (`t2/r4/c1/p1`), validate the output package with `foffice check`, and verify exact visual fidelity locally.

Every call enforces bounded memory and XML limits, and `--allow DIR` rejects any path outside the sandbox with exit code `16`.
