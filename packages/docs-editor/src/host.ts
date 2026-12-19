/**
 * The editor's host object and its messages. The editor reads the host as a plain object with the
 * names of its web host (`editor/src/host/web.rs`) and calls its functions with plain objects;
 * this module writes the one from the options and reads the others into the package's types.
 */

import type {
  DocsEditorAction,
  DocsEditorActionType,
  DocsEditorCallbacks,
  DocsEditorChrome,
  DocsEditorError,
  DocsEditorFileActionType,
  DocsEditorFormat,
  DocsEditorHostState,
  DocsEditorPageState,
  DocsEditorPlainActionType,
  DocsEditorSavedFile,
  DocsEditorUnit,
} from "./types.js";

const FILE_ACTIONS: ReadonlySet<string> = new Set<DocsEditorFileActionType>([
  "downloadDocx",
  "exportDocx",
  "exportPdf",
  "exportText",
  "exportMarkdown",
  "print",
]);

const PLAIN_ACTIONS: ReadonlySet<string> = new Set<DocsEditorPlainActionType>([
  "openDocumentList",
  "newDocument",
  "openFile",
  "share",
  "connectAgent",
  "moveToTrash",
  "closeDocument",
  "about",
]);

const ACTION_TYPES: ReadonlySet<string> = new Set<string>([
  ...FILE_ACTIONS,
  ...PLAIN_ACTIONS,
  "renameDocument",
  "openUrl",
  "custom",
  "rename",
]);

const UNITS: ReadonlySet<string> = new Set<DocsEditorUnit>(["in", "cm", "mm"]);

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function text(record: Record<string, unknown>, name: string): string | null {
  const value = record[name];
  return typeof value === "string" ? value : null;
}

function isFileAction(type: string): type is DocsEditorFileActionType {
  return FILE_ACTIONS.has(type);
}

function isPlainAction(type: string): type is DocsEditorPlainActionType {
  return PLAIN_ACTIONS.has(type);
}

function isActionType(type: string): type is DocsEditorActionType {
  return ACTION_TYPES.has(type);
}

function isUnit(name: string): name is DocsEditorUnit {
  return UNITS.has(name);
}

/** Whether `bytes` lie in an `ArrayBuffer` of their own, as `fetch` and `Blob` take them. */
function inArrayBuffer(bytes: Uint8Array): bytes is Uint8Array<ArrayBuffer> {
  return bytes.buffer instanceof ArrayBuffer;
}

/** `bytes` in an `ArrayBuffer`, which `fetch` and `Blob` take: the same array, or a copy when the
 * bytes lie in a shared buffer. */
export function inOwnBuffer(bytes: Uint8Array): Uint8Array<ArrayBuffer> {
  if (inArrayBuffer(bytes)) return bytes;
  const copy = new Uint8Array(bytes.byteLength);
  copy.set(bytes);
  return copy;
}

/** The bytes of a file in the editor's message, or null where they are not bytes. */
function fileBytesOf(value: unknown): Uint8Array<ArrayBuffer> | null {
  return value instanceof Uint8Array ? inOwnBuffer(value) : null;
}

/** The host action of the editor's message `value`, or null where the message does not read. */
export function actionOf(value: unknown): DocsEditorAction | null {
  if (!isRecord(value)) return null;
  const type = text(value, "type");
  if (type === null) return null;
  if (isFileAction(type)) {
    const fileName = text(value, "fileName");
    const bytes = fileBytesOf(value["bytes"]);
    return fileName !== null && bytes !== null ? { type, fileName, bytes } : null;
  }
  if (isPlainAction(type)) return { type };
  switch (type) {
    case "renameDocument": {
      const title = text(value, "title");
      return title === null ? null : { type, title };
    }
    case "openUrl": {
      const url = text(value, "url");
      return url === null ? null : { type, url };
    }
    case "custom": {
      const id = text(value, "id");
      return id === null ? null : { type, id };
    }
    case "rename":
      return { type };
    default:
      return null;
  }
}

/** The file of the editor's `onSave` message `value`, or null where it does not read. */
export function savedFileOf(value: unknown): DocsEditorSavedFile | null {
  if (!isRecord(value)) return null;
  const fileName = text(value, "fileName");
  const bytes = fileBytesOf(value["bytes"]);
  if (fileName === null || bytes === null) return null;
  const revision = value["revision"];
  return typeof revision === "number" ? { fileName, bytes, revision } : { fileName, bytes };
}

/** The revision of the editor's `onDocumentChange` message, or null. */
export function revisionOf(value: unknown): number | null {
  if (!isRecord(value)) return null;
  const revision = value["revision"];
  return typeof revision === "number" ? revision : null;
}

/** The `compact` of the editor's `onChromeChange` message, or null. */
export function compactOf(value: unknown): boolean | null {
  if (!isRecord(value)) return null;
  const compact = value["compact"];
  return typeof compact === "boolean" ? compact : null;
}

/** The unit of the editor's `onUnitChange` message, or null. */
export function unitOf(value: unknown): DocsEditorUnit | null {
  if (!isRecord(value)) return null;
  const unit = value["unit"];
  return typeof unit === "string" && isUnit(unit) ? unit : null;
}

/** The failed operation of the editor's `onError` message, or null. */
export function errorOf(value: unknown): DocsEditorError | null {
  if (!isRecord(value)) return null;
  const action = text(value, "action");
  const message = text(value, "message");
  if (action === null || message === null || !isActionType(action)) return null;
  return { action, message };
}

/** The family names of the editor's `onFontsNeeded` message, or of `document_font_needs`: the
 * names that are not blank, each once; none where it is not a list. */
export function familiesOf(value: unknown): string[] {
  if (!Array.isArray(value)) return [];
  const names = value
    .map((item: unknown) => (typeof item === "string" ? item.trim() : ""))
    .filter((name) => name.length > 0);
  return [...new Set(names)];
}

function flag(record: Record<string, unknown>, name: string): boolean | null {
  const value = record[name];
  return typeof value === "boolean" ? value : null;
}

/** The formatting of the editor's `onFormatChange` message, or null. */
export function formatOf(value: unknown): DocsEditorFormat | null {
  if (!isRecord(value)) return null;
  const size = value["fontSize"];
  return {
    bold: flag(value, "bold"),
    italic: flag(value, "italic"),
    underline: flag(value, "underline"),
    strikethrough: flag(value, "strikethrough"),
    superscript: flag(value, "superscript"),
    subscript: flag(value, "subscript"),
    fontFamily: text(value, "fontFamily"),
    fontSize: typeof size === "number" ? size : null,
    textColor: text(value, "textColor"),
    highlight: text(value, "highlight"),
    style: text(value, "style"),
    alignment: text(value, "alignment"),
    listKind: text(value, "listKind"),
    link: text(value, "link"),
  };
}

/** The page state of the editor's `page_state` answer, whose page counts from 0. */
export function pageStateOf(value: unknown): DocsEditorPageState {
  if (isRecord(value)) {
    const page = value["page"];
    const pageCount = value["pageCount"];
    if (
      typeof page === "number" &&
      Number.isInteger(page) &&
      typeof pageCount === "number" &&
      Number.isInteger(pageCount)
    ) {
      return { pageIndex: page, pageCount };
    }
  }
  throw new Error("the editor gave a page state that does not read");
}

/** The fields of the host state that `state` holds, by the editor's names; the fields that it
 * leaves out are left out. */
export function stateFields(state: DocsEditorHostState): Record<string, unknown> {
  const fields: Record<string, unknown> = {};
  if (state.title !== undefined) fields["title"] = state.title;
  if (state.sync !== undefined) fields["sync"] = state.sync;
  if (state.syncDetail !== undefined) fields["syncDetail"] = state.syncDetail;
  if (state.syncModified !== undefined) fields["syncModified"] = state.syncModified;
  if (state.agents !== undefined) fields["agents"] = state.agents;
  if (state.capabilities !== undefined) fields["capabilities"] = { ...state.capabilities };
  if (state.theme !== undefined) fields["theme"] = state.theme;
  if (state.unit !== undefined) fields["unit"] = state.unit;
  return fields;
}

/** The editor's `chrome` of the page's `chrome`, with its lists as arrays. */
export function chromeFields(chrome: DocsEditorChrome): Record<string, unknown> {
  const fields: Record<string, unknown> = {};
  for (const name of ["header", "menuBar", "toolbar", "ruler", "paperOnly"] as const) {
    const value = chrome[name];
    if (value !== undefined) fields[name] = value;
  }
  if (chrome.hide !== undefined) fields["hide"] = [...chrome.hide];
  if (chrome.customItems !== undefined) {
    fields["customItems"] = chrome.customItems.map((item) => ({
      id: item.id,
      menu: item.menu,
      label: item.label,
      ...(item.shortcut !== undefined ? { shortcut: item.shortcut } : {}),
    }));
  }
  return fields;
}

/** The names of the callbacks of {@link DocsEditorCallbacks}. */
export const CALLBACK_NAMES = [
  "onAction",
  "onDocumentChange",
  "onSave",
  "onFirstFrame",
  "onFormatChange",
  "onChromeChange",
  "onUnitChange",
  "onError",
  "onFontsNeeded",
] as const satisfies readonly (keyof DocsEditorCallbacks)[];

/** The callbacks that `source` holds; the others are left out. */
export function callbacksOf(source: DocsEditorCallbacks): DocsEditorCallbacks {
  const out: { -readonly [K in keyof DocsEditorCallbacks]: DocsEditorCallbacks[K] } = {};
  for (const name of CALLBACK_NAMES) {
    const callback = source[name];
    if (callback !== undefined) {
      Object.assign(out, { [name]: callback });
    }
  }
  return out;
}

/** The MIME type of a file that the editor writes, by its extension. */
export function mimeTypeOf(fileName: string): string {
  const extension = fileName.slice(fileName.lastIndexOf(".") + 1).toLowerCase();
  switch (extension) {
    case "docx":
      return "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
    case "pdf":
      return "application/pdf";
    case "txt":
      return "text/plain";
    case "md":
      return "text/markdown";
    default:
      return "application/octet-stream";
  }
}
