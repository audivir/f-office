---
slug: "fonts"
title: "Fonts & Open Fonts"
description: "How F-Office resolves fonts, matches Microsoft Word line breaks with Compatifont open fonts, and reports missing faces."
section: "Guides"
order: 5
---

Two renderers can only break lines and pages in the exact same places when they measure the exact same glyph widths. Because Microsoft Word's core fonts (Calibri, Cambria, Aptos, Arial, Times New Roman, and others) only ship with Windows and Office, F-Office pairs with [Compatifont](https://compatifont.com)—a free, SIL Open Font License family of metric-compatible open fonts.

## Font loading order in the CLI

When `foffice` opens a document, it loads fonts in deterministic priority order:

1. **Explicit folders (`--fonts <DIR>`):** Highest priority; subfolders are scanned (symlinks are not followed).
2. **System font folders:** If Microsoft Word's fonts are already installed on your machine, F-Office uses them automatically.
3. **Embedded document fonts:** Deobfuscated OpenType/TrueType fonts stored inside the `.docx` (`fontTable.xml`).
4. **Built-in Compatifont open fonts:** Used whenever a requested Word family is absent on the machine, preserving Word's exact character widths and line breaks.

```sh
# Supply custom or licensed corporate fonts first
foffice convert deck-brief.docx --to pdf --fonts ./company-fonts --outdir out
```

## Included Compatifont open fonts

Compatifont provides metric-compatible SIL OFL substitutes for the most common Microsoft Word font families:

| Word font                          | Open font substitute                        | Notes                                |
| ---------------------------------- | ------------------------------------------- | ------------------------------------ |
| Calibri                            | Celeborn CF                                 | Same widths and line breaks          |
| Cambria / Cambria Math             | Caladea CF / Cambria Math CF                | Body and OMML equation metrics       |
| Arial / Arial Narrow / Arial Black | Arimo CF / Arimo Narrow CF / Arimo Black CF | Sans-serif family coverage           |
| Times New Roman                    | Tinos CF                                    | Serif body metrics                   |
| Aptos / Aptos Display              | Aptos-compatible CF                         | Modern Office default theme font     |
| Courier New                        | Liberation Mono / Cousine CF                | Monospace width match                |
| Georgia, Segoe UI, Comic Sans MS   | Compatifont open substitutes                | Metric-compatible faces              |
| Symbol / Wingdings / Webdings      | Open symbol substitutes                     | Preserves bullet and symbol advances |

## Font substitution warnings

F-Office never silently swaps a font without telling you. Whenever a document requests a font family that is not available and falls back to another face, F-Office emits a `font-substituted` warning on `stderr` (in the CLI) or inside `Warned.warnings` (in the Rust library and browser API).

## Using fonts in Rust and Browser apps

- **Rust library (`f-office`):** The core crate does not bundle font binaries. Load your own folders or Compatifont font files into `FontDatabase` in priority order.
- **High-level browser packages (`@f-office/docs-react`, `@f-office/docs`, `@f-office/convert`):** Browsers have no system font folder, so these packages fetch verified open fonts from the Compatifont CDN (`cdn.compatifont.com`) automatically on demand (with Cache Storage caching in `@f-office/convert`). Point `fontCdnUrl` or `fontBaseUrl` at your own origin to self-host `@compatifont/fonts`, or supply local/corporate fonts with `installedFonts` / `fontSource`.
- **Low-level WASM engine (`@f-office/core`):** Makes zero network calls on its own. Wire `createCompatifontFetcher()` from `@f-office/core/compatifont` (default CDN or `{ baseUrl: "/fonts" }`), or pass a custom `FontFetcher` that returns `.ttf`/`.otf`/`.woff2` bytes. Use full-table WOFF2 files rather than web-subsetted fonts so OpenType tables and kerning remain intact. See the [Integration Guide](integrate.md) for complete examples.
