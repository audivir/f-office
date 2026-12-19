# `@f-office/docs-editor`

`@f-office/docs-editor` is a WYSIWYG Word document editor for web pages. It runs the F-Office document editor as WebAssembly inside an element of your page and lays the document out with Microsoft Word's pagination. The person edits with Word's menus and toolbar, and your code gets the edited DOCX file.

The editor needs no server. It loads the open Compatifont fonts that stand in for Word's fonts from the Compatifont CDN and checks each file against its SHA-256.

## Install

```sh
npm install @f-office/docs-editor
```

## Quickstart

```ts
import { createDocsEditor } from "@f-office/docs-editor";

const response = await fetch("/report.docx");
const docx = new Uint8Array(await response.arrayBuffer());
const editor = await createDocsEditor(document.getElementById("editor")!, { docx, title: "report.docx" });
const edited = await editor.getDocx();
```

The editor fills its container, so give the container a height, for example `#editor { height: 100dvh }`. Leave out `docx` to start with a new document.

## Saving and the editor's actions

When the person saves the document, the editor calls `onSave` with the file's name and bytes. Menu items that need the page, such as Download, the exports, Print, Share or Open, reach your code as typed actions through `onAction`:

```ts
import { createDocsEditor, type DocsEditorAction } from "@f-office/docs-editor";

async function upload(fileName: string, body: BodyInit): Promise<void> {
  await fetch(`/api/files/${encodeURIComponent(fileName)}`, { method: "PUT", body });
}

function handleAction(action: DocsEditorAction): void {
  if (action.type === "exportPdf") void upload(action.fileName, action.bytes);
  else if (action.type === "custom") console.log("the page's own menu item", action.id);
}

const editor = await createDocsEditor(document.getElementById("editor")!, {
  title: "Quarterly report",
  chrome: { customItems: [{ id: "sign", menu: "insert", label: "Signature" }] },
  onSave: ({ fileName, bytes }) => void upload(fileName, bytes),
  onAction: handleAction,
  onDocumentChange: ({ revision }) => console.log("edited, revision", revision),
});
editor.setHostState({ sync: "saved" });
```

Without `onSave`, a save becomes a download of the browser. Without `onAction`, the package downloads every file that an action carries and opens links in a new tab.

The handle that `createDocsEditor` returns changes the running editor. `replaceDocument` opens another file in place, and `runCommand("bold")` runs a command as its menu item does. `setHostState` changes the title or the save state that the editor's header shows.

## React and Next.js

Start the editor in an effect, and end it when the component unmounts. In the Next.js App Router, put the component in a `"use client"` file.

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

A page runs one editor at a time, and a new editor ends the one before. Calls that overlap, such as the two mounts of React's Strict Mode, start their editors in the order of the calls, so the editor of the last call runs.

## Bundlers

The package finds its WebAssembly file and its JavaScript glue with `new URL(..., import.meta.url)`, which Vite and webpack copy as assets. Vite's development server must not pre-bundle the package, or the two files lose their place:

```ts
// vite.config.ts
export default {
  optimizeDeps: { exclude: ["@f-office/docs-editor"] },
};
```

A page that serves the two files itself copies `node_modules/@f-office/docs-editor/dist/wasm/` to its own folder and passes their addresses as `glueUrl` and `wasmUrl`. The editor's drawing worker imports the glue by its own address, so serve the glue file unchanged.

## Fonts

By default the editor loads the Compatifont fonts for the families that the document names, and more as the person types text that they do not cover. Pass `fontCdnUrl: "/fonts"` to load them from your own mirror of `@compatifont/fonts` (its `catalog.json` and font files) with the same SHA-256 checks.

A `fontFetcher` gives the page its own source of fonts by Word's family names, for example for licensed fonts. It returns `null` for a family that it does not have. With `fonts: "none"` the package loads no font at all, so the editor starts with the files of `fontUrls` alone and `uiFont` must name a family that they hold. `addFonts(files)` adds font files to the running editor.

## Browser support

`canRunDocsEditor()` returns whether the browser can run the editor, which needs WebAssembly SIMD and WebGPU or WebGL 2. Check it first, and show the document with a viewer such as `@f-office/docs` where it returns `false`.

The editor runs with or without cross-origin isolation. A page with `Cross-Origin-Embedder-Policy: require-corp` keeps working, because the font CDN sends CORS headers.

## Content Security Policy

Allow WebAssembly, the editor's module worker, the font files that the package hands the editor as `blob:` addresses, and the font CDN:

```text
script-src 'self' 'wasm-unsafe-eval';
worker-src 'self' blob:;
connect-src 'self' blob: https://cdn.compatifont.com;
```

With self-hosted fonts, `connect-src 'self' blob:` is enough.

## License

MIT. The open fonts that the editor loads are under the SIL Open Font License.
