---
slug: "agents"
title: "Agents, Editing & MCP"
description: "Give AI coding agents deterministic Word reading, surgical editing, and visual verification through MCP or the CLI."
section: "Guides"
order: 4
---

Coding agents and chat assistants such as Claude, ChatGPT, Grok, Claude Code, Codex, Cursor, and Gemini CLI can use F-Office to read and edit Word documents without Microsoft Word. The agent reads the paragraphs and tables of a document by their addresses and changes only the blocks that it names. Then it draws the changed pages to look at them. Everything else in the file, such as the styles and the images, stays as it was.

You can connect an agent in two ways: through the hosted remote MCP server at `https://f-office.org/mcp` for files in F-Office Drive, or locally through `foffice mcp` and the `foffice` CLI for files on your computer.

This page shows how to connect to the hosted MCP server, how to run the local MCP server or agent skill, and how the four-step edit loop works.

## Hosted remote MCP (`https://f-office.org/mcp`)

The hosted server gives any remote MCP client direct access to your F-Office Drive files and your open F-Office Docs tabs, with nothing to install locally.

### Authentication: OAuth or connector URL

- **OAuth (recommended for Claude, ChatGPT, Grok, and other remote MCP clients):** Add `https://f-office.org/mcp` as a remote MCP server. The server advertises standard OAuth 2.1 protected-resource and authorization metadata (`/.well-known/oauth-protected-resource`), opens a consent screen for your F-Office account, and issues scoped access tokens that you can revoke at any time in F-Office Docs.
- **Connector URL (for clients without OAuth):** Sign in at [f-office.org/docs](https://f-office.org/docs), open **Connect agent**, and create a connector. It gives you a secret server URL of the form `https://f-office.org/mcp/<token>` (or a Bearer token for `https://f-office.org/mcp`). Keep that URL private and revoke it from the same panel whenever you are done.

### Hosted tools

Every file argument takes a Drive path from the root of My Drive (such as `Contracts/NDA.docx`) or the file's handle returned by `list`. Every result that names a Word file includes its editor link (`https://f-office.org/docs/<handle>`).

- **Document tools (same eight base tools as `foffice mcp`):** `new`, `read`, `edit`, `check`, `convert`, `diff`, `redline`, `report`.
- **Drive storage tools:** `list` (list a folder or the Trash), `new_folder`, `move` (rename or move), `trash`, `restore`, `upload` (signed 15-minute `PUT` URL), `download` (signed 15-minute link), `account` (signed-in owner, storage usage, and limits).
- **Live viewer tools:** `status` (list your open F-Office Docs tabs, active document, current page, and connected agents), `open` (open a Drive Word file in your active browser tab), `focus` (scroll an open tab to a page number or block address such as `p12` or `t1/r2/c1/p1`).

## Local MCP (`foffice mcp`)

For local `.docx` files on disk, `foffice mcp` exposes F-Office's eight document tools over `stdin`/`stdout`. Always pass `--allow <DIR>` to sandbox every file read and write to your workspace:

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
