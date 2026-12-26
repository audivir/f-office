#!/usr/bin/env node
// The smoke test of @f-office/docs-editor's build: the module and its record, the real module in
// Node (a new document and the fonts that it asks for), the host's start and callbacks against a
// stand-in glue that records the calls, the font sources against a stand-in font server, the
// browser check, and publint on the package. It needs the build (node scripts/build.mjs) and no
// network.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { publint } from "publint";
import { formatMessage } from "publint/utils";

const scriptsDir = path.dirname(fileURLToPath(import.meta.url));
const pkgDir = path.resolve(scriptsDir, "..");
const distDir = path.join(pkgDir, "dist");
const wasmDir = path.join(distDir, "wasm");
const pkg = JSON.parse(readFileSync(path.join(pkgDir, "package.json"), "utf8"));

/** The largest WebAssembly file that the package ships: the hosts that serve static files, such
 * as Workers Static Assets, serve none above 25 MiB. */
const WASM_BUDGET_BYTES = 25 * 1024 * 1024;

const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");
const tick = () => new Promise((resolve) => setImmediate(resolve));
async function settle() {
  for (let i = 0; i < 10; i += 1) await tick();
}

let checks = 0;
async function check(name, body) {
  await body();
  checks += 1;
  console.log(`ok ${checks} ${name}`);
}

// --- The module and its record --------------------------------------------------------------

const wasmPath = path.join(wasmDir, "f_office_editor_bg.wasm");
const gluePath = path.join(wasmDir, "f_office_editor.js");
const wasmBytes = readFileSync(wasmPath);

await check("the WebAssembly file is optimized and within its budget", () => {
  assert.ok(wasmBytes.length > 1024 * 1024, "the module is too small to be the editor");
  assert.ok(
    statSync(wasmPath).size <= WASM_BUDGET_BYTES,
    `the module holds ${wasmBytes.length} bytes, more than ${WASM_BUDGET_BYTES}`,
  );
  const compiled = new WebAssembly.Module(wasmBytes);
  assert.equal(WebAssembly.Module.customSections(compiled, "producers").length, 0);
});

await check("build.json records the pinned build and the files' SHA-256", () => {
  const record = JSON.parse(readFileSync(path.join(wasmDir, "build.json"), "utf8"));
  assert.equal(record.package, "f-office-editor");
  assert.equal(record.optimized, true);
  assert.equal(record.preview, false);
  assert.equal(record.profile, "wasm-release");
  assert.equal(record.wasm_bindgen, "0.2.130");
  assert.equal(record.wasm_opt, "version_133");
  assert.match(record.rustflags, /\+simd128/);
  assert.match(record.commit, /^[0-9a-f]{40}$/);
  assert.deepEqual(Object.keys(record.files).sort(), [
    "f_office_editor.js",
    "f_office_editor_bg.wasm",
  ]);
  for (const [file, digest] of Object.entries(record.files)) {
    const bytes = readFileSync(path.join(wasmDir, file));
    assert.equal(bytes.length, digest.bytes, `${file} bytes`);
    assert.equal(sha256(bytes), digest.sha256, `${file} SHA-256`);
  }
});

await check("the exports name files that the build wrote", () => {
  for (const [subpath, target] of Object.entries(pkg.exports)) {
    const files = typeof target === "string" ? [target] : Object.values(target);
    for (const file of files) {
      assert.ok(statSync(path.join(pkgDir, file)).isFile(), `${subpath} names ${file}`);
    }
  }
});

// --- The real module in Node ----------------------------------------------------------------

const editorModule = await import(pathToFileURL(path.join(distDir, "editor.js")).href);

await check("the real glue has every function that the host calls", async () => {
  const glue = await import(pathToFileURL(gluePath).href);
  assert.ok(editorModule.isEditorGlue(glue), "the glue lacks a function of GLUE_FUNCTIONS");
  await glue.default({ module_or_path: wasmBytes });
  const blank = glue.new_document_docx();
  assert.ok(blank instanceof Uint8Array && blank.length > 1000, "a new document is a file");
  assert.deepEqual([...blank.subarray(0, 4)], [0x50, 0x4b, 0x03, 0x04], "a DOCX file is a ZIP");
  const needs = glue.document_font_needs(blank);
  assert.ok(Array.isArray(needs) && needs.length > 0, "a new document asks for fonts");
  assert.ok(needs.every((name) => typeof name === "string" && name.length > 0));
  assert.throws(() => glue.document_font_needs(new Uint8Array([1, 2, 3])));
});

// --- The public entry -----------------------------------------------------------------------

const entry = await import(pathToFileURL(path.join(distDir, "index.js")).href);

await check("the entry exports the host and its constants", () => {
  assert.equal(typeof entry.createDocsEditor, "function");
  assert.equal(typeof entry.canRunDocsEditor, "function");
  assert.equal(entry.DEFAULT_UI_FONT, "Arimo CF");
  assert.deepEqual(entry.START_FAMILIES, ["Times New Roman", "Calibri", "Arial", "Aptos"]);
  const source = readFileSync(path.join(distDir, "editor.js"), "utf8");
  assert.match(source, /new URL\("\.\/wasm\/f_office_editor\.js", import\.meta\.url\)/);
  assert.match(source, /new URL\("\.\/wasm\/f_office_editor_bg\.wasm", import\.meta\.url\)/);
  assert.match(source, /\/\* @vite-ignore \*\/ \/\* webpackIgnore: true \*\//);
});

await check("canRunDocsEditor needs SIMD and WebGPU or WebGL 2", async () => {
  const support = await import(pathToFileURL(path.join(distDir, "support.js")).href);
  assert.equal(support.hasWasmSimd(), true, "Node's WebAssembly has SIMD");
  assert.equal(entry.canRunDocsEditor(), false, "Node has no canvas");
  globalThis.document = {
    createElement: () => ({ getContext: (kind) => (kind === "webgl2" ? {} : null) }),
  };
  try {
    assert.equal(entry.canRunDocsEditor(), true);
    globalThis.document = { createElement: () => ({ getContext: () => null }) };
    assert.equal(entry.canRunDocsEditor(), false);
  } finally {
    delete globalThis.document;
  }
});

// --- The font sources -----------------------------------------------------------------------

const fonts = await import(pathToFileURL(path.join(distDir, "fonts.js")).href);

/** A stand-in font server: a catalog of three families and their files, and the requests. */
function fontServer({ corrupt = new Set(), down = new Set() } = {}) {
  const file = (name) => new TextEncoder().encode(`font ${name}`);
  const families = [
    ["arimo-cf", "Arimo CF", "Arial", ["ArimoCF-Regular.ttf", "ArimoCF-Bold.ttf"]],
    ["tinos-cf", "Tinos CF", "Times New Roman", ["TinosCF-Regular.ttf"]],
    ["gelasio-cf", "Gelasio CF", "Georgia", ["GelasioCF-Regular.ttf"]],
  ];
  const catalog = {
    families: families.map(([slug, familyName, compatible, files]) => ({
      slug,
      familyName,
      compatibleWith: [{ familyName: compatible }],
      standsInFor: [],
      files: files.map((filename) => ({ filename, sha256: sha256(file(filename)), weight: 400 })),
    })),
  };
  const requests = [];
  const fetch = async (url) => {
    const address = String(url);
    requests.push(address);
    if (address.endsWith("/catalog.json")) {
      return new Response(JSON.stringify(catalog), { status: 200 });
    }
    const name = decodeURIComponent(address.slice(address.lastIndexOf("/") + 1));
    if (down.has(name)) return new Response("", { status: 503 });
    return new Response(corrupt.has(name) ? file(`${name}!`) : file(name), { status: 200 });
  };
  return { fetch, requests };
}

await check("the Compatifont source gives each family once, by Word's names", async () => {
  const server = fontServer();
  const source = fonts.compatifontSource({ baseUrl: "https://fonts.test/v1", fetch: server.fetch });
  const families = fonts.startFamilies("Arimo CF", ["Georgia", "arial", "Wingdings"]);
  assert.deepEqual(families, [
    "Arimo CF",
    "Times New Roman",
    "Calibri",
    "Arial",
    "Aptos",
    "Georgia",
    "Wingdings",
  ]);
  const files = await source.files(families);
  assert.equal(files.length, 4, "Arimo CF (2 faces), Tinos CF and Gelasio CF");
  assert.deepEqual(
    server.requests.filter((url) => url.endsWith(".ttf")).sort(),
    [
      "https://fonts.test/v1/arimo-cf/files/ArimoCF-Bold.ttf",
      "https://fonts.test/v1/arimo-cf/files/ArimoCF-Regular.ttf",
      "https://fonts.test/v1/gelasio-cf/files/GelasioCF-Regular.ttf",
      "https://fonts.test/v1/tinos-cf/files/TinosCF-Regular.ttf",
    ],
  );
  assert.deepEqual(await source.files(["Georgia", "Arial"]), [], "each family once");
  assert.equal(server.requests.filter((url) => url.endsWith("/catalog.json")).length, 1);
});

await check("the Compatifont source checks SHA-256 and asks again after a failure", async () => {
  const corrupt = new Set(["GelasioCF-Regular.ttf"]);
  const server = fontServer({ corrupt });
  const source = fonts.compatifontSource({ baseUrl: "https://fonts.test/v1", fetch: server.fetch });
  await assert.rejects(source.files(["Georgia"]), /SHA-256 mismatch/);
  corrupt.clear();
  assert.equal((await source.files(["Georgia"])).length, 1, "the family is asked for again");
});

await check("the page's fetcher gets each name once", async () => {
  const asked = [];
  const source = fonts.fetcherSource(async (name) => {
    asked.push(name);
    if (name === "Lora") return null;
    return name === "Arial" ? [new Uint8Array([1]), new Uint8Array([2])] : new Uint8Array([3]);
  });
  assert.equal((await source.files(["Arial", " arial ", "Lora", "Calibri"])).length, 3);
  assert.deepEqual(await source.files(["ARIAL", "Lora"]), []);
  assert.deepEqual(asked, ["Arial", "Lora", "Calibri"]);
});

await check("the font options take one source", () => {
  const fetcher = async () => null;
  assert.equal(fonts.fontSourceOf({ fonts: "none" }), fonts.NO_FONTS);
  assert.throws(() => fonts.fontSourceOf({ fontCdnUrl: "/fonts", fontFetcher: fetcher }), TypeError);
  assert.throws(() => fonts.fontSourceOf({ fonts: "none", fontCdnUrl: "/fonts" }), TypeError);
  assert.throws(() => fonts.fontSourceOf({ fonts: "none", fontFetcher: fetcher }), TypeError);
  assert.throws(() => fonts.fontSourceOf({ fonts: "some" }), TypeError);
});

// --- The host's messages --------------------------------------------------------------------

const host = await import(pathToFileURL(path.join(distDir, "host.js")).href);

await check("the editor's messages read as the package's types", () => {
  const bytes = new Uint8Array([1, 2]);
  assert.deepEqual(host.actionOf({ type: "exportPdf", fileName: "a.pdf", bytes }), {
    type: "exportPdf",
    fileName: "a.pdf",
    bytes,
  });
  assert.equal(host.actionOf({ type: "print", fileName: "a.pdf" }), null, "a file needs bytes");
  assert.deepEqual(host.actionOf({ type: "renameDocument", title: "T" }), {
    type: "renameDocument",
    title: "T",
  });
  assert.deepEqual(host.actionOf({ type: "openUrl", url: "https://x.test/" }), {
    type: "openUrl",
    url: "https://x.test/",
  });
  assert.deepEqual(host.actionOf({ type: "share" }), { type: "share" });
  assert.deepEqual(host.actionOf({ type: "custom", id: "sign" }), { type: "custom", id: "sign" });
  assert.deepEqual(host.actionOf({ type: "rename" }), { type: "rename" });
  assert.equal(host.actionOf({ type: "launch" }), null);
  assert.equal(host.actionOf(null), null);
  assert.deepEqual(host.savedFileOf({ fileName: "a.docx", bytes, revision: 3 }), {
    fileName: "a.docx",
    bytes,
    revision: 3,
  });
  // Bytes in a shared buffer reach the page as a copy in an ArrayBuffer, which fetch and Blob
  // take.
  const shared = new Uint8Array(new SharedArrayBuffer(2));
  shared.set([0x50, 0x4b]);
  const copied = host.savedFileOf({ fileName: "a.docx", bytes: shared }).bytes;
  assert.ok(copied.buffer instanceof ArrayBuffer);
  assert.deepEqual([...copied], [0x50, 0x4b]);
  assert.equal(host.savedFileOf({ fileName: "a.docx", bytes }).bytes, bytes, "no copy otherwise");
  assert.equal(host.unitOf({ unit: "cm" }), "cm");
  assert.equal(host.unitOf({ unit: "pt" }), null);
  assert.deepEqual(host.errorOf({ action: "exportPdf", message: "m" }), {
    action: "exportPdf",
    message: "m",
  });
  assert.deepEqual(host.familiesOf(["Georgia", " ", 3, "Georgia ", "Lora"]), ["Georgia", "Lora"]);
  assert.deepEqual(host.pageStateOf({ page: 0, pageCount: 2 }), { pageIndex: 0, pageCount: 2 });
  assert.throws(() => host.pageStateOf({ page: "1" }));
  const format = host.formatOf({ bold: true, italic: null, fontSize: 11, fontFamily: "Aptos" });
  assert.equal(format.bold, true);
  assert.equal(format.italic, null);
  assert.equal(format.fontSize, 11);
  assert.equal(format.fontFamily, "Aptos");
  assert.equal(format.link, null);
  assert.deepEqual(
    host.chromeFields({
      header: false,
      hide: ["print"],
      customItems: [{ id: "x", menu: "help", label: "X" }],
    }),
    { header: false, hide: ["print"], customItems: [{ id: "x", menu: "help", label: "X" }] },
  );
  assert.deepEqual(host.stateFields({ title: "T", sync: "saving", agents: 2 }), {
    title: "T",
    sync: "saving",
    agents: 2,
  });
  assert.deepEqual(host.stateFields({ author: "Ada", role: "commenter" }), {
    author: "Ada",
    role: "commenter",
  });
  assert.equal(host.mimeTypeOf("Report.PDF"), "application/pdf");
});

// --- The host against a stand-in glue -------------------------------------------------------

const work = mkdtempSync(path.join(tmpdir(), "f-office-docs-editor-smoke-"));
try {
  // The stand-in glue records each call, and keeps the host object of the start. Like the
  // editor, it refuses a start while another runs.
  const fakeGlue = path.join(work, "glue.mjs");
  writeFileSync(
    fakeGlue,
    `export const calls = [];
export const state = { host: null, starting: false };
export default async function init(input) { calls.push(["init", input]); }
export async function start_editor(urls, host, docx) {
  if (state.starting) throw "start_editor is already in progress";
  state.starting = true;
  try {
    calls.push(["start_editor", urls, docx === undefined ? null : docx.length, host.title ?? null]);
    state.host = host;
    await new Promise((resolve) => setTimeout(resolve, 5));
    if (host.title === "refuse") throw "the host names no uiFont for the editor's controls";
  } finally {
    state.starting = false;
  }
}
export function set_host_state(fields) { calls.push(["set_host_state", fields]); }
export async function document_docx() { return new Uint8Array([0x50, 0x4b, 3, 4]); }
export function document_font_needs(docx) { return ["Georgia", "Georgia", " "]; }
export async function add_fonts(files) { calls.push(["add_fonts", files.length]); return files.length; }
export async function load_document(docx) { calls.push(["load_document", docx.length]); }
export async function run_command(id) {
  if (id === "nope") throw "no command of the editor has the id nope";
  calls.push(["run_command", id]);
}
export async function page_state() { return { page: 2, pageCount: 5 }; }
export async function go_to_page(page) { calls.push(["go_to_page", page]); }
export async function insert_image(bytes, name) { calls.push(["insert_image", bytes.length, name]); }
export async function focus_editor() { calls.push(["focus_editor"]); }
export async function set_locale(locale, messages) { calls.push(["set_locale", locale, messages]); }
export async function set_remote_presences(list) { calls.push(["set_remote_presences", list]); }
export async function local_presence() { return { selection: { anchor: 3, focus: 7 }, viewTop: 0 }; }
export async function jump_to_collaborator(actor) { calls.push(["jump_to_collaborator", actor]); return actor === "a"; }
export async function set_following_collaborator(actor) { calls.push(["set_following_collaborator", actor]); return true; }
export async function collab_state_vector() { return new Uint8Array(state.joined ? [1, 2] : [0]); }
export async function collab_join(update) { calls.push(["collab_join", update.length]); state.joined = true; }
export async function collab_apply_update(update) {
  if (!state.joined) throw "the document is in no live room";
  calls.push(["collab_apply_update", update.length]);
}
export async function collab_leave() { calls.push(["collab_leave"]); state.joined = false; }
export async function collab_take_update() { return state.joined ? new Uint8Array([9, 9, 9]) : undefined; }
export function destroy_editor() { calls.push(["destroy_editor"]); }
`,
  );
  const glueUrl = pathToFileURL(fakeGlue);
  const wasmUrl = pathToFileURL(path.join(work, "editor.wasm"));
  const fake = await import(glueUrl.href);
  const asked = [];
  const fontFetcher = async (name) => {
    asked.push(name);
    if (name === "Broken") throw new Error("offline");
    return name === "Arimo CF" || name === "Georgia" || name === "Courier New"
      ? new Uint8Array([7])
      : null;
  };
  const seen = { actions: [], changes: [], needed: [], errors: [], formats: [] };
  const options = {
    glueUrl,
    wasmUrl,
    fontFetcher,
    docx: new Uint8Array([1, 2, 3]).buffer,
    title: "Report",
    theme: "dark",
    chrome: { header: false, customItems: [{ id: "sign", menu: "insert", label: "Sign" }] },
    fontUrls: ["/extra.ttf"],
    onAction: (action) => seen.actions.push(action),
    onDocumentChange: (change) => seen.changes.push(change),
    onFontsNeeded: (families) => seen.needed.push(families),
    onError: (error) => seen.errors.push(error),
  };

  await check("createDocsEditor refuses two font sources before it loads anything", async () => {
    await assert.rejects(
      entry.createDocsEditor({}, { ...options, fonts: "none" }),
      TypeError,
    );
    assert.equal(fake.calls.length, 0);
  });

  const editor = await entry.createDocsEditor({}, options);

  await check("the start loads the module once and the fonts that the editor starts with", () => {
    assert.deepEqual(fake.calls[0], ["init", { module_or_path: wasmUrl }]);
    assert.deepEqual(asked, ["Arimo CF", "Times New Roman", "Calibri", "Arial", "Aptos", "Georgia"]);
    const [, urls, docxLength] = fake.calls[1];
    assert.equal(docxLength, 3);
    assert.equal(urls.length, 3, "two fetched files and the page's own");
    assert.ok(urls[0].startsWith("blob:") && urls[1].startsWith("blob:"));
    assert.equal(urls[2], "/extra.ttf");
  });

  await check("the host object holds the options by the editor's names", () => {
    const given = fake.state.host;
    assert.equal(given.uiFont, "Arimo CF");
    assert.equal(given.title, "Report");
    assert.equal(given.theme, "dark");
    assert.deepEqual(given.chrome, {
      header: false,
      customItems: [{ id: "sign", menu: "insert", label: "Sign" }],
    });
    for (const name of ["onAction", "onDocumentChange", "onSave", "onFirstFrame", "onError"]) {
      assert.equal(typeof given[name], "function", name);
    }
    assert.equal(given.onFormatChange, undefined, "no format work for a page that does not hear it");
    assert.equal(given.onPresenceChange, undefined, "no presence work for a page that does not hear it");
    assert.equal(typeof given.onFollowChange, "function");
  });

  await check("the callbacks get typed actions and changes", async () => {
    const given = fake.state.host;
    const bytes = new Uint8Array([9]);
    given.onAction({ type: "exportPdf", fileName: "Report.pdf", bytes });
    given.onAction({ type: "custom", id: "sign" });
    given.onAction({ type: "launch" });
    given.onDocumentChange({ revision: 4 });
    given.onError({ action: "print", message: "the PDF did not write" });
    assert.deepEqual(seen.actions, [
      { type: "exportPdf", fileName: "Report.pdf", bytes },
      { type: "custom", id: "sign" },
    ]);
    assert.deepEqual(seen.changes, [{ revision: 4 }]);
    assert.deepEqual(seen.errors, [{ action: "print", message: "the PDF did not write" }]);
  });

  await check("the fonts that the editor asks for load and reach it", async () => {
    const given = fake.state.host;
    given.onFontsNeeded(["Georgia", "Lora"]);
    await settle();
    assert.deepEqual(seen.needed, [["Georgia", "Lora"]]);
    assert.equal(asked.at(-1), "Lora", "Georgia was loaded at the start");
    assert.equal(fake.calls.filter(([name]) => name === "add_fonts").length, 0);
    given.onFontsNeeded(["Courier New"]);
    await settle();
    assert.deepEqual(fake.calls.at(-1), ["add_fonts", 1]);
    given.onFontsNeeded(["Broken"]);
    await settle();
    assert.equal(seen.errors.at(-1).action, "loadFonts");
    assert.match(seen.errors.at(-1).message, /Broken did not load: offline/);
  });

  await check("the handle changes the running editor", async () => {
    editor.setHostState({ title: "New", sync: "saving", onFormatChange: (f) => seen.formats.push(f) });
    const [name, fields] = fake.calls.at(-1);
    assert.equal(name, "set_host_state");
    assert.equal(fields.title, "New");
    assert.equal(fields.sync, "saving");
    assert.equal(typeof fields.onFormatChange, "function");
    fields.onFormatChange({ bold: false, fontSize: 12 });
    assert.equal(seen.formats[0].bold, false);
    assert.equal(seen.formats[0].fontSize, 12);
    editor.setTheme("light");
    assert.deepEqual(fake.calls.at(-1), ["set_host_state", { theme: "light" }]);
    assert.deepEqual([...(await editor.getDocx())], [0x50, 0x4b, 3, 4]);
    await editor.replaceDocument(new Uint8Array([1, 2, 3, 4, 5]), "Other");
    assert.deepEqual(fake.calls.slice(-2), [
      ["set_host_state", { title: "Other" }],
      ["load_document", 5],
    ]);
    assert.deepEqual(await editor.getPageState(), { pageIndex: 2, pageCount: 5 });
    await editor.goToPage(1);
    assert.deepEqual(fake.calls.at(-1), ["go_to_page", 1]);
    await assert.rejects(editor.goToPage(-1), RangeError);
    await editor.runCommand("bold");
    assert.deepEqual(fake.calls.at(-1), ["run_command", "bold"]);
    await assert.rejects(editor.runCommand("nope"), (error) => {
      assert.ok(error instanceof Error);
      assert.equal(error.message, "no command of the editor has the id nope");
      return true;
    });
    await editor.setLocale("de", { "menu.file": "Datei" });
    assert.deepEqual(fake.calls.at(-1), ["set_locale", "de", { "menu.file": "Datei" }]);
    assert.equal(await editor.addFonts([new Uint8Array([1]), new Uint8Array([2])]), 2);
    await editor.insertImage(new Uint8Array([1, 2]), "logo.png");
    assert.deepEqual(fake.calls.at(-1), ["insert_image", 2, "logo.png"]);
  });

  await check("the handle carries the presence of the live room both ways", async () => {
    const presences = [];
    const follows = [];
    editor.setHostState({
      onPresenceChange: (presence) => presences.push(presence),
      onFollowChange: (state) => follows.push(state),
    });
    const [name, fields] = fake.calls.at(-1);
    assert.equal(name, "set_host_state");
    assert.equal(typeof fields.onPresenceChange, "function");
    fields.onPresenceChange({ selection: { anchor: 2, focus: 5, focusLineEnd: true }, viewTop: 1 });
    fields.onPresenceChange({ selection: { anchor: -1, focus: 5 }, viewTop: null });
    fields.onPresenceChange({
      selection: { anchor: 2, focus: 5, anchorCursor: "AAEC", focusCursor: "not base64!" },
      viewTop: 1,
      viewTopCursor: "Bwg=",
    });
    fields.onPresenceChange({
      selection: { anchor: 2, focus: 5, anchorCursor: "A".repeat(260), focusCursor: null },
      viewTop: null,
      viewTopCursor: "Bwg=",
    });
    fields.onPresenceChange("nothing");
    assert.deepEqual(presences, [
      { selection: { anchor: 2, focus: 5, focusLineEnd: true }, viewTop: 1 },
      { selection: null, viewTop: null },
      {
        selection: { anchor: 2, focus: 5, focusLineEnd: false, anchorCursor: "AAEC" },
        viewTop: 1,
        viewTopCursor: "Bwg=",
      },
      { selection: { anchor: 2, focus: 5, focusLineEnd: false }, viewTop: null },
    ]);
    const given = fake.state.host;
    given.onFollowChange({ actorId: "a" });
    given.onFollowChange({ actorId: 3 });
    given.onFollowChange({ actorId: null });
    assert.deepEqual(follows, [{ actorId: "a" }, { actorId: null }]);

    const presence = {
      sessionId: "s1",
      actorId: "a",
      displayName: "Person A",
      colorRgb: 0x1e88e5,
      role: "editor",
      inactiveMs: 0,
      selection: { anchor: 1, focus: 4 },
    };
    await editor.setRemotePresences([{ ...presence, unknown: true }, { ...presence, sessionId: "s2", selection: null, isAgent: true }]);
    assert.deepEqual(fake.calls.at(-1), [
      "set_remote_presences",
      [
        { ...presence, selection: { anchor: 1, focus: 4, focusLineEnd: false } },
        { ...presence, sessionId: "s2", selection: null, isAgent: true },
      ],
    ]);
    const placed = {
      ...presence,
      selection: { anchor: 1, focus: 4, anchorCursor: "AAEC", focusCursor: null },
      viewTop: 0,
      viewTopCursor: "Bwg=",
    };
    await editor.setRemotePresences([placed]);
    assert.deepEqual(fake.calls.at(-1), [
      "set_remote_presences",
      [{ ...placed, selection: { ...placed.selection, focusLineEnd: false } }],
    ]);
    assert.deepEqual(await editor.getLocalPresence(), {
      selection: { anchor: 3, focus: 7, focusLineEnd: false },
      viewTop: 0,
    });
    assert.equal(await editor.jumpToCollaborator("a"), true);
    assert.equal(await editor.jumpToCollaborator("b"), false);
    assert.equal(await editor.setFollowingCollaborator("a"), true);
    assert.equal(await editor.setFollowingCollaborator(null), true);
    assert.deepEqual(fake.calls.at(-1), ["set_following_collaborator", null]);
  });

  await check("the handle carries the live room's shared document both ways", async () => {
    const changes = [];
    editor.setHostState({ onCollabChange: () => changes.push("changed") });
    fake.state.host.onCollabChange();
    assert.deepEqual(changes, ["changed"]);
    assert.deepEqual(await editor.getCollabStateVector(), new Uint8Array([0]));
    assert.equal(await editor.takeCollabUpdate(), null, "no update before the join");
    await assert.rejects(editor.applyCollabUpdate(new Uint8Array([4])), /no live room/);
    await editor.joinCollab(new Uint8Array([1, 2, 3, 4]));
    assert.deepEqual(fake.calls.at(-1), ["collab_join", 4]);
    await editor.applyCollabUpdate(new Uint8Array([5, 6]));
    assert.deepEqual(fake.calls.at(-1), ["collab_apply_update", 2]);
    assert.deepEqual(await editor.takeCollabUpdate(), new Uint8Array([9, 9, 9]));
    await editor.leaveCollab();
    assert.deepEqual(await editor.getCollabStateVector(), new Uint8Array([0]));
  });

  await check("a new editor ends the one before, and destroy ends it", async () => {
    const second = await entry.createDocsEditor({}, { glueUrl, wasmUrl, fonts: "none" });
    assert.equal(editor.destroyed, true);
    assert.equal(fake.calls.filter(([name]) => name === "init").length, 1, "the module loads once");
    assert.ok(fake.calls.some(([name]) => name === "destroy_editor"));
    await assert.rejects(editor.getDocx(), /the editor has ended/);
    assert.deepEqual(fake.calls.at(-1)[1], [], "fonts \"none\" start with no file");
    const before = fake.calls.length;
    second.destroy();
    second.destroy();
    assert.equal(second.destroyed, true);
    assert.deepEqual(fake.calls.slice(before), [["destroy_editor"]]);
  });

  await check("starts that overlap run in the order of the calls", async () => {
    const quick = { glueUrl, wasmUrl, fonts: "none" };
    const [first, last] = await Promise.all([
      entry.createDocsEditor({}, { ...quick, title: "first" }),
      entry.createDocsEditor({}, { ...quick, title: "last" }),
    ]);
    const titles = fake.calls
      .filter(([name]) => name === "start_editor")
      .slice(-2)
      .map((call) => call[3]);
    assert.deepEqual(titles, ["first", "last"]);
    assert.equal(fake.state.host.title, "last", "the last call's editor runs");
    assert.equal(first.destroyed, true);
    assert.equal(last.destroyed, false);
    last.destroy();
  });

  await check("a start that the editor refuses rejects with its words", async () => {
    await assert.rejects(
      entry.createDocsEditor({}, { glueUrl, wasmUrl, fonts: "none", title: "refuse" }),
      /names no uiFont/,
    );
  });

  await check("one page loads the editor from one place", async () => {
    await assert.rejects(
      entry.createDocsEditor({}, { glueUrl, wasmUrl: new URL("https://x.test/other.wasm") }),
      /loads the editor from one place/,
    );
  });
} finally {
  rmSync(work, { recursive: true, force: true });
}

// --- publint --------------------------------------------------------------------------------

await check("publint finds nothing in the package", async () => {
  const { messages, pkg: linted } = await publint({ pkgDir, strict: true });
  const lines = messages.map((message) => formatMessage(message, linted));
  assert.deepEqual(lines, [], lines.join("\n"));
});

console.log(`@f-office/docs-editor smoke: ${checks} checks passed`);
