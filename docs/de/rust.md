---
slug: "rust"
title: "Rust-Bibliothek"
description: "Betten Sie F-Office in Rust-Dienste ein, um Word-Dokumente zu layouten, Warnungen zu prüfen und PDF oder Rasterbilder zu exportieren."
section: "SDKs"
order: 5
---

`f-office` ist die Rust-Bibliothek von F-Office. Ein Rust-Programm berechnet damit das Layout von Word-Dokumenten und schreibt ihre Seiten als PDF oder als Seitenbilder, und die Bibliothek kann Dokumente auch bearbeiten. Jedes Ergebnis kommt mit einer Liste von Warnungen, zum Beispiel wenn die Bibliothek eine andere Schrift verwendet hat als die, die das Dokument verlangt. Die Bibliothek hat keine C-Abhängigkeiten und braucht kein anderes Office-Programm auf dem Rechner.

Diese Seite zeigt, wie Sie das Crate hinzufügen, ein Dokument öffnen, seine Warnungen lesen und ein PDF schreiben. Danach zeigt sie, wie Sie Grenzen für Dateien von Nutzern setzen, denen Sie nicht vertrauen, und wie die Bibliothek zwischen zwei Schriftdateien desselben Schnitts wählt.

## Installation

```sh
cargo add f-office
```

## Öffnen, Warnungen prüfen und PDF schreiben

Die Bibliothek bündelt keine Schriftartdateien – laden Sie Ihre lokalen oder Compatifont-Schriftartdateien in Prioritätsreihenfolge in `FontDatabase`:

```rust
use f_office::{Document, FontDatabase, Options, Warned};
use std::error::Error;

fn render_to_pdf(docx_path: &str, pdf_path: &str) -> Result<(), Box<dyn Error>> {
    let mut fonts = FontDatabase::new();
    fonts.add_files(&[
        "/path/to/fonts/CelebornCF-Regular.ttf".into(),
        "/path/to/fonts/CelebornCF-Bold.ttf".into(),
    ])?;

    let docx = std::fs::read(docx_path)?;
    let Warned {
        value: document,
        warnings,
    } = Document::open(&docx, &fonts, &Options::default())?;

    for (warning, count) in warnings.iter() {
        eprintln!("{warning} ({count} times)");
    }

    for page in document.pages() {
        println!("{:?} by {:?}", page.width, page.height);
    }

    let pdf = document.write_pdf(&fonts)?.value;
    std::fs::write(pdf_path, pdf)?;
    Ok(())
}
```

## Nicht vertrauenswürdige Eingaben und Sicherheitslimits

Wenn Sie `.docx`-Uploads externer Nutzer verarbeiten, verschärfen Sie `Options.limits`, damit übergroße Pakete oder tief verschachteltes XML sofort mit einer klaren Fehlermeldung abgebrochen werden:

```rust
use f_office::Options;

let mut options = Options::default();
options.limits.max_total_size = 64 << 20; // Obergrenze von 64 MiB für entpackte Pakete
options.limits.xml.max_depth = 64;
```

## Priorität bei der Schriftartenauflösung

In `FontDatabase` haben früher hinzugefügte Dateien Vorrang, wenn zwei Schnitte dieselbe Schriftstärke und Neigung besitzen. Fügen Sie lizenzierte Windows- oder Unternehmensschriften zuerst und offene Compatifont-Schriften als Zweites hinzu, wenn Sie einen automatischen Fallback mit identischen Zeilenbreiten wünschen.
