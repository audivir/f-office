#!/usr/bin/env node
/**
 * Real Vite 8 consumer bundler smoke test against packed @f-office/core, @f-office/docs,
 * @f-office/docs-react and @f-office/docs-editor tarballs (zero src/ aliases). Verifies:
 *   1. Clean Vite 8 + React 19 production build
 *   2. Content-hashed WASM (< 15.5 MiB), lazy dictionaries.postcard (> 2 MiB), worker JS, and CSS emitted
 *   3. The editor's WebAssembly and JavaScript glue emitted byte for byte as their build.json
 *      records them, because the editor's raster worker imports the glue by its own address
 *   4. Zero unresolved bare "@f-office/core", "@f-office/docs" or "@f-office/docs-editor"
 *      specifiers in emitted JS bundles
 */
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const scriptsDir = path.dirname(fileURLToPath(import.meta.url));
const packagesDir = path.resolve(scriptsDir, "..");
const tempRoot = mkdtempSync(path.join(tmpdir(), "f-office-vite-smoke-"));

function run(cmd, args, cwd) {
  return execFileSync(cmd, args, {
    cwd,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "inherit"],
  }).trim();
}

try {
  const tarballsDir = path.join(tempRoot, "tarballs");
  mkdirSync(tarballsDir, { recursive: true });

  const tarballs = {};
  for (const name of ["locales", "core", "docs", "docs-react", "docs-editor"]) {
    const pkgDir = path.join(packagesDir, name);
    const out = run("pnpm", ["pack", "--pack-destination", tarballsDir], pkgDir);
    const tgz = out.split(/\r?\n/).find((line) => line.endsWith(".tgz"));
    assert.ok(tgz, `pnpm pack produced no .tgz for ${name}: ${out}`);
    tarballs[name] = path.isAbsolute(tgz) ? tgz : path.join(tarballsDir, tgz);
  }

  const appDir = path.join(tempRoot, "consumer");
  mkdirSync(path.join(appDir, "src"), { recursive: true });

  writeFileSync(
    path.join(appDir, "package.json"),
    JSON.stringify(
      {
        name: "f-office-vite-smoke-consumer",
        private: true,
        type: "module",
        dependencies: {
          "@f-office/locales": `file:${tarballs.locales}`,
          "@f-office/core": `file:${tarballs.core}`,
          "@f-office/docs": `file:${tarballs.docs}`,
          "@f-office/docs-react": `file:${tarballs["docs-react"]}`,
          "@f-office/docs-editor": `file:${tarballs["docs-editor"]}`,
          react: "19.3.1",
          "react-dom": "19.3.1",
        },
        devDependencies: {
          "@vitejs/plugin-react": "6.1.2",
          vite: "8.3.5",
        },
        pnpm: {
          overrides: {
            "@f-office/locales": `file:${tarballs.locales}`,
            "@f-office/core": `file:${tarballs.core}`,
            "@f-office/docs": `file:${tarballs.docs}`,
          },
        },
      },
      null,
      2,
    ),
  );

  writeFileSync(
    path.join(appDir, "vite.config.mjs"),
    `import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";
export default defineConfig({
  plugins: [react()],
  optimizeDeps: { exclude: ["@f-office/core", "@f-office/docs-editor"] },
});
`,
  );

  writeFileSync(
    path.join(appDir, "index.html"),
    `<!doctype html>
<html lang="en">
  <body>
    <div id="root"></div>
    <div id="editor" style="height: 600px"></div>
    <script type="module" src="/src/main.jsx"></script>
  </body>
</html>
`,
  );

  writeFileSync(
    path.join(appDir, "src", "main.jsx"),
    `import { createRoot } from "react-dom/client";
import {
  DocsApp,
  DocsCanvas,
  DocsDialogs,
  DocsMark,
  DocsProvider,
  FOfficeDocs,
} from "@f-office/docs-react";
import "@f-office/docs-react/styles.css";
import { canRunDocsEditor, createDocsEditor } from "@f-office/docs-editor";

const root = document.getElementById("root");
if (root) {
  createRoot(root).render(
    <DocsProvider>
      <DocsMark />
      <DocsCanvas />
      <DocsDialogs />
      <FOfficeDocs />
      <DocsApp />
    </DocsProvider>,
  );
}
const editor = document.getElementById("editor");
if (editor && canRunDocsEditor()) {
  void createDocsEditor(editor, { title: "Smoke" });
}
`,
  );

  console.log("Installing packed @f-office tarballs into temp Vite consumer...");
  execFileSync("pnpm", ["install", "--no-frozen-lockfile"], {
    cwd: appDir,
    stdio: "inherit",
  });

  console.log("Building temp Vite 8 consumer app...");
  execFileSync("pnpm", ["exec", "vite", "build"], {
    cwd: appDir,
    stdio: "inherit",
  });

  const assetsDir = path.join(appDir, "dist", "assets");
  const assets = readdirSync(assetsDir);
  const sha256Of = (file) =>
    createHash("sha256").update(readFileSync(path.join(assetsDir, file))).digest("hex");

  // The editor's two files, found by the SHA-256 that its build recorded.
  const editorBuild = JSON.parse(
    readFileSync(path.join(packagesDir, "docs-editor", "dist", "wasm", "build.json"), "utf8"),
  );
  const editorFiles = {};
  for (const [name, record] of Object.entries(editorBuild.files)) {
    const emitted = assets.filter((f) => sha256Of(f) === record.sha256);
    assert.equal(
      emitted.length,
      1,
      `expected the editor's ${name} once, byte for byte, in dist/assets, got: ${emitted.join(", ")}`,
    );
    editorFiles[name] = emitted[0];
  }
  assert.ok(editorFiles["f_office_editor_bg.wasm"].endsWith(".wasm"));
  assert.ok(editorFiles["f_office_editor.js"].endsWith(".js"));
  const editorAssets = new Set(Object.values(editorFiles));
  const entryChunks = assets.filter((f) => f.endsWith(".js") && !editorAssets.has(f));
  for (const file of editorAssets) {
    assert.ok(
      entryChunks.some((chunk) => readFileSync(path.join(assetsDir, chunk), "utf8").includes(file)),
      `no emitted chunk refers to the editor's ${file}`,
    );
  }

  const wasmFile = assets.find((f) => f.endsWith(".wasm") && !editorAssets.has(f));
  const dictFile = assets.find((f) => f.endsWith(".postcard"));
  const cssFile = assets.find((f) => f.endsWith(".css"));
  const jsFiles = entryChunks;

  assert.ok(wasmFile, `expected hashed .wasm in dist/assets, got: ${assets.join(", ")}`);
  assert.ok(dictFile, `expected hashed .postcard in dist/assets, got: ${assets.join(", ")}`);
  assert.ok(cssFile, `expected hashed .css in dist/assets, got: ${assets.join(", ")}`);
  assert.ok(jsFiles.length >= 2, `expected main + worker JS chunks, got: ${jsFiles.join(", ")}`);

  const wasmSize = statSync(path.join(assetsDir, wasmFile)).size;
  const dictSize = statSync(path.join(assetsDir, dictFile)).size;
  // The optimized WASM measured 8.88 MiB in 0.5.2, 9.19 MiB in 0.6.0, 10.07 MiB in 0.9.1,
  // 11.34 MiB in 0.13.0 (with legacy .doc support in f-office-doc), and 14.06 MiB in 0.15.0
  // (with collaborative editing in f-office-docs-collab). A bundle that accidentally embeds
  // dictionaries.postcard (>2 MiB) or the extended hyphenation tables exceeds 16 MiB, so
  // 15.5 MiB still catches such a leak.
  assert.ok(wasmSize < 15.5 * 1024 * 1024, `expected optimized WASM < 15.5 MiB, got ${wasmSize}`);
  assert.ok(dictSize > 2 * 1024 * 1024, `expected dictionaries.postcard > 2 MiB, got ${dictSize}`);

  for (const jsFile of jsFiles) {
    const text = readFileSync(path.join(assetsDir, jsFile), "utf8");
    assert.ok(
      !/\bimport\s*\(\s*["']@f-office\/(core|docs|docs-editor)["']\s*\)/.test(text),
      `bare @f-office dynamic import leaked into emitted chunk ${jsFile}`,
    );
    assert.ok(
      !/\bfrom\s*["']@f-office\/(core|docs|docs-editor)["']/.test(text),
      `bare @f-office static import leaked into emitted chunk ${jsFile}`,
    );
  }

  console.log(
    `Vite 8 consumer smoke test passed: wasm=${wasmFile} (${(wasmSize / 1048576).toFixed(2)} MiB), dict=${dictFile} (${(dictSize / 1048576).toFixed(2)} MiB), editor=${editorFiles["f_office_editor_bg.wasm"]} + ${editorFiles["f_office_editor.js"]}, chunks=${jsFiles.length}.`,
  );
} finally {
  rmSync(tempRoot, { recursive: true, force: true });
}
