---
slug: "browser"
title: "브라우저 & React"
description: "@f-office/docs-react, @f-office/docs, @f-office/core와 WebAssembly로 Microsoft Word(.docx) 문서를 브라우저에서 직접 렌더링합니다."
section: "SDK"
order: 6
---

F-Office의 브라우저용 패키지는 엔진을 WebAssembly로 사용자의 브라우저에서 실행합니다. 웹 앱은 이 패키지로 Word(`.docx`) 파일을 열고, 페이지를 그리고, 검색하고, PDF로 내보낼 수 있으며, 파일은 서버에 업로드되지 않습니다. 이 사이트의 [Word에서 PDF 변환기](https://f-office.org/ko/word-to-pdf)도 이렇게 동작합니다.

이 페이지에서는 패키지를 나열하고 React 전체 뷰어와 헤드리스 React 컴포넌트를 보여 줍니다. 이어서 저수준 엔진 `@f-office/core`를 보여 주고, 마지막으로 Vite와 Content Security Policy 설정, 그리고 F-Office에 필요한 브라우저를 설명합니다.

## 패키지

| 패키지                 | 용도                                                                                                                   |
| ---------------------- | ---------------------------------------------------------------------------------------------------------------------- |
| `@f-office/docs-react` | 전체 기능 React 19 뷰어(`<DocsApp />`), 조합 가능한 프리미티브(`<DocsProvider>`), 헤드리스 `<FOfficeDocs />`           |
| `@f-office/docs`       | 프레임워크에 독립적인 `<f-office-docs>` 웹 컴포넌트                                                                    |
| `@f-office/core`       | 저수준 WebAssembly 렌더러(`Renderer`, Web Worker 클라이언트, PDF 내보내기, 텍스트 검색)                                |

## React 19 전체 뷰어 (`<DocsApp />`)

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

## 헤드리스 React 래퍼 (`<FOfficeDocs />`)

메뉴나 툴바 UI 없이 문서 캔버스만 임베드합니다.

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

## 저수준 엔진 (`@f-office/core`)

브라우저나 Node.js 20+에서 `@f-office/core`를 직접 사용하거나, `@f-office/core/worker`로 메인 스레드 밖에서 실행할 수 있습니다.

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

## Vite 번들러 및 CSP 설정

Vite가 `.wasm` 에셋 URL을 올바르게 유지할 수 있도록 `vite.config.ts`의 의존성 사전 번들링에서 `@f-office/core`를 제외하세요.

```ts
export default {
  optimizeDeps: { exclude: ["@f-office/core"] },
};
```

엄격한 Content Security Policy(CSP) 환경에서 실행되는 앱에는 다음 설정이 필요합니다.

```text
script-src 'self' 'wasm-unsafe-eval';
worker-src 'self' blob:;
connect-src 'self' https://cdn.compatifont.com;
```

## 브라우저 요구 사항

WebAssembly SIMD128이 필요합니다(Chrome 91+, Firefox 89+, Safari 16.4+, Node.js 20+). 모바일 기기나 메모리가 부족한 탭에서는 `{ limits: "mobile" }` 옵션으로 파일을 열고 `@f-office/core/worker`의 `createRecyclableWorkerRenderer`를 사용하면 문서를 닫을 때 WebAssembly 메모리가 OS로 반환됩니다.
