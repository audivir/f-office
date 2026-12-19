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
  assert.equal(isAvailableLocale("de"), true);
  assert.equal(isAvailableLocale("xx"), false);
  assert.deepEqual([...AVAILABLE_LOCALES], [...LOCALE_CODES]);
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

test("Wave 2 catalogs format CLDR plurals cleanly across ru, pl, tr, de, fr, ko, and zh-Hant", async () => {
  const { default: en } = await import("../dist/catalogs/en.js");
  const { default: ru } = await import("../dist/catalogs/ru.js");
  const { default: pl } = await import("../dist/catalogs/pl.js");
  const { default: tr } = await import("../dist/catalogs/tr.js");
  const { default: de } = await import("../dist/catalogs/de.js");
  const { default: fr } = await import("../dist/catalogs/fr.js");
  const { default: ko } = await import("../dist/catalogs/ko.js");
  const { default: zhHant } = await import("../dist/catalogs/zh-Hant.js");

  const tRu = createTranslator("ru", ru, en);
  assert.equal(tRu("common.file"), "Файл");
  assert.notEqual(
    tRu("editor.pill.words", { count: 1 }),
    tRu("editor.pill.words", { count: 2 }),
  );
  assert.notEqual(
    tRu("editor.pill.words", { count: 2 }),
    tRu("editor.pill.words", { count: 5 }),
  );
  assert.equal(
    tRu("editor.pill.words", { count: 21 }).replace("21", "1"),
    tRu("editor.pill.words", { count: 1 }),
  );

  const tPl = createTranslator("pl", pl, en);
  assert.equal(tPl("common.file"), "Plik");
  assert.notEqual(
    tPl("editor.pill.words", { count: 1 }),
    tPl("editor.pill.words", { count: 2 }),
  );
  assert.notEqual(
    tPl("editor.pill.words", { count: 2 }),
    tPl("editor.pill.words", { count: 5 }),
  );

  const tTr = createTranslator("tr", tr, en);
  assert.equal(tTr("common.file"), "Dosya");
  assert.match(tTr("editor.pill.words", { count: 1 }), /1/);
  assert.match(tTr("editor.pill.words", { count: 5 }), /5/);

  const tDe = createTranslator("de", de, en);
  assert.equal(tDe("common.file"), "Datei");
  assert.notEqual(
    tDe("editor.pill.words", { count: 1 }),
    tDe("editor.pill.words", { count: 2 }),
  );

  const tFr = createTranslator("fr", fr, en);
  assert.equal(tFr("common.file"), "Fichier");
  assert.notEqual(
    tFr("editor.pill.words", { count: 1 }),
    tFr("editor.pill.words", { count: 2 }),
  );

  const tKo = createTranslator("ko", ko, en);
  assert.equal(tKo("common.file"), "파일");

  const tZhHant = createTranslator("zh-Hant", zhHant, en);
  assert.equal(tZhHant("common.file"), "檔案");

  // Verify every shipped catalog's package.json subpath export exists and formats all plural counts.
  const pkg = JSON.parse(
    readFileSync(path.join(testsDir, "..", "package.json"), "utf8"),
  );
  for (const code of AVAILABLE_LOCALES) {
    assert.ok(pkg.exports[`./${code}`], `package.json exports["./${code}"]`);
    const { default: catalog } = await import(`../dist/catalogs/${code}.js`);
    const t = createTranslator(code, catalog, en);
    for (const count of [0, 1, 2, 3, 5, 11, 21, 102]) {
      const words = t("editor.pill.words", { count });
      assert.ok(words.length > 0 && !/[{}]/.test(words), `${code} words(${count})`);
      const cols = t("editor.columns.count", { count });
      assert.ok(cols.length > 0 && !/[{}]/.test(cols), `${code} columns(${count})`);
      const counts = t("viewer.review.counts", { revisions: count, comments: count });
      assert.ok(counts.length > 0 && !/[{}]/.test(counts), `${code} review.counts(${count})`);
    }
  }
});
