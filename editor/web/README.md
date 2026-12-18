# Browser Editor Test Page

## TL;DR

Run one command from the repository root to build the WebAssembly editor and start a local HTTP server with Latin and Japanese fonts on Windows, WSL, macOS, or Linux:

```sh
editor serve --port 8765
```

When the socket is bound, the server prints `READY http://127.0.0.1:8765/` and serves `/healthz` (`{ "ready": true, "coop": true, "url": "..." }`).

## Prerequisites

- Rust target: `rustup target add wasm32-unknown-unknown`
- Matching `wasm-bindgen`: `cargo install --locked wasm-bindgen-cli --version 0.2.130`
- Optional for `--release`: Binaryen `wasm-opt` on `PATH` (or in `~/.cache/f-office/wasm-tools/binaryen-version_133/bin/`)

## Commands and Flags

| Command | Purpose |
|---|---|
| `editor serve --port 8765` | Build `editor/web/pkg/` and start the HTTP server |
| `editor build` | Build `editor/web/pkg/` without starting the server |
| `editor smoke` | Build and run the headless Chromium smoke suite with the 50-page kitchen-sink document |
| `editor build --bench` | Build `editor/web/bench/pkg/`, the bundle with the benchmark hooks, which no shipped build has |
| `editor perf` | Build the bundle with the benchmark hooks and run browser latency checks |

Common flags:

- `--no-build`: skip compiling WASM before serving or running `smoke` (reuses `editor/web/pkg/`)
- `--release`: compile with `--profile wasm-release` and optimize with `wasm-opt -Oz`
- `smoke` and `perf` start their two servers on free ports unless `--port N` names the first (the second takes `N + 1`), and each headless Chrome takes a free DevTools port, so that the checks of several checkouts run at once.
- `--no-coop`: omit `Cross-Origin-Opener-Policy` and `Cross-Origin-Embedder-Policy` headers
- `--font-dir DIR`: search `DIR` before system font folders for `/fonts/<name>` (repeatable)
- `--host ADDR` / `--port PORT`: bind address and port (default `127.0.0.1:8765`)
- `--bench` (`build`, `serve`): the bundle with the benchmark hooks, in `editor/web/bench/pkg/`; the page loads it with `?bench`

The server auto-detects Latin and Japanese fonts from `--font-dir`, Linux system font folders (Liberation, IPA Gothic, Noto, DejaVu), WSL `/mnt/c/Windows/Fonts`, Windows `C:\Windows\Fonts`, macOS system font folders, and embedded open fonts (`Arimo CF`).

## Automated Japanese IME Testing

The page publishes read-only editor state on `window.__foffice_editor_state` (`text`, `composing`, `lastImeBounds`, `selectionStart`, `selectionEnd`, `imeEventsSeen`, `pageCount`, `fontFaceCount`).

Minimal Playwright + CDP example against `editor serve --port 8765`:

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

## Latency Runs

`editor perf` builds the bundle with the benchmark hooks in release mode, serves it with and without COOP and COEP, and drives headless Chrome over CDP. It writes a JSON report (`target/editor-perf/report.json` by default) and exits with 1 when a check fails, or when the host's calibration passed and a budget, a recurring severe stall or a regression fails.

```sh
editor perf [--pages 200 | --doc FILE] [--baseline PKG_DIR] [--runs 5] [--report FILE] [--port N] [--no-build] [--dev]
```

- `--pages N`: the pages of the kitchen-sink document that the scenarios open (200), written into `editor/web/documents/` and loaded with `?doc=NAME`, with the font of the engine's tests, `tests/fonts/Carlito-Regular.ttf`, beside it, which the page loads with `?font=NAME`, so that the editor lays it out on the same N pages as those tests on every machine; the runner checks the N pages before it measures.
- `--doc FILE`: a DOCX file that the scenarios open in place of the kitchen-sink document, copied into `editor/web/documents/`.
- `--baseline PKG_DIR`: the baseline's bundle with the benchmark hooks (`editor/web/bench/pkg/` of another checkout), copied into `editor/web/bench/baseline/pkg/` and loaded with `?bench=baseline`. Each run then measures both bundles, the first of the two changing from run to run, and the report names each metric that is 20% and 5 ms slower in at least 3 of 5 pairs.
- `--dev`: a dev build, whose report says that it measures nothing.
- `--cpu-profile DIR`: a CPU profile of the main thread during the cold open and each scenario of the first run's page of this checkout, as `DIR/<scenario>.cpuprofile`, which Chrome's DevTools open and `a CPU profile analyzer` sums by function. The bundle with the benchmark hooks keeps its functions' names for it. The sampling slows the page, so the report says that such a run measures nothing.

The page with `?bench` exposes `window.__foffice_latency`: `report()` (the input ledger's records, dispositions and the editor's memory figures, with the live heap of the build's counting allocator), `reset()`, and `injectRasterFaults(delayMs, suppress, inFrameDrawing)`. The runner first tests the measurement itself with these faults, then plays the scenarios of each run: the four milestones of the cold open, a typing burst, select-and-replace with Enter and Undo, wheel scroll and a drag that selects, Japanese composition, find, zoom and a large paste, and cycles of typing and undo whose live heap and retained images must reach a plateau: the module's linear memory never shrinks, so that a moment's peak can grow it, while the live heap falls when the editor frees what it held. The live heap moves between a few states as the editor's caches hold more or less, so that a leak shows as a last half of cycles whose smallest live heap passes the first half's largest. Before and after each run, and before and after the self-tests that read times, it times idle animation frames and the delay of the main thread's tasks, and reads the machine's load of the last minute per CPU, which must not pass 1; a run that fails this calibration runs once more, and a second failure makes the verdict `inconclusive`. The self-tests run once more in the same way, and a self-test that reads times and fails on a host whose calibration failed twice makes the verdict `inconclusive`, not `fail`. The budgets are in `editor/tests/perf-budgets.tsv`. Each metric of the report gives the inputs' times to the canvas update and to the visible frame, and the phases between the input ledger's stamps: `toHandler`, `handlerToCommand`, `commandToLayout`, `layoutToRasterRequest`, `rasterRequestToAnswer`, `answerToCanvasUpdate` and `canvasUpdateToPresentation`.
