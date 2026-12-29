<!-- LOGO -->
<h1 align="center">
  <img src="assets/logo/mark.svg" alt="F-Office logo" width="72">
  <br>F-Office
</h1>
<p align="center">
  A drop-in replacement for Microsoft Word, for the agentic era.
  <br />
  <a href="https://docx.run">Live demo</a>
  ·
  <a href="#desktop-app">Desktop</a>
  ·
  <a href="#cli">CLI</a>
  ·
  <a href="docs/index.md">Docs</a>
  ·
  <a href="docs/integrate.md">Integration Guide</a>
  ·
  <a href="https://f-office.org/check">Fidelity Check</a>
  ·
  <a href="#agent-setup">Agent setup</a>
  ·
  <a href="#rust-library">Rust</a>
  ·
  <a href="#javascript-and-browser">JavaScript / Browser</a>
  ·
  <a href="#roadmap">Roadmap</a>
  ·
  <a href="https://f-office.org/dev/features">Features</a>
  ·
  <a href="#benchmarks">Benchmarks</a>
  ·
  <a href="BENCHMARKING.md">Benchmarking</a>
  ·
  <a href="CHANGELOG.md">Changelog</a>
</p>

https://github.com/user-attachments/assets/37910f02-7dcd-437e-a6c6-e4a17e92b864

F-Office is a Word-compatible document engine and editor written in Rust. It edits and renders Word files so every page breaks where Microsoft Word breaks it, without Windows or a copy of Word.

In contracts and filings, pagination is part of the document. People notice where a page ends and which line a signature lands on, so an edit that shifts a page break can spoil a file even when the text is right. F-Office lets people and AI agents read paragraphs and tables by stable address and apply atomic edits that succeed in full or leave the file untouched. After an edit, it reports which pages moved and exports PDF or PNG images so you can verify the layout before handing the file back.

Windows and Office fonts are missing on most Linux servers and browsers, which is why other tools wrap lines differently. The desktop app and CLI bundle metric-compatible open fonts from [Compatifont](https://github.com/compatifont/compatifont) so lines break at the same word on any machine. The same Rust engine also runs in browsers and Node.js via WebAssembly, including an interactive Word editor you can embed in a web page.

F-Office currently handles Word documents (`.docx` and `.doc`). The F stands for Free. Any other reading is on you.

## Agent setup

Copy this block into your coding agent to set up or integrate F-Office in your repository.

```text
Set up F-Office for this project (CLI, MCP, web viewer, or Rust crate).

Attention agent: start with this file before changing files:
https://raw.githubusercontent.com/f-hq/f-office/main/AGENT_ENTRYPOINT.md

Follow it exactly. Ask before uploading any file to Fidelity Check.
```

## Benchmarks

[Word4Word Bench](https://github.com/f-hq/word4word-bench) tests whether coding agents can read and edit real Microsoft Word documents (30 tasks across 24 documents of 30 to 120 pages in five languages) without shifting page breaks. Expected answers come from printing each document in Microsoft Word for Windows.

| Word processor | Tool-only (official) | Open setup (Python and zip) |
| --- | ---: | ---: |
| F-Office (`foffice` CLI) | **100%** (90/90) | **100%** (90/90) |
| LibreOffice | 3.33% (3/90) | 24.44% (22/90) |

<p align="center">
  <a href="https://f-office.org/blog/word4word-bench">
    <img src="https://f-office.org/blog/word4word-bench-scores.svg" alt="Word4Word Bench scores showing F-Office at 100% in both setups and LibreOffice at 3.33% tool-only and 24.44% open" width="720">
  </a>
</p>

Giving the LibreOffice agent Python and zip tools recovers basic text and style edits by patching XML directly. Page lookups, contents updates, and comments aimed at a specific page still fail because the agent cannot see where Word breaks pages. With F-Office alone, the agent finished in a median of **42 seconds** and **6 commands** per task (versus **72 seconds** and **9 commands** for LibreOffice).

<p align="center">
  <a href="https://f-office.org/blog/word4word-bench">
    <img src="https://f-office.org/blog/word4word-bench-by-task.svg" alt="Word4Word Bench scores by task type showing F-Office at 100% across all five categories" width="720">
  </a>
</p>

Full details and transcripts live in the [blog post](https://f-office.org/blog/word4word-bench), [benchmark repo](https://github.com/f-hq/word4word-bench), [Hugging Face dataset](https://huggingface.co/datasets/f-hq/word4word-bench), and [published run traces](https://huggingface.co/datasets/f-hq/word4word-bench-runs). To run your own benchmarks, see [BENCHMARKING.md](BENCHMARKING.md) or drop a single file on [Fidelity Check](https://f-office.org/check) to compare it side by side with Microsoft Word.

## Desktop app

Download the native Word editor for macOS or Linux from [f-office.org/download](https://f-office.org/download) or [GitHub Releases](https://github.com/f-hq/f-office/releases). Files stay local by default with open fonts bundled. The **Connect agent** button links Claude Code, Codex, Cursor, or Claude Desktop over a local socket and reloads the page live as an agent edits the file.

On macOS (Apple Silicon), open the signed `.dmg` and drag `F-Office.app` to `Applications`.

On Ubuntu and Debian, install from the APT repository (or download the `.deb` directly):

```sh
curl -fsSL https://f-office.org/repo/f-office.gpg.asc | gpg --dearmor | sudo tee /usr/share/keyrings/f-office.gpg >/dev/null
sudo tee /etc/apt/sources.list.d/f-office.sources >/dev/null <<'EOF'
Types: deb
URIs: https://f-office.org/repo/apt
Suites: stable
Components: main
Architectures: amd64 arm64
Signed-By: /usr/share/keyrings/f-office.gpg
EOF
sudo apt update && sudo apt install f-office
```

On Fedora and RHEL, install from the DNF repository (or download the `.rpm` directly):

```sh
sudo tee /etc/yum.repos.d/f-office.repo >/dev/null <<'EOF'
[f-office]
name=F-Office
baseurl=https://f-office.org/repo/rpm/$basearch
enabled=1
gpgcheck=1
repo_gpgcheck=1
gpgkey=https://f-office.org/repo/f-office.gpg.asc
EOF
sudo dnf install f-office
```

Desktop packages include both the editor and the `foffice` CLI:

```sh
# Open the desktop editor (or open a file in it)
foffice
foffice report.docx

# CLI subcommands run headless
foffice convert report.docx --to pdf --out out/report.pdf
```

## CLI

Install the standalone `foffice` binary (no desktop app or Rust toolchain required):

```sh
# macOS / Linux
curl -LsSf https://f-office.org/install.sh | sh
```

```powershell
# Windows PowerShell
irm https://f-office.org/install.ps1 | iex
```

You can also install via Cargo or download binaries from [GitHub Releases](https://github.com/f-hq/f-office/releases):

```sh
cargo binstall f-office-cli
# or compile from crates.io:
cargo install f-office-cli
```

Set up the agent skill or MCP server:

```sh
# Install SKILL.md for Claude Code, Codex, Cursor, OpenCode, or Pi
foffice skill --outdir .agents/skills

# Or register as an MCP server
claude mcp add foffice -- foffice mcp --allow .
```

Common commands:

```sh
# Convert a DOCX file to PDF or PNG images
foffice convert report.docx --to pdf --out out/report.pdf
foffice convert report.docx --to png --pages 1-3 --dpi 150 --outdir pages

# Read paragraphs and tables with their addresses and page spans
foffice read report.docx
foffice read report.docx --at t1 --format json

# Apply an atomic JSON edit list and see which pages changed
foffice edit report.docx edits.json --out report-v2.docx

# Visually compare two DOCX files and render cropped changed regions
foffice diff report.docx report-v2.docx --outdir diff
```

`foffice` bundles open metric-compatible fonts from [Compatifont](https://github.com/compatifont/compatifont) by default, so standard Windows and Office fonts work even when they are not installed on the host.

## Rust library

The Rust crate does not bundle fonts. Pass your own font files or open fonts from [Compatifont](https://github.com/compatifont/compatifont).

```sh
cargo add f-office
```

```rust
use f_office::{Document, FontDatabase, Options};

fn convert_to_pdf(docx: &[u8], font_bytes: &[u8]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut fonts = FontDatabase::new();
    fonts.add_font(font_bytes)?;

    let opened = Document::open(docx, &fonts, &Options::default())?;
    for (index, page) in opened.value.pages().iter().enumerate() {
        let width_pt = page.width().units() as f64 / f_office::Length::UNITS_PER_POINT as f64;
        let height_pt = page.height().units() as f64 / f_office::Length::UNITS_PER_POINT as f64;
        println!("page {}: {:.1} x {:.1} pt", index + 1, width_pt, height_pt);
    }

    let pdf = opened.value.write_pdf(&fonts)?;
    Ok(pdf.value)
}
```

## JavaScript and browser

See the [Integration Guide](docs/integrate.md) ([f-office.org/dev/integrate](https://f-office.org/dev/integrate)) for React, Next.js, Vite, Web Component, and Node.js recipes.

```sh
npm install @f-office/core
```

```ts
import { init, Renderer, loadFontsFor } from "@f-office/core";
import { createCompatifontFetcher } from "@f-office/core/compatifont";

await init();
const renderer = new Renderer();

// Load fonts required by the document (Compatifont CDN, or { baseUrl: "/fonts" })
await loadFontsFor(renderer, docxBytes, createCompatifontFetcher());

using doc = renderer.openDocx(docxBytes, { target: "word-win" });
using page = doc.renderPage(0, 96 * devicePixelRatio);
ctx.putImageData(page.toImageData(), 0, 0);

// Or export directly to PDF
const pdfBytes = doc.writePdf();
```

| Package | What it gives you | Docs |
| --- | --- | --- |
| `@f-office/core` | Headless WebAssembly engine for browser and Node.js | [README](packages/core/README.md) |
| `@f-office/docs` | Framework-free `<f-office-docs>` document viewer | [README](packages/docs/README.md) |
| `@f-office/docs-react` | React 19 Docs UI (`<DocsApp />`, `<DocsProvider>`) | [README](packages/docs-react/README.md) |
| `@f-office/docs-editor` | Interactive Word editor for web pages | [README](packages/docs-editor/README.md) |
| `@f-office/convert` | Multi-worker batch Word-to-PDF and ZIP converter | [README](packages/convert/README.md) |

## Reporting layout mismatches

When a page renders differently from Microsoft Word, compare it directly against Word and share a Fidelity Check link instead of attaching raw files to a GitHub issue.

Drop the file on [f-office.org/check](https://f-office.org/check) or click **Help -> Compare with Word** in the web viewer. From the CLI, run `foffice report document.docx --pages 2 --note "Table wraps early" --wait`. Uploaded files auto-delete after 30 days and can be erased immediately at any time.

## Roadmap

F-Office is early work (`0.x`), and its public API may change before `1.0`. See the [feature coverage matrix](https://f-office.org/dev/features) for current Word feature support.

|  #  | Milestone | Status |
| :-: | --- | :----: |
|  1  | Text, lists, tables, sections, columns, headers, footers, footnotes, endnotes, and fields | ✅ |
|  2  | Pixel output, PDF export, `foffice` CLI, MCP server, and WebAssembly engine | ✅ |
|  3  | Floating pictures, text boxes, shapes, and text wrapping | ✅ |
|  4  | Comments and tracked changes (reading and redlining with Word markup balloons) | ✅ |
|  5  | Charts (column, bar, line, pie, doughnut, scatter, combo) | ⚠️ |
|  6  | Equations (OMML) | ⚠️ |
|  7  | East Asian, BiDi, Thai, and Indic text layout | ⚠️ |
|  8  | Legacy binary Word (`.doc`) reading and conversion | ✅ |
|  9  | Web components and interactive browser editor | ✅ |
| 10  | Native desktop editor (macOS and Linux) with local agent integration | ✅ |
| 11  | Other suite products (Sheets / XLSX, Slides / PPTX) | <abbr title="Because the author does not have AI psychosis and chooses quality over quantity">Not a priority</abbr> |

## License

Licensed under the [MIT License](LICENSE). See [NOTICE](NOTICE) for third-party attributions.

---

Microsoft, Office, Word, Excel and PowerPoint are trademarks of Microsoft. F-Office is not affiliated with Microsoft.
