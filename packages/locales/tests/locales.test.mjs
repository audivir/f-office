import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import {
  AVAILABLE_LOCALES,
  createTranslator,
  formatMessage,
  isAvailableLocale,
  isLocaleCode,
  LOCALE_CODES,
  localeDirection,
  localeOf,
  LOCALES,
  matchLanguage,
  messageArguments,
  parseMessage,
  preferredLocale,
} from "../dist/index.js";

const testsDir = path.dirname(fileURLToPath(import.meta.url));
const repoDir = path.resolve(testsDir, "..", "..", "..");
const localesDir = path.join(repoDir, "locales");

test("locale metadata covers all 18 BCP-47 locales cleanly", () => {
  assert.equal(LOCALE_CODES.length, 18);
  assert.equal(LOCALES.length, 18);
  assert.deepEqual(
    LOCALES.map((l) => l.code),
    [...LOCALE_CODES],
  );
  assert.equal(localeOf("en").prefix, "");
  assert.equal(localeOf("en").dir, "ltr");
  assert.equal(localeOf("ar").dir, "rtl");
  assert.equal(localeOf("ja").uiFont, "jp");
  assert.equal(localeOf("zh-Hans").uiFont, "sc");
  assert.equal(localeOf("zh-Hant").uiFont, "tc");
  assert.equal(isLocaleCode("ja"), true);
  assert.equal(isLocaleCode("xx"), false);
  assert.equal(isAvailableLocale("zh-Hans"), true);
  assert.equal(isAvailableLocale("de"), false);
});

test("matchLanguage and preferredLocale resolve browser tags accurately", () => {
  assert.equal(matchLanguage("en-US"), "en");
  assert.equal(matchLanguage("zh-CN"), "zh-Hans");
  assert.equal(matchLanguage("zh-SG"), "zh-Hans");
  assert.equal(matchLanguage("zh-TW"), "zh-Hant");
  assert.equal(matchLanguage("zh-HK"), "zh-Hant");
  assert.equal(matchLanguage("zh-Hant-TW"), "zh-Hant");
  assert.equal(matchLanguage("ja-JP"), "ja");
  assert.equal(matchLanguage("ar-SA"), "ar");
  assert.equal(matchLanguage("pt-BR"), "pt");
  assert.equal(matchLanguage("in-ID"), "id");
  assert.equal(matchLanguage("tlh"), null);
  assert.equal(preferredLocale(["tlh", "ja-JP", "en-US"]), "ja");
  assert.equal(preferredLocale(["tlh"]), null);
  assert.equal(localeDirection("ar"), "rtl");
  assert.equal(localeDirection("ar-EG"), "rtl");
  assert.equal(localeDirection("ja"), "ltr");
  assert.equal(localeDirection(undefined), "ltr");
});

test("ICU MessageFormat parses and formats args, numbers, plurals, selects, and quotes", () => {
  assert.equal(
    formatMessage("Page {current, number} of {total, number}", { current: 2, total: 1000 }, "en"),
    "Page 2 of 1,000",
  );
  assert.equal(
    formatMessage("{count, plural, =0 {None} one {# item} other {# items}}", { count: 0 }, "en"),
    "None",
  );
  assert.equal(
    formatMessage("{count, plural, =0 {None} one {# item} other {# items}}", { count: 1 }, "en"),
    "1 item",
  );
  assert.equal(
    formatMessage("{count, plural, =0 {None} one {# item} other {# items}}", { count: 5 }, "en"),
    "5 items",
  );
  assert.equal(
    formatMessage("{role, select, admin {Admin} other {User}}", { role: "admin" }, "en"),
    "Admin",
  );
  assert.equal(
    formatMessage("L'éditeur utilise '{name}' et ''guillemets''.", { name: "F-Office" }, "fr"),
    "L'éditeur utilise {name} et 'guillemets'.",
  );
  assert.throws(() => parseMessage("Unclosed {name"), SyntaxError);
  assert.throws(() => parseMessage("{n, plural, one {1}}"), SyntaxError);
  assert.throws(() => parseMessage("Stray } brace"), SyntaxError);
});

test("all root locales/*.json catalogs match en.json keys, placeholders, and lazy subpaths", async () => {
  const files = readdirSync(localesDir)
    .filter((f) => f.endsWith(".json"))
    .sort();
  assert.deepEqual(
    files.map((f) => f.slice(0, -5)).sort(),
    [...AVAILABLE_LOCALES].sort(),
  );

  const en = JSON.parse(readFileSync(path.join(localesDir, "en.json"), "utf8"));
  const enKeys = Object.keys(en).sort();
  const enArgs = new Map(
    enKeys.map((k) => [k, [...new Set(messageArguments(parseMessage(en[k])))].sort()]),
  );

  for (const code of AVAILABLE_LOCALES) {
    const raw = JSON.parse(readFileSync(path.join(localesDir, `${code}.json`), "utf8"));
    const mod = await import(`../dist/catalogs/${code}.js`);
    assert.deepEqual(mod.default, raw);
    assert.deepEqual(mod.messages, raw);

    const keys = Object.keys(raw).sort();
    assert.deepEqual(keys, enKeys, `${code}.json key parity with en.json`);

    for (const key of keys) {
      const nodes = parseMessage(raw[key]);
      const args = [...new Set(messageArguments(nodes))].sort();
      assert.deepEqual(args, enArgs.get(key), `${code}.json placeholder parity for ${key}`);
    }
  }
});

test("createTranslator supports fallback catalog and Arabic CLDR plurals", async () => {
  const { default: en } = await import("../dist/catalogs/en.js");
  const { default: ar } = await import("../dist/catalogs/ar.js");
  const { default: ja } = await import("../dist/catalogs/ja.js");
  const { default: zh } = await import("../dist/catalogs/zh-Hans.js");

  const tAr = createTranslator("ar", ar, en);
  assert.equal(tAr("common.file"), "ملف");
  assert.match(tAr("editor.columns.count", { count: 1 }), /عمود/);
  assert.match(tAr("editor.columns.count", { count: 2 }), /عمودان/);
  assert.match(tAr("editor.columns.count", { count: 3 }), /أعمدة/);

  const tJa = createTranslator("ja", ja, en);
  assert.equal(tJa("common.zoom.fitWidth"), "幅に合わせる");
  assert.equal(tJa("common.pageOfTotal", { current: 2, total: 10 }), "2 / 10 ページ");

  const tZh = createTranslator("zh-Hans", zh, en);
  assert.equal(tZh("common.zoom.fitPage"), "适合页面");
  assert.equal(tZh("common.pageOfTotal", { current: 1, total: 5 }), "第 1 页，共 5 页");

  const tPartial = createTranslator("ja", { "common.file": "ファイル" }, en);
  assert.equal(tPartial("common.file"), "ファイル");
  assert.equal(tPartial("common.edit"), "Edit");
});
