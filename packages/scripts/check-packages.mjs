#!/usr/bin/env node
/**
 * The check of the @f-office npm packages: install the workspace, then build, test and lint each
 * package after the packages that it depends on, and end with the Vite consumer smoke test
 * (vite-smoke.mjs), which packs the packages and holds the size limits of their WebAssembly.
 * CI and the release workflow run this one script, so
 * that a package which would fail on release day fails on its pull request.
 *
 * publint runs from the exact version that @f-office/docs-editor's dev dependencies pin.
 */
import { spawnSync } from "node:child_process";
import path from "node:path";
import { fileURLToPath } from "node:url";

const packagesDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const repoDir = path.dirname(packagesDir);

/** publint on one package folder, at the version that @f-office/docs-editor pins. */
function publint(name) {
  return ["pnpm", ["--dir", "packages/docs-editor", "exec", "publint", path.join(packagesDir, name)]];
}

const steps = [
  ["pnpm", ["--dir", "packages", "install"]],
  ["pnpm", ["--dir", "packages/locales", "check"]],
  publint("locales"),
  ["node", ["packages/core/scripts/build.mjs"]],
  ["node", ["packages/core/scripts/smoke.mjs"]],
  publint("core"),
  ["pnpm", ["--dir", "packages/docs-editor", "build"]],
  ["pnpm", ["--dir", "packages/docs-editor", "typecheck"]],
  ["pnpm", ["--dir", "packages/docs-editor", "test"]],
  publint("docs-editor"),
  ["pnpm", ["--dir", "packages/convert", "check"]],
  publint("convert"),
  ["node", ["packages/docs/scripts/build.mjs"]],
  ["node", ["packages/docs/scripts/smoke.mjs"]],
  publint("docs"),
  ["pnpm", ["--dir", "packages/docs-react", "check"]],
  publint("docs-react"),
  ["node", ["packages/scripts/vite-smoke.mjs"]],
];

for (const [command, args] of steps) {
  console.log(`\n$ ${command} ${args.join(" ")}`);
  const result = spawnSync(command, args, { cwd: repoDir, stdio: "inherit" });
  if (result.error) {
    console.error(`check-packages: could not run ${command}: ${result.error.message}`);
    process.exit(1);
  }
  if (result.status !== 0) {
    console.error(`check-packages: \`${command} ${args.join(" ")}\` failed`);
    process.exit(result.status ?? 1);
  }
}
console.log("\ncheck-packages: every @f-office package built, passed its checks and its smoke tests.");
