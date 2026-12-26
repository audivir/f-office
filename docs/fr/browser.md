---
slug: "browser"
title: "Navigateur & React"
description: "Affichez des documents Microsoft Word (.docx) directement dans le navigateur via WebAssembly avec @f-office/docs-react, @f-office/docs et @f-office/core."
section: "SDK"
order: 6
---

Les paquets de F-Office pour le navigateur exécutent son moteur en WebAssembly dans le navigateur de l'utilisateur. Une application web peut s'en servir pour ouvrir des fichiers Word (`.docx`), dessiner leurs pages, y faire des recherches et les exporter en PDF, et le fichier n'est jamais envoyé à un serveur. Le [convertisseur Word en PDF](https://f-office.org/fr/word-to-pdf) de ce site fonctionne ainsi.

Cette page liste les paquets et montre la visionneuse React complète et le composant React headless. Elle montre ensuite le moteur bas niveau, `@f-office/core`, et se termine par les réglages de Vite et de la Content Security Policy et par les navigateurs dont F-Office a besoin.

## Paquets

| Paquet                 | Rôle                                                                                                                     |
| ---------------------- | ------------------------------------------------------------------------------------------------------------------------ |
| `@f-office/docs-react` | Visionneuse React 19 complète (`<DocsApp />`), primitives composables (`<DocsProvider>`) et composant headless `<FOfficeDocs />` |
| `@f-office/docs`       | Web Component `<f-office-docs>` indépendant de tout framework                                                            |
| `@f-office/core`       | Moteur de rendu WebAssembly bas niveau (`Renderer`, client Web Worker, export PDF, recherche de texte)                   |

## Visionneuse React 19 complète (`<DocsApp />`)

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

Intégrez un canevas de document sans menus ni barre d'outils :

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

## Moteur bas niveau (`@f-office/core`)

Utilisez `@f-office/core` directement dans les navigateurs ou Node.js 20+, ou exécutez-le hors du thread principal avec `@f-office/core/worker` :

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

## Configuration du bundler Vite & CSP

Excluez `@f-office/core` du pré-bundling des dépendances dans `vite.config.ts` afin que Vite préserve l'URL de la ressource `.wasm` :

```ts
export default {
  optimizeDeps: { exclude: ["@f-office/core"] },
};
```

Pour les applications soumises à une Content Security Policy stricte :

```text
script-src 'self' 'wasm-unsafe-eval';
worker-src 'self' blob:;
connect-src 'self' https://cdn.compatifont.com;
```

## Prérequis navigateur

Nécessite WebAssembly SIMD128 (Chrome 91+, Firefox 89+, Safari 16.4+, Node.js 20+). Sur téléphone ou dans les onglets disposant de peu de RAM, ouvrez les fichiers avec `{ limits: "mobile" }` et utilisez `createRecyclableWorkerRenderer` depuis `@f-office/core/worker` afin que la mémoire WebAssembly soit restituée au système d'exploitation à la fermeture des documents.
