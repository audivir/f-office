---
slug: "fonts"
title: "Fuentes y fuentes abiertas"
description: "Cómo F-Office resuelve fuentes, iguala los saltos de línea de Microsoft Word con fuentes abiertas de Compatifont e informa fuentes faltantes."
section: "Guías"
order: 4
---

F-Office corta las líneas y las páginas en los mismos lugares que Word solo cuando mide cada carácter con el mismo ancho que Word. Las fuentes propias de Word, como Calibri, Cambria, Aptos, Arial y Times New Roman, solo vienen con Windows y Office. Cuando un documento pide una de ellas y el equipo no la tiene, F-Office usa en su lugar una fuente de [Compatifont](https://compatifont.com). Compatifont es un conjunto gratuito de fuentes abiertas bajo la licencia SIL Open Font License, y cada una de estas fuentes da a cada carácter el mismo ancho que la fuente de Word que reemplaza.

Esta página explica en qué orden busca fuentes la herramienta de línea de comandos y lista las fuentes de Compatifont con las fuentes de Word que reemplazan. También describe la advertencia que da F-Office cuando usa una fuente distinta de la que pide el documento, y cómo pasar fuentes a la biblioteca de Rust y a los paquetes para el navegador.

## Orden de carga de fuentes en la CLI

Cuando `foffice` abre un documento, carga las fuentes en un orden de prioridad determinista:

1. **Carpetas explícitas (`--fonts <DIR>`):** máxima prioridad; se recorren las subcarpetas (sin seguir enlaces simbólicos).
2. **Carpetas de fuentes del sistema:** si las fuentes de Microsoft Word ya están instaladas en tu equipo, F-Office las usa automáticamente.
3. **Fuentes incrustadas en el documento:** fuentes OpenType/TrueType desofuscadas almacenadas dentro del `.docx` (`fontTable.xml`).
4. **Fuentes abiertas integradas de Compatifont:** se utilizan siempre que una familia solicitada de Word no esté disponible en el equipo, conservando los anchos de carácter y los saltos de línea exactos de Word.

```sh
# Suministra primero fuentes personalizadas o corporativas con licencia
foffice convert deck-brief.docx --to pdf --fonts ./company-fonts --outdir out
```

## Fuentes abiertas de Compatifont incluidas

Compatifont ofrece sustitutos abiertos bajo licencia SIL OFL y con métricas compatibles para las familias tipográficas más comunes de Microsoft Word:

| Fuente de Word                     | Sustituto de fuente abierta                 | Notas                                           |
| ---------------------------------- | ------------------------------------------- | ----------------------------------------------- |
| Calibri                            | Celeborn CF                                 | Mismos anchos y saltos de línea                 |
| Cambria / Cambria Math             | Caladea CF / Cambria Math CF                | Métricas de cuerpo y ecuaciones OMML            |
| Arial / Arial Narrow / Arial Black | Arimo CF / Arimo Narrow CF / Arimo Black CF | Cobertura de familia sans-serif                 |
| Times New Roman                    | Tinos CF                                    | Métricas de texto serif                         |
| Aptos / Aptos Display              | Aptos-compatible CF                         | Fuente predeterminada del tema moderno de Office |
| Courier New                        | Liberation Mono / Cousine CF                | Coincidencia de ancho monoespaciado             |
| Georgia, Segoe UI, Comic Sans MS   | Sustitutos abiertos de Compatifont          | Tipografías con métricas compatibles            |
| Symbol / Wingdings / Webdings      | Sustitutos abiertos de símbolos             | Conserva avances de viñetas y símbolos          |

## Advertencias de sustitución de fuentes

F-Office nunca reemplaza una fuente en silencio sin avisarte. Cada vez que un documento solicita una familia tipográfica no disponible y recurre a otra, F-Office emite una advertencia `font-substituted` en `stderr` (en la CLI) o dentro de `Warned.warnings` (en la biblioteca de Rust y en la API para navegador).

## Uso de fuentes en aplicaciones Rust y de navegador

- **Biblioteca de Rust (`f-office`):** el crate principal no incluye binarios de fuentes. Carga tus propias carpetas o los archivos de fuentes de Compatifont en `FontDatabase` en orden de prioridad.
- **Navegador (`@f-office/core` / `@f-office/docs`):** los navegadores no tienen carpeta de fuentes del sistema. Combina el visor con `@compatifont/fonts`, archivos `.ttf`/`.otf`/`.woff2` alojados por tu cuenta o `https://cdn.compatifont.com`. Usa archivos WOFF2 con tablas completas en lugar de fuentes recortadas para web, de modo que las tablas OpenType y el kerning se mantengan intactos.
