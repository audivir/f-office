# Browser Editor Test Page

## TL;DR

Build the WebAssembly editor bundle into `editor/web/pkg/` and serve `editor/web/` with `Cross-Origin-Opener-Policy: same-origin` and `Cross-Origin-Embedder-Policy: require-corp` headers so the editor can use `SharedArrayBuffer` and its raster Web Worker.

## Prerequisites

- Rust target: `rustup target add wasm32-unknown-unknown`
- Matching `wasm-bindgen`: `cargo install --locked wasm-bindgen-cli --version 0.2.130`
- Optional for release size optimization: Binaryen `wasm-opt` on `PATH`

## Building the WebAssembly bundle

Development build:

```sh
cargo build --manifest-path editor/Cargo.toml --target wasm32-unknown-unknown --lib
wasm-bindgen --target web --out-dir editor/web/pkg \
  editor/target/wasm32-unknown-unknown/debug/f_office_editor.wasm
```

Release build (`wasm-release` + `wasm-opt -Oz`):

```sh
cargo build --manifest-path editor/Cargo.toml --target wasm32-unknown-unknown --profile wasm-release --lib
wasm-bindgen --target web --out-dir editor/web/pkg \
  editor/target/wasm32-unknown-unknown/wasm-release/f_office_editor.wasm
wasm-opt -Oz --enable-simd --enable-bulk-memory --enable-nontrapping-float-to-int \
  editor/web/pkg/f_office_editor_bg.wasm -o editor/web/pkg/f_office_editor_bg.wasm
```

Serve `editor/web/` over HTTP with COOP/COEP headers (`Cross-Origin-Opener-Policy: same-origin`, `Cross-Origin-Embedder-Policy: require-corp`) and provide `/fonts/manifest.json` plus Latin and CJK UI font files under `/fonts/` if you want local UI fonts.

## Query Parameters

- `?embed`: mounts the editor inside a host page container with an external header bar.
- `?doc=NAME`: opens `documents/NAME` in place of a blank document.
- `?font=NAME`: loads `documents/NAME` as an extra font (repeatable).
- `?room=NAME`: a local stand-in of the live room. The tabs of one browser that open the same room and the same document see each other's carets, selections, name flags and avatars, over a `BroadcastChannel`; only the presence travels, never an edit. `?person=ID` makes two tabs one person, `?name=TEXT` names them, `?role=editor|commenter|viewer|owner` sets the role (default `editor`) and `?agent` marks an agent. The page records the presences that it gives the editor in `window.__foffice_presences` and each change of follow mode in `window.__foffice_follows`.
- `?bench`: loads the bundle built with `--features bench` from `bench/pkg/`, exposing `window.__foffice_latency` (`report()`, `reset()`, and `injectRasterFaults(delayMs, suppress, inFrameDrawing)`).

## Automated IME Testing

The page publishes read-only editor state on `window.__foffice_editor_state` (`text`, `composing`, `lastImeBounds`, `selectionStart`, `selectionEnd`, `imeEventsSeen`, `pageCount`, `fontFaceCount`).

Minimal Playwright + CDP example:

```js
const cdp = await page.context().newCDPSession(page);
await page.goto("http://127.0.0.1:8765/");
await page.waitForFunction(() => window.__foffice_editor_boot?.ready && window.__foffice_first_frame);
await page.mouse.click(400, 246);
await cdp.send("Input.imeSetComposition", { text: "にほんご", selectionStart: 4, selectionEnd: 4 });
const composing = await page.evaluate(() => window.__foffice_editor_state); // { composing: true, lastImeBounds: [x,y,w,h], ... }
await cdp.send("Input.insertText", { text: "日本語" });
const committed = await page.evaluate(() => window.__foffice_editor_state); // { composing: false, text: "日本語", ... }
```
