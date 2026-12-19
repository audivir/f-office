# F-Office editor

The F-Office editor is a WYSIWYG Word document editor written in Rust on GPUI, the user interface framework of the Zed editor. It edits DOCX files with Word's menus and toolbar and lays the pages out with the F-Office engine. It runs as a desktop app or as WebAssembly in a web page.

This folder is a Cargo workspace of its own. It holds the editor crate `f-office-editor` and `f-office-kitchen-sink`, which writes the long test documents of the editor's latency tests. Both use the engine's crates in `../crates/` by path, and the repository's main workspace does not build them.

## Desktop app

Open one or more DOCX files, each in a window of its own, or a new document when you name none:

```sh
cargo run --release --manifest-path editor/Cargo.toml -- report.docx
```

The desktop app uses the fonts that are installed on the machine.

## Web pages

For a web page, use the npm package [`@f-office/docs-editor`](../packages/docs-editor/README.md). It ships this editor as WebAssembly with a typed JavaScript API, and it loads the open fonts that stand in for Word's fonts by itself.

To build the package from this checkout, you need the Rust target `wasm32-unknown-unknown` and `wasm-bindgen-cli` at the version that `editor/Cargo.toml` pins. The build also needs Binaryen's `wasm-opt` at the version that `packages/docs-editor/scripts/build.mjs` names. Then run:

```sh
pnpm --dir packages install
pnpm --dir packages/docs-editor build
pnpm --dir packages/docs-editor test
```

The build writes the optimized module and its JavaScript glue into `packages/docs-editor/dist/`, with a `build.json` that records their SHA-256. The folder `web/` holds the editor's own test page, and its README says how to build and serve it.
