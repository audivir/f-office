---
slug: ""
title: "Inicio rápido"
description: "Instala F-Office y convierte, inspecciona o edita tu primer documento de Microsoft Word (.docx) en menos de un minuto."
section: "Primeros pasos"
order: 1
---

F-Office es un motor de maquetación gratuito y de código abierto para documentos de Microsoft Word (`.docx`). Edita archivos de Word y dibuja sus páginas con los mismos saltos de línea y de página que Word para Windows, en un equipo que no tiene ni Word ni Windows. Se ofrece como herramienta de línea de comandos, como servidor MCP para agentes de programación, como biblioteca de Rust y como paquetes para el navegador, todo bajo la licencia MIT.

En esta página instalas la herramienta de línea de comandos, `foffice`, y luego la usas con un primer documento, lo que lleva alrededor de un minuto. Los comandos crean un archivo en blanco y listan sus párrafos y tablas. Después convierten el archivo a PDF y PNG y comprueban su estructura. Una tabla más abajo lleva a la guía de cada una de las demás formas de usar F-Office.

## Instala la CLI

Elige tu plataforma o gestor de paquetes:

### macOS y Linux

```sh
curl -LsSf https://f-office.org/install.sh | sh
```

### Windows (PowerShell)

```powershell
iex (irm https://f-office.org/install.ps1)
```

### Rust (`cargo-binstall` o `cargo`)

```sh
cargo binstall f-office-cli
# o compila desde el código fuente:
cargo install f-office-cli
```

## Tus primeros 60 segundos

Crea un documento en blanco, consulta las direcciones de sus bloques, conviértelo a PDF y PNG, y valida el archivo:

```sh
# 1. Crear un archivo .docx en blanco
foffice new report.docx --page letter

# 2. Listar párrafos y tablas con sus direcciones (p1, t1/r1/c1/p1, ...)
foffice read report.docx

# 3. Renderizar a PDF o a imágenes PNG por página
foffice convert report.docx --to pdf --outdir out
foffice convert report.docx --to png --pages 1 --dpi 144 --outdir out

# 4. Validar la estructura y las referencias OOXML
foffice check report.docx
```

## Elige tu integración

| Superficie                     | Paquete / Comando                                        | Ideal para                                                                                   |
| ------------------------------ | -------------------------------------------------------- | -------------------------------------------------------------------------------------------- |
| **CLI**                        | `foffice`                                                | Convertir `.docx` a PDF/PNG, ediciones por script, diffs visuales y validación en CI         |
| **Agentes de código (MCP)**    | `foffice mcp --allow .`                                  | Dar a Claude Code, Cursor o Codex herramientas estructuradas de lectura, edición y renderizado de Word |
| **Biblioteca de Rust**         | `cargo add f-office`                                     | Integrar maquetación, exportación a PDF y edición DOCX directamente en servicios Rust        |
| **Navegador y React**          | `@f-office/docs-react`, `@f-office/core`                 | Renderizar archivos `.docx` localmente en el navegador con WebAssembly                       |
| **Matriz de funcionalidades**  | [Cobertura de funciones](https://f-office.org/dev/features) | Consultar el soporte exacto de funciones de Word, gráficos, ecuaciones y sistemas de escritura |

## Verifica frente a Microsoft Word

¿Quieres comprobar cómo renderiza F-Office un archivo `.docx` concreto en comparación con Microsoft Word para Windows? Súbelo a [Fidelity Check](https://f-office.org/check) para ver una comparación página por página y píxel a píxel lado a lado, o prueba el renderizado local en tu navegador con [F-Office Docs](https://f-office.org/docs).
