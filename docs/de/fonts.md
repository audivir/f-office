---
slug: "fonts"
title: "Schriftarten & offene Schriften"
description: "Wie F-Office Schriftarten auflöst, Microsoft-Word-Zeilenumbrüche mit Compatifont trifft und fehlende Schriften meldet."
section: "Leitfäden"
order: 4
---

F-Office bricht Zeilen und Seiten nur dann an denselben Stellen um wie Word, wenn es jedes Zeichen mit derselben Breite misst wie Word. Die Schriftarten von Word, etwa Calibri, Cambria, Aptos, Arial und Times New Roman, gibt es nur mit Windows und Office. Wenn ein Dokument eine davon verlangt und der Rechner sie nicht hat, nimmt F-Office stattdessen eine Schrift von [Compatifont](https://compatifont.com). Compatifont ist eine kostenlose Sammlung offener Schriftarten unter der SIL Open Font License, und jede dieser Schriften gibt jedem Zeichen dieselbe Breite wie die Word-Schrift, die sie ersetzt.

Diese Seite erklärt, in welcher Reihenfolge das Kommandozeilenprogramm nach Schriftarten sucht, und listet die Compatifont-Schriften mit den Word-Schriften auf, die sie ersetzen. Außerdem beschreibt sie die Warnung, die F-Office ausgibt, wenn es eine andere Schrift verwendet als die, die das Dokument verlangt, und wie Sie der Rust-Bibliothek und den Browser-Paketen Schriftarten übergeben.

## Ladereihenfolge für Schriftarten in der CLI

Wenn `foffice` ein Dokument öffnet, lädt es Schriftarten in einer deterministischen Prioritätsreihenfolge:

1. **Explizite Ordner (`--fonts <DIR>`):** Höchste Priorität; Unterordner werden durchsucht (Symlinks werden nicht verfolgt).
2. **System-Schriftartenordner:** Sind die Schriftarten von Microsoft Word bereits auf Ihrem Rechner installiert, verwendet F-Office sie automatisch.
3. **Eingebettete Dokumentschriften:** Deobfuskierte OpenType-/TrueType-Schriften, die direkt in der `.docx`-Datei gespeichert sind (`fontTable.xml`).
4. **Integrierte offene Compatifont-Schriften:** Werden immer dann verwendet, wenn eine angeforderte Word-Schriftfamilie auf dem System fehlt, und bewahren exakt die Zeichenbreiten und Zeilenumbrüche von Word.

```sh
# Eigene oder lizenzierte Unternehmensschriften zuerst bereitstellen
foffice convert deck-brief.docx --to pdf --fonts ./company-fonts --outdir out
```

## Enthaltene offene Compatifont-Schriften

Compatifont bietet metrikkompatible SIL-OFL-Ersatzschriften für die gängigsten Microsoft-Word-Schriftfamilien:

| Word-Schriftart                    | Offene Ersatzschrift                        | Hinweise                                        |
| ---------------------------------- | ------------------------------------------- | ----------------------------------------------- |
| Calibri                            | Celeborn CF                                 | Identische Breiten und Zeilenumbrüche           |
| Cambria / Cambria Math             | Caladea CF / Cambria Math CF                | Fließtext- und OMML-Formelmetriken              |
| Arial / Arial Narrow / Arial Black | Arimo CF / Arimo Narrow CF / Arimo Black CF | Abdeckung der serifenlosen Schriftfamilie       |
| Times New Roman                    | Tinos CF                                    | Serifen-Fließtextmetriken                       |
| Aptos / Aptos Display              | Aptos-kompatible CF                         | Moderne Office-Standard-Designschrift           |
| Courier New                        | Liberation Mono / Cousine CF                | Gleiche Laufweite für Monospace                 |
| Georgia, Segoe UI, Comic Sans MS   | Offene Compatifont-Ersatzschriften          | Metrikkompatible Schnitte                       |
| Symbol / Wingdings / Webdings      | Offene Symbol-Ersatzschriften               | Erhält Aufzählungszeichen- und Symbolbreiten    |

## Warnungen bei Schriftartenersetzung

F-Office tauscht niemals stillschweigend eine Schriftart aus, ohne Sie zu informieren. Immer wenn ein Dokument eine nicht verfügbare Schriftfamilie anfordert und auf eine andere Schrift ausweicht, gibt F-Office eine `font-substituted`-Warnung auf `stderr` (in der CLI) oder in `Warned.warnings` (in der Rust-Bibliothek und der Browser-API) aus.

## Schriftarten in Rust- und Browser-Anwendungen nutzen

- **Rust-Bibliothek (`f-office`):** Das Core-Crate bündelt keine Schriftartdateien. Laden Sie Ihre eigenen Ordner oder Compatifont-Dateien in Prioritätsreihenfolge in `FontDatabase`.
- **Browser (`@f-office/core` / `@f-office/docs`):** Browser besitzen keinen System-Schriftartenordner. Kombinieren Sie den Viewer mit `@compatifont/fonts`, selbst gehosteten `.ttf`- / `.otf`- / `.woff2`-Dateien oder `https://cdn.compatifont.com`. Verwenden Sie vollständige WOFF2-Dateien statt reduzierter Web-Subsets, damit OpenType-Tabellen und Kerning vollständig erhalten bleiben.
