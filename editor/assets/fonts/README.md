# Embedded UI Keycap Symbol Fallback Font

## TL;DR

`kbd-symbols.ttf` (3,104 bytes) is a 20-glyph subset of JetBrains Mono Regular v2.304 (SIL Open Font License 1.1) renamed to `F-Office Kbd Symbols` per OFL Section 3. It provides crisp outlines for all 19 macOS and iOS shortcut symbols (`⌘ ⇧ ⌥ ⌃ ⌫ ⌦ ⎋ ⏎ ↩ ⇥ ␣ ← → ↑ ↓ ⇞ ⇟ ↖ ↘`) plus the `'m'` (`U+006D`) sentinel required by GPUI's `CosmicTextSystem::load_family` (`charmap.map('m') != 0`) so the font can be registered in `FontFallbacks` on `wasm32`, where no OS system fonts are available.

## Provenance

- **Source font**: JetBrains Mono Regular, Version 2.304 (`/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Regular.ttf`)
- **Copyright**: Copyright 2020 The JetBrains Mono Project Authors (`https://github.com/JetBrains/JetBrainsMono`)
- **License**: SIL Open Font License, Version 1.1 (`https://scripts.sil.org/OFL`)
- **Family rename**: Renamed to `F-Office Kbd Symbols` (`FOfficeKbdSymbols-Regular`) to comply with SIL OFL 1.1 Section 3 (no Reserved Font Name on modified/subsetted versions) and to prevent shadowing any user-installed JetBrains Mono face.
- **Scope**: Registered only into GPUI's UI `TextSystem` as a `FontFallbacks` entry, never into `FontDb` or the document font picker.

## Subsetting Command

Subsetted with `fonttools` (`subset.Subsetter`) to the 20 code points `U+006D` (GPUI `CosmicTextSystem` sentinel) plus `U+2318, U+21E7, U+2325, U+2303, U+232B, U+2326, U+238B, U+23CE, U+21A9, U+21E5, U+2423, U+2190, U+2192, U+2191, U+2193, U+21DE, U+21DF, U+2196, U+2198` with `--no-hinting`, `--layout-features=""`, and non-essential tables dropped while preserving copyright, license, and `.notdef` outlines.
