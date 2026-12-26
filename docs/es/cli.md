---
slug: "cli"
title: "Referencia de la CLI"
description: "Guía completa de la CLI de F-Office: comandos, direcciones de bloque, formatos de salida, configuración y códigos de salida."
section: "Referencia"
order: 2
---

`foffice` es la herramienta de línea de comandos de F-Office. Crea archivos de Word (`.docx`) nuevos, lee y edita los existentes, los convierte a PDF o PNG y compara dos archivos página por página. También comprueba la estructura de un archivo y sirve una vista previa local en el navegador, y `foffice mcp` la ejecuta como servidor MCP para agentes de programación. Con la misma entrada siempre da la misma salida, así que puedes usarla en scripts y en CI.

Esta página lista cada comando con ejemplos. Después explica las direcciones de bloque y los formatos de salida, y termina con los códigos de salida. Una dirección de bloque, como `p12` o `t2/r4/c1`, nombra un párrafo, una tabla, una fila o una celda de un documento.

## Comandos

| Comando                  | Propósito                                                                                       |
| ------------------------ | ----------------------------------------------------------------------------------------------- |
| `foffice new <file>`     | Crea un documento `.docx` en blanco válido (`--page letter` o `a4`)                             |
| `foffice read <file>`    | Muestra párrafos y tablas con sus direcciones de bloque (`--at <addr>`)                         |
| `foffice edit <file>`    | Aplica una lista de ediciones en JSON de forma limpia preservando el XML no modificado del paquete |
| `foffice convert <file>` | Exporta páginas a PDF (`--to pdf`) o PNG (`--to png --dpi 144 --pages 1-3`)                     |
| `foffice diff <a> <b>`   | Renderiza ambos archivos e informa exactamente qué regiones de página cambiaron                 |
| `foffice check <file>`   | Valida esquemas OOXML, relaciones e integridad del paquete                                      |
| `foffice config`         | Muestra la configuración activa de maquetación, impresora, zona horaria y fuentes               |
| `foffice serve`          | Inicia una vista previa local de F-Office Docs en el navegador para documentos en disco         |
| `foffice mcp`            | Expone los comandos de `foffice` como herramientas del Model Context Protocol sobre stdio       |
| `foffice skill`          | Imprime o instala la guía de habilidades de F-Office para agentes de programación con IA        |
| `foffice update`         | Comprueba o instala la última versión publicada de la CLI                                       |

## Ejemplos habituales

```sh
# Convertir un documento completo a PDF
foffice convert report.docx --to pdf --outdir out

# Renderizar las páginas 2 a 4 como imágenes PNG a 144 DPI
foffice convert report.docx --to png --pages 2-4 --dpi 144 --outdir out

# Inspeccionar solo la segunda tabla en formato JSON
foffice read report.docx --at t2 --format json

# Comparar visualmente dos revisiones y salir con código 1 si alguna página difiere
foffice diff v1.docx v2.docx --outdir diff-out

# Sobrescribir un valor de configuración de maquetación en una sola ejecución
foffice convert report.docx --to pdf --set printer.dots_per_inch=1200
```

## Direcciones de bloque

Cada párrafo, tabla, fila y celda del cuerpo del documento tiene una dirección basada en 1:

```text
p12                  12.º párrafo del cuerpo
t2                   2.ª tabla del cuerpo
t2/r4/c1             1.ª celda de la 4.ª fila de la tabla 2
t2/r4/c1/p1          1.er párrafo dentro de esa celda
t2/r4/c1/t1/r1/c1/p1 Párrafo de una tabla anidada dentro de una celda
```

Gramática:

```text
block = "p" N | "t" N ["/r" N ["/c" N ["/" block]]]
```

Las páginas también se numeran a partir de 1 en todos los flags (`--pages 1-3`) y salidas.

## Formatos de salida (`--format`)

Los datos siempre se escriben en `stdout`; las sugerencias, advertencias y errores se envían a `stderr`.

| Modo    | Comportamiento                                                                                                                                                                                                         |
| ------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `human` | Líneas legibles; opción predeterminada en terminales interactivas                                                                                                                                                      |
| `agent` | Valores separados por tabulaciones sin recortar con fila de encabezado; se selecciona automáticamente cuando existen variables de entorno de agentes (`CLAUDECODE`, `CODEX_SANDBOX`, `CURSOR_AGENT`, `GEMINI_CLI`, `AI_AGENT`, etc.) |
| `json`  | Un único valor JSON en `stdout`, y advertencias o errores en líneas JSON en `stderr`                                                                                                                                   |
| `quiet` | Solo direcciones o rutas de archivos escritos, una por línea, sin advertencias                                                                                                                                         |

## Códigos de salida

| Código | Significado                                                                    |
| ------ | ------------------------------------------------------------------------------ |
| `0`    | Éxito                                                                          |
| `1`    | `diff` detectó páginas cambiadas, añadidas o eliminadas, o `check` informó un error |
| `2`    | Uso de la CLI, flag, rango de páginas o dirección no válidos                   |
| `3`    | No se pudo leer el archivo de entrada                                          |
| `4`    | La entrada no es un paquete `.docx` válido o no se pudo maquetar               |
| `5`    | No se encontraron fuentes en una compilación sin fuentes abiertas integradas   |
| `6`    | No se pudo leer una carpeta indicada con `--fonts`                             |
| `7`    | El archivo de salida ya existe y no se especificó `--overwrite`                |
| `8`    | No se pudo escribir el archivo o la carpeta de salida                          |
| `9`    | `--pages` hizo referencia a una página posterior al final del documento        |
| `10`   | `--at` indicó una dirección de bloque inexistente en el documento              |
| `11`   | Falló el renderizado a PDF o PNG                                               |
| `12`   | No se pudo cargar el perfil de maquetación o el entorno de fuentes             |
| `13`   | La lista de ediciones no era un JSON válido o contenía una operación no válida |
| `14`   | No se pudo aplicar la edición o el documento resultante no se pudo abrir       |
| `15`   | Se superó un límite de seguridad (por ejemplo, `--dpi` superior a 600)         |
| `16`   | La ruta solicitada quedó fuera de las carpetas permitidas por `--allow`        |
| `17`   | Falló una solicitud de red o la descarga de una versión                        |
