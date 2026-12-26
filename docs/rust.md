---
slug: "rust"
title: "Rust Library"
description: "Embed F-Office in Rust services to lay out Word documents, inspect warnings, and export PDF or raster page images."
section: "SDKs"
order: 6
---

`f-office` is the Rust library of F-Office. A Rust program uses it to lay out Word documents and write their pages as PDF or as page images, and it can edit documents too. Each result comes with a list of warnings, for example when the library used another font than the one that the document asks for. The library has no C dependencies and needs no other office program on the machine.

This page shows how to add the crate, open a document, read its warnings and write a PDF. It then shows how to set limits for files from users that you do not trust, and how the library chooses between two font files of the same face.

## Install

```sh
cargo add f-office
```

## Open, inspect warnings, and write PDF

The library does not bundle font files—load your local or Compatifont font files into `FontDatabase` in priority order:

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

## Untrusted inputs and safety limits

When processing `.docx` uploads from external users, tighten `Options.limits` so oversized packages or deeply nested XML stop immediately with a clear error:

```rust
use f_office::Options;

let mut options = Options::default();
options.limits.max_total_size = 64 << 20; // 64 MiB uncompressed package cap
options.limits.xml.max_depth = 64;
```

## Font resolution priority

In `FontDatabase`, earlier files win when two faces have equal style weight and slope. Add licensed Windows or corporate fonts first and open Compatifont fonts second if you want automatic fallback with matching line widths.
