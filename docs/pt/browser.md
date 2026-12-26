---
slug: "browser"
title: "Navegador e React"
description: "Renderize documentos do Microsoft Word (.docx) no navegador com WebAssembly usando @f-office/docs-react, @f-office/docs e @f-office/core."
section: "SDKs"
order: 6
---

Os pacotes do F-Office para o navegador executam o motor dele como WebAssembly no navegador do usuário. Uma aplicação web pode usá-los para abrir arquivos do Word (`.docx`), desenhar suas páginas, pesquisar neles e exportá-los para PDF, e o arquivo nunca é enviado para um servidor. O [conversor de Word para PDF](https://f-office.org/pt/word-to-pdf) deste site funciona assim.

Esta página lista os pacotes e mostra o visualizador completo em React e o componente React headless. Depois mostra o motor de baixo nível, `@f-office/core`, e termina com as configurações do Vite e da Content Security Policy e com os navegadores de que o F-Office precisa.

## Pacotes

| Pacote                 | Finalidade                                                                                                           |
| ---------------------- | -------------------------------------------------------------------------------------------------------------------- |
| `@f-office/docs-react` | Visualizador completo em React 19 (`<DocsApp />`), primitivas componíveis (`<DocsProvider>`) e `<FOfficeDocs />` headless |
| `@f-office/docs`       | Web component `<f-office-docs>` independente de framework                                                            |
| `@f-office/core`       | Renderizador WebAssembly de baixo nível (`Renderer`, cliente Web Worker, exportação de PDF e busca de texto)         |

## Visualizador completo em React 19 (`<DocsApp />`)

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

## Wrapper React headless (`<FOfficeDocs />`)

Incorpore um canvas de documento sem menus nem barras de ferramentas:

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

## Motor de baixo nível (`@f-office/core`)

Use `@f-office/core` diretamente em navegadores ou no Node.js 20+, ou execute-o fora da thread principal com `@f-office/core/worker`:

```ts
import { init, Renderer, loadFontsFor } from "@f-office/core";

await init();

const renderer = new Renderer();
await loadFontsFor(renderer, docxBytes, async (family) => {
  return fetchFontFamily(family);
});

using doc = renderer.openDocx(docxBytes);
using page = doc.renderPage(0, 96 * (globalThis.devicePixelRatio ?? 1));
canvasCtx.putImageData(page.toImageData(), 0, 0);

const pdfBytes = doc.writePdf();
```

## Configuração do Vite e CSP

Exclua `@f-office/core` do pré-empacotamento de dependências no `vite.config.ts` para que o Vite preserve a URL do asset `.wasm`:

```ts
export default {
  optimizeDeps: { exclude: ["@f-office/core"] },
};
```

Para aplicações que rodam sob uma Content Security Policy estrita:

```text
script-src 'self' 'wasm-unsafe-eval';
worker-src 'self' blob:;
connect-src 'self' https://cdn.compatifont.com;
```

## Requisitos do navegador

Requer WebAssembly SIMD128 (Chrome 91+, Firefox 89+, Safari 16.4+, Node.js 20+). Em celulares ou abas com pouca RAM, abra os arquivos com `{ limits: "mobile" }` e use `createRecyclableWorkerRenderer` de `@f-office/core/worker` para que a memória WebAssembly seja devolvida ao sistema operacional quando os documentos forem fechados.
