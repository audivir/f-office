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
  <a href="#install-f-office-desktop">Desktop</a>
  ·
  <a href="#install-foffice-cli">CLI</a>
  ·
  <a href="docs/index.md">Docs</a>
  ·
  <a href="docs/integrate.md">Integration Guide</a>
  ·
  <a href="https://f-office.org/check">Fidelity Check</a>
  ·
  <a href="#quick-setup-tell-your-agent-about-f-office">Agent setup</a>
  ·
  <a href="#use-from-rust">Rust</a>
  ·
  <a href="#use-from-javascript--typescript-f-officecore-and-f-officedocs">JavaScript / Browser</a>
  ·
  <a href="#roadmap-and-status">Roadmap</a>
  ·
  <a href="https://f-office.org/dev/features">Features</a>
  ·
  <a href="#benchmarks-and-performance">Benchmarks</a>
  ·
  <a href="BENCHMARKING.md">Benchmarking</a>
  ·
  <a href="CHANGELOG.md">Changelog</a>
</p>

https://github.com/user-attachments/assets/37910f02-7dcd-437e-a6c6-e4a17e92b864

F-Office is a Rust layout, rendering, and editing engine for DOCX documents, built for AI agents and applications that need every page to break the way Microsoft Word breaks it.

In contracts, filings, and reports, pagination is part of the document. People notice where a page ends, how a table splits across pages, and which line a signature lands on, so an edit that shifts a page break can spoil a document even when every word is right. F-Office closes that loop. An agent or program can inspect paragraphs and tables by stable address, apply atomic edit lists that either land in full or leave the file untouched, see exactly which pages moved, and render full pages or cropped diffs to PNG or PDF before handing the file back.

Microsoft Word lays out documents using Windows and Office fonts that are absent on Linux servers, containers, and browsers. Both the native **F-Office Desktop** app (macOS and Linux) and the `foffice` CLI bundle metric-compatible open fonts from [Compatifont](https://github.com/compatifont/compatifont) (OFL-1.1) so lines break at the same word on any machine, with no copy of Word and no Windows host. The same engine compiles to WebAssembly (`@f-office/core`) for browser and Node.js apps, using lazy ZIP reading, progressive Page-1-first loading, and tiled rendering to stay within mobile memory budgets, alongside the drop-in **F-Office Docs** (`F-Docs`) browser component (`@f-office/docs`), React 19 UI (`@f-office/docs-react`) and the interactive Word editor for web pages (`@f-office/docs-editor`).

Currently supports **F-Office Docs** (Word for Windows `word-win` DOCX files), with **F-Office Sheets** (`@f-office/sheets`, XLSX) and **F-Office Slides** (`@f-office/slides`, PPTX) planned next. The F stands for Free. Any other reading is on you.

## Quick setup: tell your agent about F-Office

Copy this block into your coding agent to set up or integrate F-Office in your repository.

```text
Set up F-Office for this project (CLI, MCP, web viewer, or Rust crate).

Attention agent: start with this file before changing files:
https://raw.githubusercontent.com/f-hq/f-office/main/AGENT_ENTRYPOINT.md

Follow it exactly. Ask before uploading any file to Fidelity Check.
```

## Benchmarks and performance

### Word4Word Bench

[Word4Word Bench](https://github.com/f-hq/word4word-bench) is an open Harbor benchmark that tests how well a DOCX editor lets coding agents read and preserve Microsoft Word layouts. It covers 30 tasks across 24 real Word documents of 30 to 120 pages in five languages (English, Spanish, Slovak, Arabic, and Russian): page-lookup questions, text edits that must keep every page break fixed, style-level layout changes, table-of-contents updates, and page-targeted comments. Every expected answer comes from printing the documents in Microsoft Word for Windows.

In runs with GPT-6.1 Sol (`openai/gpt-6.1-sol`) in Codex 0.178.0 (3 tries per task, 90 runs per setup; F-Office `0.10.0` vs LibreOffice `26.8` with Carlito and Caladea), F-Office passed every task in both setups:

| Word processor | Tool-only (official) | Open setup (Python and zip) |
| --- | ---: | ---: |
| F-Office (`foffice` CLI) | **100%** (90/90) | **100%** (90/90) |
| LibreOffice 26.8 | 3.33% (3/90) | 24.44% (22/90) |

<p align="center">
  <a href="https://f-office.org/blog/word4word-bench">
    <img src="https://f-office.org/blog/word4word-bench-scores.svg" alt="Word4Word Bench scores: F-Office 100% in tool-only and open setups; LibreOffice 3.33% tool-only and 24.44% open" width="720">
  </a>
</p>

Giving the LibreOffice agent Python and zip tools lets it patch XML directly instead of saving through LibreOffice, recovering pure text edits (60%) and most style edits (75%). Page-lookup questions (8.3%), table-of-contents updates (0%), and page-targeted comments (0%) still fail because the agent cannot see where Microsoft Word breaks pages.

<p align="center">
  <a href="https://f-office.org/blog/word4word-bench">
    <img src="https://f-office.org/blog/word4word-bench-by-task.svg" alt="Word4Word Bench scores by task type: F-Office 100% across all five categories; LibreOffice fails page questions, contents lists, and page comments" width="720">
  </a>
</p>

Read the full write-up in the [Word4Word Bench blog post](https://f-office.org/blog/word4word-bench), inspect the tasks and containers on [GitHub (`f-hq/word4word-bench`)](https://github.com/f-hq/word4word-bench) or [Hugging Face (`f-hq/word4word-bench`)](https://huggingface.co/datasets/f-hq/word4word-bench), and browse every agent transcript in the [published run traces (`f-hq/word4word-bench-runs`)](https://huggingface.co/datasets/f-hq/word4word-bench-runs).

### Speed and runtime

On Word4Word Bench, tasks have a 60-minute limit. With F-Office alone, the agent finished in a median of **42 seconds** per task (slowest run 102 seconds) using a median of **6 shell commands**. In LibreOffice's open setup, median time rose to **72 seconds** and **9 commands** while scoring 24.44%.

F-Office is a standalone Rust binary with no C, JVM, or office-suite runtime to boot per invocation. In the browser, the WebAssembly build (`@f-office/core`) uses lazy ZIP reading, Page-1-first progressive layout, and tiled rendering so documents open and export to PDF locally with no server round-trip.

### Run your own benchmarks

Before building a conversion or redline benchmark harness, read [BENCHMARKING.md](BENCHMARKING.md) for target matching (`--target word-win`), font modes (matching Windows/Office fonts vs bundled open Compatifont faces), markup modes (`--markup`), and the provenance checklist.

For public Word-for-Windows PDF conversion and redline references with SHA-256 provenance, see [`osolmaz/neurotic_docx_bench` (`word-win` branch)](https://github.com/osolmaz/neurotic_docx_bench/tree/word-win) and [`osolmaz/neurotic_docx_bench-word-win`](https://huggingface.co/datasets/osolmaz/neurotic_docx_bench-word-win). To check a single document side by side against Microsoft Word in your browser, drop it on [Fidelity Check](https://f-office.org/check).

## Install F-Office Desktop

Download the native Word-compatible desktop editor for macOS or Linux from [f-office.org/download](https://f-office.org/download) or [GitHub Releases](https://github.com/f-hq/f-office/releases). Documents stay local by default, open fonts are bundled, and the **Connect agent** button in the top-right header links Claude Code, Codex, Cursor, or Claude Desktop over a local user-only socket with live reload as agents edit files.

- **macOS (Apple Silicon):** Download the signed and notarized `.dmg` from [f-office.org/download](https://f-office.org/download) or [GitHub Releases](https://github.com/f-hq/f-office/releases) and drag `F-Office.app` to `Applications`. Updates are Ed25519-signed and checked in-app.
- **Ubuntu / Debian (APT):** install from the signed APT repository (or download the `.deb` directly):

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

- **Fedora / RHEL (DNF):** install from the signed DNF repository (or download the `.rpm` directly):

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

Desktop packages bundle both the GUI (`f-office-desktop`) and the `foffice` CLI:

```sh
# Open the desktop editor (or open files in it)
foffice
foffice report.docx

# All CLI subcommands stay headless
foffice convert report.docx --to pdf --out out/report.pdf
```

## Install `foffice` (CLI)

Standalone headless CLI installer (no desktop GUI and no Rust toolchain required, SHA-256 verified):

```sh
# macOS / Linux
curl -LsSf https://f-office.org/install.sh | sh
```

```powershell
# Windows PowerShell
irm https://f-office.org/install.ps1 | iex
```

Or install with Cargo / `cargo-binstall` (or download from [GitHub Releases](https://github.com/f-hq/f-office/releases)):

```sh
cargo binstall f-office-cli
# or compile from crates.io:
cargo install f-office-cli
```

Install the agent skill or run the MCP server:

```sh
# Install SKILL.md for Claude Code, Codex, Cursor, OpenCode, or Pi
foffice skill --outdir .agents/skills

# Or register as an MCP server
claude mcp add foffice -- foffice mcp --allow .
```

### Quick CLI examples

```sh
# Convert a DOCX file to PDF or PNG page images
foffice convert report.docx --to pdf --out out/report.pdf
foffice convert report.docx --to png --pages 1-3 --dpi 150 --outdir pages

# Read paragraphs and tables with their addresses and page spans
foffice read report.docx
foffice read report.docx --at t1 --format json

# Apply an atomic JSON edit list and see which pages changed
foffice edit report.docx edits.json --out report-v2.docx

# Visually compare two DOCX files and render cropped changed regions
foffice diff report.docx report-v2.docx --outdir diff

# Generate a live SKILL.md for automation agents
foffice skill --outdir .agents/skills
```

By default, `foffice` bundles open metric-compatible fonts from [Compatifont](https://github.com/compatifont/compatifont) (OFL-1.1) covering Arial, Arial Narrow, Arial Black, Times New Roman, Calibri, Cambria, Cambria Math, Aptos, Aptos Display, Courier New, Georgia, Segoe UI, Comic Sans MS, Tahoma, Verdana, Leelawadee UI, and the Office symbol fonts when those fonts are not installed on your system.

## Use from Rust

The library itself does not ship fonts. Pass your own font files or open metric-compatible fonts from [Compatifont](https://github.com/compatifont/compatifont).

Add `f-office` to your project:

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

## Use from JavaScript / TypeScript (`@f-office/core` and `@f-office/docs`)

For step-by-step React, Next.js, Vite, Web Component, batch conversion, and Node.js recipes, see the [Integration Guide](docs/integrate.md) ([f-office.org/dev/integrate](https://f-office.org/dev/integrate)).

Headless engine (browser and Node.js):

```sh
npm install @f-office/core
```

```ts
import { init, Renderer, loadFontsFor } from "@f-office/core";
import { createCompatifontFetcher } from "@f-office/core/compatifont";

await init();
const renderer = new Renderer();

// Load fonts required by the document (verified Compatifont CDN, or { baseUrl: "/fonts" })
await loadFontsFor(renderer, docxBytes, createCompatifontFetcher());

using doc = renderer.openDocx(docxBytes, { target: "word-win" });
using page = doc.renderPage(0, 96 * devicePixelRatio);
ctx.putImageData(page.toImageData(), 0, 0);

// Or export directly to PDF
const pdfBytes = doc.writePdf();
```

Drop-in F-Office Docs browser component (`<f-office-docs>` / `FOfficeDocs`, zero framework):

```sh
npm install @f-office/docs @f-office/core
```

Headless multi-worker batch Word-to-PDF and ZIP converter:

```sh
npm install @f-office/convert @f-office/core
```

React 19 Google Docs–style UI (`<DocsApp />`, `<DocsProvider>`, `<FOfficeDocs />`):

```sh
npm install @f-office/docs-react @f-office/docs @f-office/core react react-dom
```

Interactive WYSIWYG Word editor in a page element (`createDocsEditor()`, the GPUI editor as WebAssembly):

```sh
npm install @f-office/docs-editor
```

See [`docs/integrate.md`](docs/integrate.md) for full recipes, [`packages/core/README.md`](packages/core/README.md) for the headless WASM engine and Web Worker API, [`packages/convert/README.md`](packages/convert/README.md) for batch conversion, [`packages/docs/README.md`](packages/docs/README.md) for the framework-free `<f-office-docs>` Web Component, [`packages/docs-react/README.md`](packages/docs-react/README.md) for the React 19 components and composable Docs UI, and [`packages/docs-editor/README.md`](packages/docs-editor/README.md) for the interactive editor.

## Reporting Word layout mismatches

If a DOCX page looks different from Microsoft Word, you can compare it directly against Microsoft Word and share a Fidelity Check report instead of attaching files to GitHub issues:

- **Web:** drop the `.docx` on [f-office.org/check](https://f-office.org/check).
- **In-app viewer:** open the Document Fidelity indicator (or **Help → Compare with Word…**) inside `@f-office/docs-react`.
- **CLI / agents:** run `foffice report document.docx --pages 2 --note "Table wraps early" --wait` (or call the isomorphic MCP `report` tool after user approval).

Uploaded files auto-delete after 30 days and can be erased immediately at any time.

## Roadmap and status

F-Office is early work (`0.x`), and its public API may evolve before `1.0`. See the [full feature coverage matrix](https://f-office.org/dev/features) for exact support across Word features, charts, equations, and scripts.

|  #  | Milestone                                                                                             | Status |
| :-: | ----------------------------------------------------------------------------------------------------- | :----: |
|  1  | Text, lists, tables, sections, columns, headers, footers, footnotes, endnotes, and fields             |   ✅   |
|  2  | Pixel output, PDF export, CLI (`foffice`), MCP server, and JS/WASM engine (`@f-office/core`)          |   ✅   |
|  3  | Floating pictures, text boxes, shapes, and text wrapping                                              |   ✅   |
|  4  | Comments and tracked changes (reading, redlining, and Word markup balloons)                           |   ✅   |
|  5  | Charts (column, bar, line, pie, doughnut, scatter, combo)                                             |   ⚠️   |
|  6  | Equations (OMML)                                                                                      |   ⚠️   |
|  7  | East Asian, BiDi, Thai, and Indic text layout                                                         |   ⚠️   |
|  8  | Legacy binary Word (`.doc`) reading and conversion                                                    |   ✅   |
|  9  | Web components and browser editor (`@f-office/docs`, `@f-office/docs-react`, `@f-office/docs-editor`) |   ✅   |
| 10  | Native desktop editor (macOS and Linux) with local agent integration                                  |   ✅   |
| 11  | Other suite products (F-Office Sheets / XLSX, F-Office Slides / PPTX)                                 | <abbr title="Because the author does not have AI psychosis and chooses quality over quantity">Not a priority</abbr> |

## License

Licensed under the [MIT License](LICENSE). See [NOTICE](NOTICE) for third-party attributions.

---

Microsoft, Office, Word, Excel and PowerPoint are trademarks of Microsoft. F-Office is not affiliated with Microsoft.
