// @vitest-environment node
import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const testsDir = path.dirname(fileURLToPath(import.meta.url));
const pkgDir = path.resolve(testsDir, "..");

describe("UI font stack tokens", () => {
  it("leads --font-sans with Arimo CF, keeps fallbacks and --f-office-font-sans override, and preserves monospace", () => {
    const tokens = readFileSync(path.join(pkgDir, "src", "tokens.css"), "utf8");
    expect(tokens).toMatch(
      /--font-sans:\s*var\(\s*--f-office-font-sans,\s*"Arimo CF",\s*system-ui,\s*-apple-system,\s*"Segoe UI",\s*sans-serif\s*\);/,
    );
    expect(tokens).toContain("font-family: var(--font-sans);");
    expect(tokens).toContain(
      "font-family: ui-monospace, SFMono-Regular, Menlo, monospace;",
    );

    const textLayer = readFileSync(
      path.join(pkgDir, "src", "text-layer.ts"),
      "utf8",
    );
    expect(textLayer).toContain(
      "const FONT_FAMILY = 'system-ui, -apple-system, \"Segoe UI\", sans-serif';",
    );

    const builtCssPath = path.join(pkgDir, "dist", "styles.css");
    if (existsSync(builtCssPath)) {
      const builtCss = readFileSync(builtCssPath, "utf8");
      expect(builtCss).toContain(
        '--font-sans:var(--f-office-font-sans,"Arimo CF", system-ui, -apple-system, "Segoe UI", sans-serif)',
      );
      expect(builtCss).toContain(
        "font-family:ui-monospace,SFMono-Regular,Menlo,monospace",
      );
    }
  });
});
