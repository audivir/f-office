---
slug: "integrate"
title: "Integration Guide"
description: "Step-by-step guide to embedding F-Office Docs viewing, DOCX-to-PDF conversion, and Word-exact rendering in React, Next.js, Vite, vanilla web apps, and Node.js."
section: "Getting Started"
order: 2
---

This guide shows how to add F-Office to a web app or a Node.js program, so that the program can show Word documents or convert them to PDF with the same pages as Microsoft Word. Each recipe is code that you can copy. The recipes cover React with Vite, the Next.js App Router, plain JavaScript with the web component and the batch converter from Word to PDF, the low-level engine in a browser or in Node.js 20 and later, and the Word editor in a page.

The table below helps you choose a package first. The checklist at the end lists what to set up before you ship, such as fonts, the Content Security Policy, limits for phones and large files, and the language of the interface.

## Pick your package

| Package or tool | Best for | Font loading |
| --- | --- | --- |
| `@f-office/docs-react` | Full React 19 Docs UI (`<DocsApp />`), composable `<DocsProvider>`, or headless `<FOfficeDocs />` | Automatic from verified Compatifont CDN |
| `@f-office/docs` | Framework-agnostic `<f-office-docs>` Web Component and `FOfficeDocs` controller (Vue, Svelte, vanilla JS, custom React) | Automatic from verified Compatifont CDN |
| `@f-office/docs-editor` | Interactive WYSIWYG Word editing in a page element (`createDocsEditor()`, the GPUI editor as WebAssembly) for vanilla JS, React, and Next.js | Automatic from verified Compatifont CDN |
| `@f-office/convert` | Headless multi-worker batch `.docx`/`.dotx`/`.docm` to PDF + streaming ZIP converter | Automatic from verified Compatifont CDN with Cache Storage |
| `@f-office/core` | Low-level WebAssembly engine (`Renderer`, Web Worker client, PDF export, search, edits, redline) for browsers and Node.js 20+ | Opt-in: wire `createCompatifontFetcher()` from `@f-office/core/compatifont` or your own `FontFetcher` (zero hidden network calls) |
| `foffice` CLI / `foffice mcp` / `f-office` Rust crate | Server batch jobs, CI checks, coding agents, and native Rust services | Bundled Compatifont open fonts in `foffice`; explicit `FontDatabase` files in Rust |

**Interactive editing:** `@f-office/docs-editor` runs the GPUI editor, whose source lives in [`editor/`](https://github.com/f-hq/f-office/tree/main/editor), in an element of your page (Recipe 5). The viewer packages stay small, because only a page that edits downloads the editor's WebAssembly.

---

## Recipe 1: React + Vite

Install the React shell and its peer packages:

```sh
npm install @f-office/docs-react @f-office/docs @f-office/core react react-dom
```

Mount `<DocsApp />` inside a sized container for the full viewer UI (toolbar, outline, search, zoom, print, export, and document fidelity check):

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

If you want only the document canvas without menus or toolbars, use `<FOfficeDocs />`:

```tsx
import { FOfficeDocs } from "@f-office/docs-react";

export function EmbeddedDocument({ file }: { file: File }) {
  return (
    <div style={{ height: "80vh" }}>
      <FOfficeDocs
        source={file}
        zoom="fit-width"
        onPagesChange={({ pageCount, complete }) =>
          console.log(`${pageCount}${complete ? "" : "..."} pages`)
        }
      />
    </div>
  );
}
```

Exclude `@f-office/core` from Vite dependency pre-bundling in `vite.config.ts` so Vite keeps the `.wasm` asset URL intact:

```ts
export default {
  optimizeDeps: { exclude: ["@f-office/core"] },
};
```

---

## Recipe 2: Next.js App Router

Place the viewer in a `"use client"` component. `<DocsApp />` and `<DocsProvider>` touch no browser globals during initial server rendering, so you can import the component directly from an App Router page (or wrap it with `next/dynamic(..., { ssr: false })` if you want to keep the viewer out of the server bundle completely):

```tsx
"use client";

import { DocsApp } from "@f-office/docs-react";
import "@f-office/docs-react/styles.css";

export function DocsViewer() {
  return (
    <div className="f-office-docs-page" style={{ height: "100dvh" }}>
      <DocsApp syncDocumentTitle />
    </div>
  );
}
```

To avoid a light-to-dark flash on first paint, set `data-theme` on `<html>` (for example `"light"`, `"dark"`, or `"system"`) and include the `f-office-docs-page` class on the full-viewport wrapper so its background token applies before hydration:

```html
<html lang="en" data-theme="light">
  <body>
    <div class="f-office-docs-page" style="height: 100dvh"></div>
  </body>
</html>
```

For custom navigation or headers around the canvas, compose `<DocsProvider>`, `<DocsCanvas>`, `<DocsHeader>`, and `<DocsDialogs>` from `@f-office/docs-react`.

---

## Recipe 3: Vanilla JS, Web Component, and Batch Converter

### Web Component (`<f-office-docs>`) and controller

Install the framework-free package:

```sh
npm install @f-office/docs @f-office/core
```

Register `<f-office-docs>` once with `defineFOfficeDocsElement()` or wrap a container with `createFOfficeDocs()`:

```ts
import {
  createFOfficeDocs,
  defineFOfficeDocsElement,
  type DocsEvents,
  type FOfficeDocsElement,
} from "@f-office/docs";

defineFOfficeDocsElement();

export async function mountWebComponent(
  container: HTMLElement,
  file: File,
): Promise<FOfficeDocsElement> {
  const viewer = document.createElement("f-office-docs") as FOfficeDocsElement;
  viewer.style.display = "block";
  viewer.style.height = "80vh";
  container.append(viewer);

  viewer.addEventListener("pageschange", (event) => {
    const { pageCount, complete } = (
      event as CustomEvent<DocsEvents["pageschange"]>
    ).detail;
    console.log(`${pageCount}${complete ? "" : "..."} pages`);
  });

  await viewer.openSource(file);
  return viewer;
}

export async function mountController(container: HTMLElement, file: File) {
  const docs = createFOfficeDocs(container, {
    zoom: "fit-width",
    onFidelityChange: (report) => {
      if (report) {
        console.log(`Fidelity: ${report.level}`);
      }
    },
  });

  await docs.open(file);
  return docs;
}
```

### Multi-worker batch Word-to-PDF converter (`@f-office/convert`)

Install the batch converter when you need headless `.docx`/`.dotx`/`.docm` to PDF conversion with ZIP download in the browser:

```sh
npm install @f-office/convert @f-office/core
```

```ts
import {
  createBatchConverter,
  defaultZipFilename,
  downloadBlob,
} from "@f-office/convert";

export async function convertFilesToZip(files: FileList | File[]) {
  const converter = createBatchConverter({
    spawnWorker: () =>
      new Worker(new URL("@f-office/convert/worker", import.meta.url), {
        type: "module",
      }),
  });

  const stopLogging = converter.subscribe(() => {
    const { summary } = converter.getSnapshot();
    console.log(`${summary.done} of ${summary.total} finished`);
  });

  converter.addFiles(files);

  await new Promise<void>((resolve) => {
    const stopWaiting = converter.subscribe(() => {
      const { summary } = converter.getSnapshot();
      if (summary.queued === 0 && summary.active === 0) {
        stopWaiting();
        resolve();
      }
    });
  });

  const zip = await converter.buildZip();
  downloadBlob(zip, defaultZipFilename());
  stopLogging();
  await converter.dispose();
}
```

---

## Recipe 4: Low-level Engine in Browser or Node.js 20+

Install `@f-office/core` directly when you control layout, canvas painting, search, edits, redlining, or server-side WASM conversion:

```sh
npm install @f-office/core
```

### Browser with verified Compatifont CDN (or self-hosted mirror)

Bare `@f-office/core` makes zero network calls on its own. Wire `createCompatifontFetcher()` from `@f-office/core/compatifont` to load only the font families each document requests:

```ts
import { init, Renderer, loadFontsFor } from "@f-office/core";
import { createCompatifontFetcher } from "@f-office/core/compatifont";

export async function renderAndExport(
  docxBytes: Uint8Array,
  canvasCtx: CanvasRenderingContext2D,
): Promise<Uint8Array> {
  await init();

  const renderer = new Renderer();
  // Default: verified Compatifont CDN (cdn.compatifont.com)
  // Self-hosted mirror: createCompatifontFetcher({ baseUrl: "/fonts" })
  const fontFetcher = createCompatifontFetcher();
  await loadFontsFor(renderer, docxBytes, fontFetcher);

  using doc = renderer.openDocx(docxBytes, { target: "word-win" });
  using page = doc.renderPage(0, 96 * (globalThis.devicePixelRatio ?? 1));
  canvasCtx.putImageData(page.toImageData(), 0, 0);

  return doc.writePdf();
}
```

### Node.js 20+ with local font files

In Node.js, pass local `.ttf`/`.otf` files from disk (or use `createCompatifontFetcher()` if your runtime has network access):

```ts
import { readdir, readFile } from "node:fs/promises";
import path from "node:path";
import { init, Renderer, loadFontsFor, type FontFetcher } from "@f-office/core";

export async function convertDocxInNode(
  docxPath: string,
  fontsDir: string,
): Promise<Uint8Array> {
  await init();

  const fontFiles = (await readdir(fontsDir)).filter((name) =>
    /\.(ttf|otf|ttc)$/i.test(name),
  );
  let loadedLocalFonts = false;
  const localFonts: FontFetcher = async () => {
    if (loadedLocalFonts) return null;
    loadedLocalFonts = true;
    return Promise.all(
      fontFiles.map(async (name) => new Uint8Array(await readFile(path.join(fontsDir, name)))),
    );
  };

  const docxBytes = new Uint8Array(await readFile(docxPath));
  const renderer = new Renderer();
  await loadFontsFor(renderer, docxBytes, localFonts);

  using doc = renderer.openDocx(docxBytes, { target: "word-win" });
  return doc.writePdf();
}
```

---

## Recipe 5: Interactive Word Editor (`@f-office/docs-editor`)

`@f-office/docs-editor` runs the F-Office document editor as WebAssembly inside an element of your page. The person edits with Word's menus and toolbar on pages with Microsoft Word's pagination, and your code gets the edited DOCX file. The package brings `@f-office/core` along for its font catalog:

```sh
npm install @f-office/docs-editor
```

### Vanilla JS

`createDocsEditor()` loads the editor and the open fonts that the document names, and resolves when the editor runs. The editor fills its container, so give the container a height (for example `#editor { height: 100dvh }`):

```ts
import { canRunDocsEditor, createDocsEditor } from "@f-office/docs-editor";

const container = document.getElementById("editor");
if (container !== null && canRunDocsEditor()) {
  const response = await fetch("/report.docx");
  const editor = await createDocsEditor(container, {
    docx: await response.arrayBuffer(),
    title: "report.docx",
    onSave: ({ fileName, bytes }) => {
      void fetch(`/api/files/${encodeURIComponent(fileName)}`, { method: "PUT", body: bytes });
    },
    onDocumentChange: ({ revision }) => console.log("edited, revision", revision),
  });
  window.addEventListener("pagehide", () => editor.destroy());
}
```

Leave out `docx` to start with a new document. Without `onSave`, a save becomes a download of the browser, and without `onAction` the package downloads the files of the exports and Print and opens links in a new tab. `canRunDocsEditor()` returns `false` in a browser without WebAssembly SIMD or without WebGPU and WebGL 2, where `@f-office/docs` can still show the document.

### React and Next.js App Router

Start the editor in an effect and end it when the component unmounts. In the Next.js App Router, put the component in a `"use client"` file:

```tsx
"use client";

import { useEffect, useRef } from "react";
import { createDocsEditor, type DocsEditor } from "@f-office/docs-editor";

export function DocxEditor({ docx }: { docx: Uint8Array }) {
  const container = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const element = container.current;
    if (element === null) return;
    let editor: DocsEditor | null = null;
    let unmounted = false;
    createDocsEditor(element, { docx })
      .then((started) => {
        if (unmounted) started.destroy();
        else editor = started;
      })
      .catch((error: unknown) => console.error(error));
    return () => {
      unmounted = true;
      editor?.destroy();
    };
  }, [docx]);

  return <div ref={container} style={{ height: "100dvh" }} />;
}
```

A page runs one editor at a time. Calls that overlap, such as the two mounts of React's Strict Mode, start their editors in the order of the calls, so the last call's editor is the one that runs.

### Vite config

Exclude the editor from dependency pre-bundling, as you do for `@f-office/core`, so that the development server keeps the addresses of its WebAssembly file and its JavaScript glue:

```ts
export default {
  optimizeDeps: { exclude: ["@f-office/core", "@f-office/docs-editor"] },
};
```

Production builds of Vite and webpack copy both files as assets. Serve the glue file unchanged, because the editor's drawing worker imports it by its own address. A page that serves the two files itself passes their addresses as `glueUrl` and `wasmUrl`.

### Cross-origin isolation (COOP/COEP)

The editor runs with or without cross-origin isolation, so it needs no `Cross-Origin-Opener-Policy` or `Cross-Origin-Embedder-Policy` header. An app that sends `Cross-Origin-Embedder-Policy: require-corp` for its own reasons keeps the editor working, because the font CDN answers with CORS headers and the package hands the fonts to the editor as `blob:` addresses of the page's own origin.

### CSP

The editor needs the same policy as the viewer, plus `blob:` in `connect-src` for its fonts:

```text
script-src 'self' 'wasm-unsafe-eval';
worker-src 'self' blob:;
connect-src 'self' blob: https://cdn.compatifont.com;
```

---

## Production checklist

### Fonts

- **Default CDN:** `@f-office/docs-react`, `@f-office/docs`, `@f-office/docs-editor`, `@f-office/convert`, and `createCompatifontFetcher()` default to the verified Compatifont CDN (`cdn.compatifont.com`) with SHA-256 verification.
- **Self-hosted open fonts:** Serve `@compatifont/fonts` (its `catalog.json` and font files) from your own origin and pass `fontCdnUrl="/fonts"` to `<DocsApp />`, `fontCdnUrl: "/fonts"` to `createDocsEditor()`, `fontBaseUrl: "/fonts"` to `createBatchConverter()`, or `createCompatifontFetcher({ baseUrl: "/fonts" })` to `@f-office/core`.
- **Corporate or licensed fonts:** Combine local device fonts with `installedFonts` / `installedSource` from `@f-office/docs` or load your licensed `.ttf`/`.otf` files in a custom `FontFetcher`. See [Fonts & Open Fonts](fonts.md) for font matching details.

### Content Security Policy (CSP)

Allow WebAssembly compilation, module Web Workers, and your font origin:

```text
script-src 'self' 'wasm-unsafe-eval';
worker-src 'self' blob:;
connect-src 'self' https://cdn.compatifont.com;
```

If you self-host Compatifont files on your own origin, `connect-src 'self'` is enough. A page with `@f-office/docs-editor` adds `blob:` to `connect-src`, because the package hands the editor its fonts as `blob:` addresses.

### Mobile and large files

Open documents with `{ limits: "mobile" }` on phones or memory-constrained tabs, and wrap `@f-office/core/worker` with `createRecyclableWorkerRenderer` so WebAssembly linear memory returns to the OS after documents close:

```ts
import { createRecyclableWorkerRenderer } from "@f-office/core/worker";

export async function convertWithWorkerRecycling(
  docxBytes: Uint8Array,
): Promise<Uint8Array> {
  const client = createRecyclableWorkerRenderer(
    () =>
      new Worker(new URL("@f-office/core/worker", import.meta.url), {
        type: "module",
      }),
    { recycleAboveBytes: 128 * 1024 * 1024 },
  );

  await client.init();
  const doc = await client.openDocx(docxBytes, { limits: "mobile" });
  const pdf = await client.writePdf(doc.id);
  await client.closeDocx(doc.id);
  await client.dispose();
  return pdf;
}
```

### Localization and RTL

`@f-office/locales` ships 18 UI locales (`ar`, `de`, `en`, `es`, `fr`, `id`, `it`, `ja`, `ko`, `nl`, `pl`, `pt`, `ru`, `th`, `tr`, `vi`, `zh-Hans`, `zh-Hant`) as lazy subpath imports, with automatic right-to-left (`dir="rtl"`) layout for Arabic:

```tsx
import { DocsApp } from "@f-office/docs-react";
import "@f-office/docs-react/styles.css";
import ar from "@f-office/locales/ar";

export function ArabicDocsPage() {
  return (
    <div style={{ height: "100dvh" }}>
      <DocsApp locale="ar" messages={ar} reportFidelity={false} />
    </div>
  );
}
```

### Fidelity verification and air-gapped deployments

- Read `onFidelityChange` (on `<FOfficeDocs />` or `createFOfficeDocs()`) or `docs.fidelity` to inspect the typed fidelity report (`exact`, `approximate`, or `degraded`), font substitutions, and any missing glyphs.
- `<DocsApp />` includes a built-in **Compare with Word...** dialog (`reportFidelity`). For air-gapped or strictly private deployments, pass `reportFidelity={false}` to hide external reporting controls completely.
