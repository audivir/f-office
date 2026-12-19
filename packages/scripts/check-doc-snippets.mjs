#!/usr/bin/env node
/**
 * Extracts TypeScript (`ts`) and TSX (`tsx`) fenced code blocks from the
 * integration and browser guides (`integrate.md` and `browser.md`) and from the
 * package READMEs of PACKAGE_DOC_FILES, and typechecks them with strict
 * `tsc --noEmit` against the built local workspace declarations for
 * `@f-office/{core,docs,docs-react,docs-editor,convert,locales}`.
 *
 * Pass `--docs-dir <path>` to check a custom docs folder; otherwise checks
 * `docs/` at the repository root (or the unique top-level mirror folder
 * containing `docs/integrate.md`). Exits non-zero with original Markdown file
 * and line numbers on any type error.
 */
import { spawnSync } from "node:child_process";
import {
  existsSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const scriptsDir = path.dirname(fileURLToPath(import.meta.url));
const packagesDir = path.resolve(scriptsDir, "..");
const repoDir = path.resolve(packagesDir, "..");

const DOC_FILES = ["integrate.md", "browser.md"];
// Package READMEs whose snippets are checked too, relative to packages/.
const PACKAGE_DOC_FILES = ["docs-editor/README.md"];

function resolveDocsDir() {
  const args = process.argv.slice(2);
  const flagIndex = args.indexOf("--docs-dir");
  if (flagIndex !== -1 && args[flagIndex + 1]) {
    return path.resolve(args[flagIndex + 1]);
  }
  const rootDocs = path.join(repoDir, "docs");
  if (existsSync(path.join(rootDocs, DOC_FILES[0]))) {
    return rootDocs;
  }
  for (const entry of readdirSync(repoDir, { withFileTypes: true })) {
    if (!entry.isDirectory() || entry.name.startsWith(".")) continue;
    if (entry.name === "target" || entry.name === "node_modules") continue;
    const candidate = path.join(repoDir, entry.name, "docs");
    if (DOC_FILES.every((name) => existsSync(path.join(candidate, name)))) {
      return candidate;
    }
  }
  return rootDocs;
}

const docsDir = resolveDocsDir();

const REQUIRED_DIST_FILES = [
  "core/dist/index.d.ts",
  "core/dist/compatifont.d.ts",
  "core/dist/worker.d.ts",
  "docs/dist/index.d.ts",
  "docs-react/dist/index.d.ts",
  "docs-editor/dist/index.d.ts",
  "convert/dist/index.d.ts",
  "locales/dist/index.d.ts",
  "locales/dist/catalogs/ar.d.ts",
];

function findTscBin() {
  const candidates = [
    path.join(packagesDir, "docs-react", "node_modules", ".bin", "tsc"),
    path.join(packagesDir, "convert", "node_modules", ".bin", "tsc"),
    path.join(packagesDir, "docs", "node_modules", ".bin", "tsc"),
    path.join(packagesDir, "core", "node_modules", ".bin", "tsc"),
    path.join(packagesDir, "locales", "node_modules", ".bin", "tsc"),
    path.join(packagesDir, "node_modules", ".bin", "tsc"),
  ];
  return candidates.find((p) => existsSync(p)) ?? "tsc";
}

function extractSnippets(filePath) {
  const relPath = path.relative(repoDir, filePath);
  const lines = readFileSync(filePath, "utf8").split(/\r?\n/);
  const snippets = [];

  let inFence = false;
  let fenceLang = "";
  let skipFence = false;
  let startLine = 0;
  let buffer = [];

  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i];
    if (!inFence) {
      const open = line.match(/^```([a-zA-Z0-9_-]+)(.*)$/);
      if (open) {
        inFence = true;
        fenceLang = open[1].toLowerCase();
        const flags = open[2]
          .trim()
          .split(/\s+/)
          .filter(Boolean)
          .map((flag) => flag.toLowerCase());
        skipFence = flags.includes("no-check") || flags.includes("nocheck");
        startLine = i + 2; // 1-based line number of the first code line
        buffer = [];
      }
      continue;
    }

    if (/^```\s*$/.test(line)) {
      if ((fenceLang === "ts" || fenceLang === "tsx") && !skipFence) {
        snippets.push({
          docRelPath: relPath,
          startLine,
          lang: fenceLang,
          code: `${buffer.join("\n")}\n`,
        });
      }
      inFence = false;
      fenceLang = "";
      skipFence = false;
      startLine = 0;
      buffer = [];
      continue;
    }

    buffer.push(line);
  }

  if (inFence) {
    throw new Error(`${relPath}:${startLine - 1}: unclosed fenced code block`);
  }

  return snippets;
}

const missingDist = REQUIRED_DIST_FILES.filter(
  (rel) => !existsSync(path.join(packagesDir, rel)),
);
if (missingDist.length > 0) {
  console.error(
    "Missing built declaration files required by check-doc-snippets.mjs:",
  );
  for (const rel of missingDist) {
    console.error(`  - packages/${rel}`);
  }
  console.error(
    "Build workspace packages first (locales, core, convert, docs, docs-react, docs-editor).",
  );
  process.exit(1);
}

const snippets = [];
for (const name of DOC_FILES) {
  const fullPath = path.join(docsDir, name);
  if (!existsSync(fullPath)) {
    console.error(`Missing doc file: ${path.relative(repoDir, fullPath)}`);
    process.exit(1);
  }
  snippets.push(...extractSnippets(fullPath));
}
for (const rel of PACKAGE_DOC_FILES) {
  snippets.push(...extractSnippets(path.join(packagesDir, rel)));
}

if (snippets.length === 0) {
  console.error(`No ts/tsx code blocks found in ${DOC_FILES.join(", ")}`);
  process.exit(1);
}

const tempRoot = mkdtempSync(path.join(tmpdir(), "f-office-doc-snippets-"));
const snippetByName = new Map();

try {
  writeFileSync(
    path.join(tempRoot, "ambient.d.ts"),
    'declare module "*.css";\n',
    "utf8",
  );

  const files = ["ambient.d.ts"];
  for (let idx = 0; idx < snippets.length; idx += 1) {
    const snippet = snippets[idx];
    const fileName = `snippet-${String(idx + 1).padStart(3, "0")}.${snippet.lang}`;
    writeFileSync(path.join(tempRoot, fileName), snippet.code, "utf8");
    snippetByName.set(fileName, snippet);
    files.push(fileName);
  }

  const reactTypesDir = path.join(
    packagesDir,
    "docs-react",
    "node_modules",
    "@types",
  );
  const convertTypesDir = path.join(
    packagesDir,
    "convert",
    "node_modules",
    "@types",
  );
  const typeRoots = [reactTypesDir, convertTypesDir].filter((dir) =>
    existsSync(dir),
  );

  const tsconfig = {
    compilerOptions: {
      target: "ES2022",
      module: "ESNext",
      moduleResolution: "bundler",
      lib: ["ES2023", "ESNext.Disposable", "DOM", "DOM.Iterable"],
      jsx: "react-jsx",
      strict: true,
      noEmit: true,
      skipLibCheck: true,
      verbatimModuleSyntax: false,
      types: ["node"],
      typeRoots,
      paths: {
        "@f-office/core": [path.join(packagesDir, "core/dist/index.d.ts")],
        "@f-office/core/*": [path.join(packagesDir, "core/dist/*.d.ts")],
        "@f-office/docs": [path.join(packagesDir, "docs/dist/index.d.ts")],
        "@f-office/docs/*": [path.join(packagesDir, "docs/dist/*.d.ts")],
        "@f-office/docs-react": [
          path.join(packagesDir, "docs-react/dist/index.d.ts"),
        ],
        "@f-office/docs-react/*": [
          path.join(packagesDir, "docs-react/dist/*.d.ts"),
        ],
        "@f-office/docs-editor": [
          path.join(packagesDir, "docs-editor/dist/index.d.ts"),
        ],
        "@f-office/docs-editor/wasm-glue": [
          path.join(packagesDir, "docs-editor/dist/wasm/f_office_editor.d.ts"),
        ],
        "@f-office/convert": [
          path.join(packagesDir, "convert/dist/index.d.ts"),
        ],
        "@f-office/convert/*": [path.join(packagesDir, "convert/dist/*.d.ts")],
        "@f-office/locales": [
          path.join(packagesDir, "locales/dist/index.d.ts"),
        ],
        "@f-office/locales/*": [
          path.join(packagesDir, "locales/dist/catalogs/*.d.ts"),
        ],
        react: [path.join(reactTypesDir, "react/index.d.ts")],
        "react/jsx-runtime": [
          path.join(reactTypesDir, "react/jsx-runtime.d.ts"),
        ],
        "react/jsx-dev-runtime": [
          path.join(reactTypesDir, "react/jsx-dev-runtime.d.ts"),
        ],
        "react-dom": [path.join(reactTypesDir, "react-dom/index.d.ts")],
        "react-dom/*": [path.join(reactTypesDir, "react-dom/*.d.ts")],
      },
    },
    files,
  };

  const tsconfigPath = path.join(tempRoot, "tsconfig.json");
  writeFileSync(tsconfigPath, `${JSON.stringify(tsconfig, null, 2)}\n`, "utf8");

  const tscBin = findTscBin();
  const result = spawnSync(
    tscBin,
    ["--noEmit", "--pretty", "false", "-p", tsconfigPath],
    {
      cwd: tempRoot,
      encoding: "utf8",
    },
  );

  if (result.error) {
    throw result.error;
  }

  if (result.status !== 0) {
    const rawOutput = `${result.stdout ?? ""}${result.stderr ?? ""}`.trim();
    const mapped = rawOutput
      .split(/\r?\n/)
      .map((line) => {
        const match = line.match(
          /^(?:.*[/\\])?(snippet-\d+\.tsx?)\((\d+),(\d+)\):(.*)$/,
        );
        if (!match) return line;
        const [, snippetName, rawLine, col, rest] = match;
        const meta = snippetByName.get(snippetName);
        if (!meta) return line;
        const docLine = meta.startLine + Number.parseInt(rawLine, 10) - 1;
        return `${meta.docRelPath}:${docLine}:${col}:${rest}`;
      })
      .join("\n");

    console.error("TypeScript doc-snippet check failed:\n");
    console.error(mapped);
    process.exit(result.status ?? 1);
  }

  const perFile = [
    ...DOC_FILES.map((name) => path.join(docsDir, name)),
    ...PACKAGE_DOC_FILES.map((rel) => path.join(packagesDir, rel)),
  ]
    .map((file) => {
      const rel = path.relative(repoDir, file);
      const count = snippets.filter((s) => s.docRelPath === rel).length;
      return `${rel} (${count})`;
    })
    .join(", ");
  console.log(
    `Verified ${snippets.length} TypeScript/TSX doc snippets: ${perFile} — 0 errors.`,
  );
} finally {
  rmSync(tempRoot, { recursive: true, force: true });
}
