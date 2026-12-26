---
slug: "browser"
title: "Browser & React"
description: "Render Microsoft Word (.docx) documents directly in the browser with WebAssembly using @f-office/docs-react, @f-office/docs, and @f-office/core."
section: "SDKs"
order: 7
---

F-Office's browser packages run its engine as WebAssembly in the user's browser. A web app can use them to open Word (`.docx`) files, draw their pages, search them and export them to PDF, and the file is never uploaded to a server. The [Word to PDF converter](https://f-office.org/word-to-pdf) on this site works this way.

This page lists the packages and shows the full React viewer and the headless React component. Then it shows the low-level engine, `@f-office/core`, and it ends with the settings for Vite and for the Content Security Policy and with the browsers that F-Office needs. The [Integration Guide](integrate.md) has complete recipes for React, Next.js, Vite, plain JavaScript and Node.js.

## Packages

| Package                 | Purpose                                                                                                        |
| ----------------------- | -------------------------------------------------------------------------------------------------------------- |
| `@f-office/docs-react`  | Full React 19 viewer (`<DocsApp />`), composable primitives (`<DocsProvider>`), and headless `<FOfficeDocs />` |
| `@f-office/docs`        | Framework-agnostic `<f-office-docs>` Web Component and `FOfficeDocs` controller                                |
| `@f-office/convert`     | Headless multi-worker batch `.docx`/`.dotx`/`.docm` to PDF and streaming ZIP converter                         |
| `@f-office/docs-editor` | Interactive WYSIWYG Word editor in a page element (`createDocsEditor()`), the GPUI editor as WebAssembly       |
| `@f-office/core`        | Low-level WebAssembly renderer (`Renderer`, Web Worker client, PDF export, search, edits, redline)             |
| `@f-office/locales`     | 18 lazy-loaded UI translation catalogs with ICU plural formatting and automatic Arabic RTL                     |

`@f-office/docs-react`, `@f-office/docs`, `@f-office/docs-editor`, and `@f-office/convert` load open metric-compatible fonts from the verified Compatifont CDN automatically by default (or from your own self-hosted mirror via `fontCdnUrl` / `fontBaseUrl`). Bare `@f-office/core` makes zero network calls until you wire `@f-office/core/compatifont` or your own `FontFetcher`.

## React 19 full viewer (`<DocsApp />`)

```sh
npm install @f-office/docs-react @f-office/docs @f-office/core react react-dom
```

```tsx
import { DocsApp } from "@f-office/docs-react";
import "@f-office/docs-react/styles.css";

export function ViewerPage() {
  return (
    <div style={{ height: "100dvh" }}>
      <DocsApp syncDocumentTitle />
    </div>
  );
}
```

## Headless React wrapper (`<FOfficeDocs />`)

Embed a document canvas without menus or toolbar chrome:

```tsx
import { FOfficeDocs } from "@f-office/docs-react";

export function EmbeddedDoc({ file }: { file: File }) {
  return (
    <div style={{ height: "80vh" }}>
      <FOfficeDocs
        source={file}
        zoom="fit-width"
        onPagesChange={({ pageCount, complete }) =>
          console.log(`${pageCount}${complete ? "" : "…"} pages`)
        }
      />
    </div>
  );
}
```

## Low-level engine (`@f-office/core`)

Use `@f-office/core` directly in browsers or Node.js 20+, or run it off the main thread with `@f-office/core/worker`. Wire the opt-in `@f-office/core/compatifont` loader to fetch verified open fonts on demand (or pass `{ baseUrl: "/fonts" }` for a self-hosted mirror):

```ts
import { init, Renderer, loadFontsFor } from "@f-office/core";
import { createCompatifontFetcher } from "@f-office/core/compatifont";

export async function renderFirstPage(
  docxBytes: Uint8Array,
  canvasCtx: CanvasRenderingContext2D,
): Promise<Uint8Array> {
  await init();

  const renderer = new Renderer();
  await loadFontsFor(renderer, docxBytes, createCompatifontFetcher());

  using doc = renderer.openDocx(docxBytes);
  using page = doc.renderPage(0, 96 * (globalThis.devicePixelRatio ?? 1));
  canvasCtx.putImageData(page.toImageData(), 0, 0);

  return doc.writePdf();
}
```

## Vite bundler & CSP configuration

Exclude `@f-office/core`, and `@f-office/docs-editor` when the app edits, from dependency pre-bundling in `vite.config.ts` so Vite preserves their `.wasm` and glue asset URLs:

```ts
export default {
  optimizeDeps: { exclude: ["@f-office/core", "@f-office/docs-editor"] },
};
```

For apps running under a strict Content Security Policy:

```text
script-src 'self' 'wasm-unsafe-eval';
worker-src 'self' blob:;
connect-src 'self' https://cdn.compatifont.com;
```

`@f-office/docs-editor` hands the editor its fonts as `blob:` addresses, so a page with the editor adds `blob:` to `connect-src`.

## Browser requirements

Requires WebAssembly SIMD128 (Chrome 91+, Firefox 89+, Safari 16.4+, Node.js 20+). The editor of `@f-office/docs-editor` also needs WebGPU or WebGL 2, and `canRunDocsEditor()` checks both. For phones or low-RAM tabs, open files with `{ limits: "mobile" }` and use `createRecyclableWorkerRenderer` from `@f-office/core/worker` so WebAssembly memory is returned to the OS when documents close.
