---
slug: "rust"
title: "Biblioteca de Rust"
description: "Integra F-Office en servicios Rust para maquetar documentos de Word, revisar advertencias y exportar a PDF o imágenes de página."
section: "SDK"
order: 5
---

`f-office` es la biblioteca de Rust de F-Office. Un programa en Rust la usa para maquetar documentos de Word y escribir sus páginas como PDF o como imágenes de página, y también puede editar documentos. Cada resultado trae una lista de advertencias, por ejemplo cuando la biblioteca usó una fuente distinta de la que pide el documento. La biblioteca no tiene dependencias de C y no necesita ningún otro programa de ofimática en el equipo.

Esta página muestra cómo añadir el crate, abrir un documento, leer sus advertencias y escribir un PDF. Después muestra cómo poner límites a los archivos de usuarios en los que no confías, y cómo elige la biblioteca entre dos archivos de fuente del mismo estilo.

## Instalación

```sh
cargo add f-office
```

## Abrir, inspeccionar advertencias y generar PDF

La biblioteca no incluye archivos de fuentes: carga tus fuentes locales o los archivos de Compatifont en `FontDatabase` en orden de prioridad:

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

## Entradas no confiables y límites de seguridad

Cuando proceses archivos `.docx` subidos por usuarios externos, ajusta `Options.limits` para que los paquetes demasiado grandes o los XML profundamente anidados se detengan de inmediato con un error claro:

```rust
use f_office::Options;

let mut options = Options::default();
options.limits.max_total_size = 64 << 20; // límite de 64 MiB para el paquete sin comprimir
options.limits.xml.max_depth = 64;
```

## Prioridad en la resolución de fuentes

En `FontDatabase`, los primeros archivos añadidos tienen prioridad cuando dos tipografías comparten el mismo grosor e inclinación. Añade primero las fuentes corporativas o de Windows con licencia y después las fuentes abiertas de Compatifont si deseas un respaldo automático con los mismos anchos de línea.
