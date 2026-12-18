#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const scriptsDir = path.dirname(fileURLToPath(import.meta.url));
const pkgDir = path.resolve(scriptsDir, "..");
const repoDir = path.resolve(pkgDir, "..", "..");
const localesDir = path.join(repoDir, "locales");
const distDir = path.join(pkgDir, "dist");
const catalogsDir = path.join(distDir, "catalogs");

if (!existsSync(path.join(localesDir, "en.json"))) {
  throw new Error(`Missing master locale catalog at ${path.join(localesDir, "en.json")}`);
}

rmSync(distDir, { recursive: true, force: true });

for (const name of ["LICENSE", "NOTICE"]) {
  const src = path.join(repoDir, name);
  if (existsSync(src)) {
    copyFileSync(src, path.join(pkgDir, name));
  }
}

const tscCandidates = [
  path.join(pkgDir, "node_modules", ".bin", "tsc"),
  path.join(repoDir, "packages", "docs", "node_modules", ".bin", "tsc"),
  path.join(repoDir, "packages", "core", "node_modules", ".bin", "tsc"),
  path.join(repoDir, "packages", "docs-react", "node_modules", ".bin", "tsc"),
];
const tscBin = tscCandidates.find((p) => existsSync(p)) ?? "tsc";

console.log("Compiling @f-office/locales TypeScript...");
execFileSync(tscBin, ["-p", path.join(pkgDir, "tsconfig.json")], {
  cwd: pkgDir,
  stdio: "inherit",
});

// Load compiled ICU parser to validate every catalog in ../../locales/*.json.
const { parseMessage, messageArguments } = await import(
  pathToFileURL(path.join(distDir, "icu.js")).href
);

function loadCatalog(filePath) {
  const raw = JSON.parse(readFileSync(filePath, "utf8"));
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    throw new Error(`${filePath}: expected a JSON object`);
  }
  const entries = Object.entries(raw);
  for (const [k, v] of entries) {
    if (typeof v !== "string") {
      throw new Error(`${filePath}: value for "${k}" must be a string`);
    }
  }
  return raw;
}

const master = loadCatalog(path.join(localesDir, "en.json"));
const masterKeys = Object.keys(master).sort();
const masterArgs = new Map();
for (const key of masterKeys) {
  const nodes = parseMessage(master[key]);
  masterArgs.set(key, new Set(messageArguments(nodes)));
}

// Overwrite dist/keys.d.ts with the exact generated literal union from locales/en.json.
const keyUnion = masterKeys.map((k) => `  | ${JSON.stringify(k)}`).join("\n");
writeFileSync(
  path.join(distDir, "keys.d.ts"),
  `/** Generated from ../../locales/en.json — do not edit by hand. */\nexport type MessageKey =\n${keyUnion};\n\nexport type Messages = Readonly<Record<MessageKey, string>>;\n\nexport type PartialMessages = Partial<Messages>;\n`,
  "utf8",
);

mkdirSync(catalogsDir, { recursive: true });

const localeFiles = readdirSync(localesDir)
  .filter((name) => name.endsWith(".json"))
  .sort();

for (const file of localeFiles) {
  const code = file.slice(0, -".json".length);
  const fullPath = path.join(localesDir, file);
  const catalog = loadCatalog(fullPath);

  const errors = [];
  for (const [key, value] of Object.entries(catalog)) {
    if (!masterArgs.has(key)) {
      errors.push(`stale key "${key}" not present in locales/en.json`);
      continue;
    }
    let nodes;
    try {
      nodes = parseMessage(value);
    } catch (err) {
      errors.push(`invalid ICU syntax in "${key}": ${err.message}`);
      continue;
    }
    const args = new Set(messageArguments(nodes));
    const expected = masterArgs.get(key);
    const extraArgs = [...args].filter((a) => !expected.has(a));
    const missingArgs = [...expected].filter((a) => !args.has(a));
    if (extraArgs.length > 0 || missingArgs.length > 0) {
      errors.push(
        `placeholder mismatch in "${key}": expected [${[...expected].sort().join(", ")}], got [${[...args].sort().join(", ")}]`,
      );
    }
  }
  if (errors.length > 0) {
    throw new Error(`Invalid locale catalog ${file}:\n  - ${errors.join("\n  - ")}`);
  }

  const ordered = Object.fromEntries(
    Object.keys(catalog)
      .sort()
      .map((k) => [k, catalog[k]]),
  );
  const isComplete = Object.keys(ordered).length === masterKeys.length;
  const typeName = isComplete ? "Messages" : "PartialMessages";

  writeFileSync(
    path.join(catalogsDir, `${code}.js`),
    `export const messages = Object.freeze(${JSON.stringify(ordered, null, 2)});\nexport default messages;\n`,
    "utf8",
  );
  writeFileSync(
    path.join(catalogsDir, `${code}.d.ts`),
    `import type { ${typeName} } from "../keys.js";\nexport declare const messages: ${typeName};\nexport default messages;\n`,
    "utf8",
  );
}

console.log(
  `Built @f-office/locales (${masterKeys.length} keys, ${localeFiles.length} catalogs: ${localeFiles.map((f) => f.slice(0, -5)).join(", ")}).`,
);
