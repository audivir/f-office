import assert from "node:assert/strict";
import test from "node:test";

import jaMessages from "@f-office/locales/ja";
import arMessages from "@f-office/locales/ar";
import {
  createDocsTranslator,
  DOCS_ENGLISH_MESSAGES,
  resolveLocaleDir,
} from "../dist/index.js";
import { commandLabel, shortcutRows } from "../dist/chrome.js";
import { foundText } from "../dist/viewer/toolbar.js";

test("createDocsTranslator defaults to English without extra catalogs", () => {
  const t = createDocsTranslator();
  assert.equal(t("common.zoom.fitWidth"), "Fit width");
  assert.equal(t("viewer.outline.title"), "Outline");
  assert.equal(t("common.matchOfTotal", { current: 2, total: 9 }), "2 of 9");
  assert.equal(resolveLocaleDir("en"), "ltr");
  assert.equal(resolveLocaleDir("ar"), "rtl");
  assert.equal(resolveLocaleDir("ar-EG"), "rtl");
});

test("createDocsTranslator applies localized overrides and falls back cleanly to English", () => {
  const tJa = createDocsTranslator("ja", jaMessages);
  assert.equal(tJa("common.zoom.fitWidth"), "幅に合わせる");
  assert.equal(tJa("viewer.outline.title"), "アウトライン");
  assert.equal(foundText("test", 0, null, tJa), "結果なし");
  assert.equal(foundText("test", 5, 1, tJa), "2 / 5");
  assert.equal(commandLabel("open", tJa), "開く…");

  const rows = shortcutRows(false, tJa);
  assert.ok(rows.some(([, label]) => label === "開く…"));
  assert.ok(rows.some(([, label]) => label === "リンクを開く"));

  const tPartial = createDocsTranslator("ar", { "viewer.outline.title": arMessages["viewer.outline.title"] });
  assert.equal(tPartial("viewer.outline.title"), "المخطط التفصيلي");
  assert.equal(tPartial("common.zoom.fitWidth"), DOCS_ENGLISH_MESSAGES["common.zoom.fitWidth"]);
});
