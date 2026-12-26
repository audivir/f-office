---
slug: "browser"
title: "Tarayıcı ve React"
description: "@f-office/docs-react, @f-office/docs ve @f-office/core ile Microsoft Word (.docx) belgelerini WebAssembly üzerinden doğrudan tarayıcıda işleyin."
section: "SDK'ler"
order: 6
---

F-Office'in tarayıcı paketleri, motorunu WebAssembly olarak kullanıcının tarayıcısında çalıştırır. Bir web uygulaması bu paketlerle Word (`.docx`) dosyalarını açabilir, sayfalarını çizebilir, içlerinde arama yapabilir ve onları PDF'ye aktarabilir, dosya da hiçbir zaman bir sunucuya yüklenmez. Bu sitedeki [Word'den PDF'ye dönüştürücü](https://f-office.org/tr/word-to-pdf) de böyle çalışır.

Bu sayfa paketleri listeler ve tam React görüntüleyicisini ve başlıksız React bileşenini gösterir. Ardından düşük seviyeli motor `@f-office/core`'u gösterir ve Vite ile Content Security Policy ayarlarıyla ve F-Office'in ihtiyaç duyduğu tarayıcılarla biter.

## Paketler

| Paket                  | Amaç                                                                                                                     |
| ---------------------- | ------------------------------------------------------------------------------------------------------------------------ |
| `@f-office/docs-react` | Tam React 19 görüntüleyici (`<DocsApp />`), birleştirilebilir temel bileşenler (`<DocsProvider>`) ve başlıksız `<FOfficeDocs />` |
| `@f-office/docs`       | Çatıdan bağımsız `<f-office-docs>` web bileşeni                                                                          |
| `@f-office/core`       | Düşük seviyeli WebAssembly işleyici (`Renderer`, Web Worker istemcisi, PDF dışa aktarma, metin arama)                    |

## React 19 tam görüntüleyici (`<DocsApp />`)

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

## Başlıksız React sarmalayıcısı (`<FOfficeDocs />`)

Menüler veya araç çubuğu çerçevesi olmadan bir belge tuvali gömün:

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

## Düşük seviyeli motor (`@f-office/core`)

`@f-office/core` paketini doğrudan tarayıcılarda veya Node.js 20+ üzerinde kullanın ya da `@f-office/core/worker` ile ana iş parçacığının dışında çalıştırın:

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

## Vite paketleyici ve CSP yapılandırması

Vite'ın `.wasm` varlık URL'sini koruması için `vite.config.ts` içinde `@f-office/core` paketini bağımlılık ön paketlemesinden hariç tutun:

```ts
export default {
  optimizeDeps: { exclude: ["@f-office/core"] },
};
```

Sıkı bir İçerik Güvenlik Politikası (Content Security Policy) altında çalışan uygulamalar için:

```text
script-src 'self' 'wasm-unsafe-eval';
worker-src 'self' blob:;
connect-src 'self' https://cdn.compatifont.com;
```

## Tarayıcı gereksinimleri

WebAssembly SIMD128 gerektirir (Chrome 91+, Firefox 89+, Safari 16.4+, Node.js 20+). Telefonlar veya düşük RAM'li sekmeler için dosyaları `{ limits: "mobile" }` ile açın ve belgeler kapandığında WebAssembly belleğinin işletim sistemine geri verilmesi için `@f-office/core/worker` içinden `createRecyclableWorkerRenderer` kullanın.
