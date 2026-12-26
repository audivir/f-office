/**
 * The editor in a page: {@link createDocsEditor} loads the editor's WebAssembly module once,
 * fetches the fonts that it starts with, and starts it in the page's container with a host
 * whose callbacks give the page typed actions; the handle that it gives changes the running
 * editor. The module holds one editor at a time, so a new editor ends the one before.
 */

import { fontSourceOf, startFamilies, DEFAULT_UI_FONT, type EditorFontSource } from "./fonts.js";
import {
  actionOf,
  callbacksOf,
  chromeFields,
  compactOf,
  errorOf,
  familiesOf,
  followOf,
  formatOf,
  inOwnBuffer,
  localPresenceOf,
  mimeTypeOf,
  pageStateOf,
  presenceFields,
  revisionOf,
  savedFileOf,
  stateFields,
  unitOf,
} from "./host.js";
import type {
  DocsEditor,
  DocsEditorAction,
  DocsEditorCallbacks,
  DocsEditorError,
  DocsEditorLocalPresence,
  DocsEditorOptions,
  DocsEditorPageState,
  DocsEditorPresence,
  DocsEditorTheme,
  DocsEditorUpdate,
} from "./types.js";
import type * as EditorGlueModule from "./wasm/f_office_editor.js";

/** The editor's glue, the module that wasm-bindgen writes for the editor's WebAssembly. */
type EditorGlue = typeof EditorGlueModule;

// The glue and the WebAssembly beside this file. A bundler that reads `new URL(..., import.meta.url)`
// copies both files as they are, and the glue keeps its own address, which the editor's raster
// worker imports.
const GLUE_URL = new URL("./wasm/f_office_editor.js", import.meta.url);
const WASM_URL = new URL("./wasm/f_office_editor_bg.wasm", import.meta.url);

/** The functions of the glue that the package calls. */
export const GLUE_FUNCTIONS = [
  "default",
  "start_editor",
  "set_host_state",
  "document_docx",
  "document_font_needs",
  "add_fonts",
  "load_document",
  "run_command",
  "page_state",
  "go_to_page",
  "insert_image",
  "focus_editor",
  "set_locale",
  "set_remote_presences",
  "local_presence",
  "jump_to_collaborator",
  "set_following_collaborator",
  "collab_state_vector",
  "collab_join",
  "collab_apply_update",
  "collab_leave",
  "collab_take_update",
  "destroy_editor",
] as const;

const ENDED = "the editor has ended";

/** Whether `value` is a module with each function of {@link GLUE_FUNCTIONS}. */
export function isEditorGlue(value: unknown): value is EditorGlue {
  return (
    typeof value === "object" &&
    value !== null &&
    GLUE_FUNCTIONS.every((name) => typeof Reflect.get(value, name) === "function")
  );
}

/** An `Error` of what the editor threw, which is the editor's message as text. */
function errorFrom(error: unknown): Error {
  return error instanceof Error ? error : new Error(String(error));
}

/** The promise `pending` with the editor's text rejections as `Error`s. */
async function settled<T>(pending: Promise<T>): Promise<T> {
  try {
    return await pending;
  } catch (error) {
    throw errorFrom(error);
  }
}

function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** The address `value`, relative to the page's own. */
function urlOf(value: string | URL): URL {
  if (value instanceof URL) return value;
  const base = typeof document !== "undefined" ? document.baseURI : import.meta.url;
  return new URL(value, base);
}

function bytesOf(file: Uint8Array | ArrayBuffer): Uint8Array {
  return file instanceof Uint8Array ? file : new Uint8Array(file);
}

/** The glue of the page, loaded once from one place. */
let loaded: { readonly key: string; readonly glue: Promise<EditorGlue> } | null = null;

/** Loads the glue at `glueUrl` and starts its WebAssembly from `wasmUrl`, once a page. */
function loadEditorGlue(glueUrl: URL, wasmUrl: URL): Promise<EditorGlue> {
  const key = `${glueUrl.href} ${wasmUrl.href}`;
  if (loaded !== null) {
    return loaded.key === key
      ? loaded.glue
      : Promise.reject(
          new Error(
            `the page loaded the editor from ${loaded.key}; it loads the editor from one place`,
          ),
        );
  }
  const glue = (async () => {
    const module: unknown = await import(
      /* @vite-ignore */ /* webpackIgnore: true */ glueUrl.href
    );
    if (!isEditorGlue(module)) {
      throw new Error(`${glueUrl.href} is not the editor's glue`);
    }
    await module.default({ module_or_path: wasmUrl });
    return module;
  })();
  const entry = { key, glue };
  loaded = entry;
  glue.catch(() => {
    if (loaded === entry) loaded = null;
  });
  return glue;
}

/** The families that the DOCX file `docx` asks for, by Word's names; none where the editor
 * cannot read it, whose start then says why. */
function documentFamilies(glue: EditorGlue, docx: Uint8Array): string[] {
  try {
    return familiesOf(glue.document_font_needs(docx));
  } catch {
    return [];
  }
}

/** Saves `bytes` as the browser's download `fileName`. */
function downloadFile(fileName: string, bytes: Uint8Array<ArrayBuffer>): void {
  const url = URL.createObjectURL(new Blob([bytes], { type: mimeTypeOf(fileName) }));
  const link = document.createElement("a");
  link.href = url;
  link.download = fileName;
  link.rel = "noopener";
  link.style.display = "none";
  document.body.append(link);
  link.click();
  link.remove();
  // The download has its own copy of the file once it has started.
  setTimeout(() => URL.revokeObjectURL(url), 60_000);
}

/** What the package does with a host action when the page gives no `onAction`: it saves the
 * files of Download, the exports and Print, and opens links in a new tab. */
function defaultAction(action: DocsEditorAction): void {
  if ("bytes" in action) {
    downloadFile(action.fileName, action.bytes);
  } else if (action.type === "openUrl") {
    window.open(action.url, "_blank", "noopener,noreferrer");
  }
}

/** The editor that runs in the page, if any. */
let active: EditorHandle | null = null;

/** The end of the last start that a page asked for. The editor refuses a start while another
 * runs, so each start waits for the one before, in the order that the page asked for them. */
let lastStart: Promise<void> = Promise.resolve();

/** A running editor, whose host callbacks read the page's current callbacks. */
class EditorHandle implements DocsEditor {
  readonly #glue: EditorGlue;
  readonly #source: EditorFontSource;
  #callbacks: DocsEditorCallbacks;
  #hearsFormat = false;
  #hearsPresence = false;
  #ended = false;
  #markStarted: (started: boolean) => void = () => {};
  /** Whether the editor started: the fonts that it asks for wait for its start. */
  readonly #started: Promise<boolean>;

  constructor(glue: EditorGlue, source: EditorFontSource, callbacks: DocsEditorCallbacks) {
    this.#glue = glue;
    this.#source = source;
    this.#callbacks = callbacks;
    this.#started = new Promise((resolve) => {
      this.#markStarted = resolve;
    });
  }

  get destroyed(): boolean {
    return this.#ended;
  }

  /** The editor's start ended: it started, or it did not and the handle ends. */
  startEnded(started: boolean): void {
    if (!started) this.#ended = true;
    this.#markStarted(started);
  }

  /** The callbacks of the host object, by the editor's names. */
  hostCallbacks(): Record<string, unknown> {
    const callbacks: Record<string, unknown> = {
      onAction: (value: unknown) => {
        this.#action(value);
      },
      onDocumentChange: (value: unknown) => {
        const revision = revisionOf(value);
        if (revision !== null) this.#callbacks.onDocumentChange?.({ revision });
      },
      onSave: (value: unknown) => {
        const file = savedFileOf(value);
        if (file === null) return;
        if (this.#callbacks.onSave) this.#callbacks.onSave(file);
        else downloadFile(file.fileName, file.bytes);
      },
      onFirstFrame: () => {
        this.#callbacks.onFirstFrame?.();
      },
      onChromeChange: (value: unknown) => {
        const compact = compactOf(value);
        if (compact !== null) this.#callbacks.onChromeChange?.({ compact });
      },
      onUnitChange: (value: unknown) => {
        const unit = unitOf(value);
        if (unit !== null) this.#callbacks.onUnitChange?.({ unit });
      },
      onError: (value: unknown) => {
        const error = errorOf(value);
        if (error !== null) this.#report(error);
        else console.error("F-Office editor: an error that does not read", value);
      },
      onFontsNeeded: (value: unknown) => {
        const families = familiesOf(value);
        if (families.length === 0) return;
        this.#callbacks.onFontsNeeded?.(families);
        void this.#loadFonts(families);
      },
      onFollowChange: (value: unknown) => {
        const state = followOf(value);
        if (state !== undefined) this.#callbacks.onFollowChange?.(state);
      },
      onCollabChange: () => {
        this.#callbacks.onCollabChange?.();
      },
    };
    // The editor works out the selection's formatting and the reader's presence only for a
    // host that hears of them.
    if (this.#callbacks.onFormatChange !== undefined) {
      callbacks["onFormatChange"] = this.#formatChange;
      this.#hearsFormat = true;
    }
    if (this.#callbacks.onPresenceChange !== undefined) {
      callbacks["onPresenceChange"] = this.#presenceChange;
      this.#hearsPresence = true;
    }
    return callbacks;
  }

  readonly #formatChange = (value: unknown): void => {
    const format = formatOf(value);
    if (format !== null) this.#callbacks.onFormatChange?.(format);
  };

  readonly #presenceChange = (value: unknown): void => {
    const presence = localPresenceOf(value);
    if (presence !== null) this.#callbacks.onPresenceChange?.(presence);
  };

  #action(value: unknown): void {
    const action = actionOf(value);
    if (action === null) {
      console.warn("F-Office editor: a host action that does not read", value);
      return;
    }
    if (this.#callbacks.onAction) this.#callbacks.onAction(action);
    else defaultAction(action);
  }

  #report(error: DocsEditorError): void {
    if (this.#callbacks.onError) this.#callbacks.onError(error);
    else console.error(`F-Office editor: ${error.action}: ${error.message}`);
  }

  /** Loads the files of `families` and adds them to the editor once it has started. */
  async #loadFonts(families: readonly string[]): Promise<void> {
    try {
      const files = await this.#source.files(families);
      if (files.length === 0 || !(await this.#started) || this.#ended) return;
      await settled(this.#glue.add_fonts([...files]));
    } catch (error) {
      this.#report({
        action: "loadFonts",
        message: `the fonts for ${families.join(", ")} did not load: ${messageOf(error)}`,
      });
    }
  }

  #check(): void {
    if (this.#ended) throw new Error(ENDED);
  }

  async getDocx(): Promise<Uint8Array<ArrayBuffer>> {
    this.#check();
    return inOwnBuffer(await settled(this.#glue.document_docx()));
  }

  async replaceDocument(docx: Uint8Array | ArrayBuffer, title?: string): Promise<void> {
    this.#check();
    if (title !== undefined) this.#glue.set_host_state({ title });
    await settled(this.#glue.load_document(bytesOf(docx)));
  }

  setHostState(update: DocsEditorUpdate): void {
    this.#check();
    const callbacks = callbacksOf(update);
    this.#callbacks = { ...this.#callbacks, ...callbacks };
    const fields = stateFields(update);
    if (callbacks.onFormatChange !== undefined && !this.#hearsFormat) {
      fields["onFormatChange"] = this.#formatChange;
      this.#hearsFormat = true;
    }
    if (callbacks.onPresenceChange !== undefined && !this.#hearsPresence) {
      fields["onPresenceChange"] = this.#presenceChange;
      this.#hearsPresence = true;
    }
    if (Object.keys(fields).length > 0) this.#glue.set_host_state(fields);
  }

  setTheme(theme: DocsEditorTheme): void {
    this.setHostState({ theme });
  }

  async setLocale(
    locale: string,
    messages?: Readonly<Record<string, string>>,
    uiFontFallbacks?: readonly string[],
    uiFontBytes?: readonly Uint8Array[],
  ): Promise<void> {
    this.#check();
    await settled(
      this.#glue.set_locale(
        locale,
        messages === undefined ? undefined : { ...messages },
        uiFontFallbacks === undefined ? undefined : [...uiFontFallbacks],
        uiFontBytes === undefined ? undefined : [...uiFontBytes],
      ),
    );
  }

  async addFonts(files: readonly Uint8Array[]): Promise<number> {
    this.#check();
    return settled(this.#glue.add_fonts([...files]));
  }

  async runCommand(id: string): Promise<void> {
    this.#check();
    await settled(this.#glue.run_command(id));
  }

  async insertImage(bytes: Uint8Array, fileName?: string): Promise<void> {
    this.#check();
    await settled(this.#glue.insert_image(bytes, fileName ?? null));
  }

  async getPageState(): Promise<DocsEditorPageState> {
    this.#check();
    return pageStateOf(await settled(this.#glue.page_state()));
  }

  async goToPage(pageIndex: number): Promise<void> {
    this.#check();
    if (!Number.isInteger(pageIndex) || pageIndex < 0) {
      throw new RangeError(`the editor has no page ${String(pageIndex)}`);
    }
    await settled(this.#glue.go_to_page(pageIndex));
  }

  async focus(): Promise<void> {
    this.#check();
    await settled(this.#glue.focus_editor());
  }

  async setRemotePresences(presences: readonly DocsEditorPresence[]): Promise<void> {
    this.#check();
    await settled(this.#glue.set_remote_presences(presences.map(presenceFields)));
  }

  async getLocalPresence(): Promise<DocsEditorLocalPresence> {
    this.#check();
    const presence = localPresenceOf(await settled(this.#glue.local_presence()));
    if (presence === null) throw new Error("the editor gave a presence that does not read");
    return presence;
  }

  async jumpToCollaborator(actorId: string): Promise<boolean> {
    this.#check();
    return settled(this.#glue.jump_to_collaborator(actorId));
  }

  async setFollowingCollaborator(actorId: string | null): Promise<boolean> {
    this.#check();
    return settled(this.#glue.set_following_collaborator(actorId));
  }

  async getCollabStateVector(): Promise<Uint8Array> {
    this.#check();
    return settled(this.#glue.collab_state_vector());
  }

  async joinCollab(state: Uint8Array): Promise<void> {
    this.#check();
    await settled(this.#glue.collab_join(state));
  }

  async applyCollabUpdate(update: Uint8Array): Promise<void> {
    this.#check();
    await settled(this.#glue.collab_apply_update(update));
  }

  async leaveCollab(): Promise<void> {
    this.#check();
    await settled(this.#glue.collab_leave());
  }

  async takeCollabUpdate(): Promise<Uint8Array | null> {
    this.#check();
    const update = await settled(this.#glue.collab_take_update());
    return update === undefined || update.length === 0 ? null : update;
  }

  destroy(): void {
    if (this.#ended) return;
    this.#ended = true;
    if (active === this) {
      active = null;
      this.#glue.destroy_editor();
    }
  }
}

/**
 * Starts the editor in `container`, which it fills: the DOCX file of `options.docx`, or a new
 * document, with the editor's menus, toolbar and rulers. It loads the editor's WebAssembly once a
 * page, and the open fonts that the document asks for (unless `fonts` is `"none"`), and resolves
 * when the editor runs. A page runs one editor at a time: a new editor ends the one before, and
 * calls that overlap start their editors in the order of the calls, so the last call's editor runs.
 *
 * @throws TypeError when the font options name two sources.
 * @throws Error when the editor's module, its fonts or the document do not load, or the editor
 * does not start, with the editor's own words.
 */
export async function createDocsEditor(
  container: HTMLElement,
  options: DocsEditorOptions = {},
): Promise<DocsEditor> {
  if (typeof container !== "object" || container === null) {
    throw new TypeError("createDocsEditor needs the element that holds the editor");
  }
  const source = fontSourceOf(options);
  // The start's place in the order of starts, taken at the call: the editor of the last call
  // is the one that runs.
  const startBefore = lastStart;
  let endStart = (): void => {};
  lastStart = new Promise((resolve) => {
    endStart = resolve;
  });
  try {
    return await startEditor(container, options, source, startBefore);
  } finally {
    endStart();
  }
}

/** The work of {@link createDocsEditor} after its checks: it loads the module and the fonts, and
 * starts the editor once the start before has ended. */
async function startEditor(
  container: HTMLElement,
  options: DocsEditorOptions,
  source: EditorFontSource,
  startBefore: Promise<void>,
): Promise<DocsEditor> {
  const glue = await loadEditorGlue(
    urlOf(options.glueUrl ?? GLUE_URL),
    urlOf(options.wasmUrl ?? WASM_URL),
  );
  const docx = options.docx === undefined ? undefined : bytesOf(options.docx);
  const uiFont = options.uiFont ?? DEFAULT_UI_FONT;
  const families = startFamilies(uiFont, docx === undefined ? [] : documentFamilies(glue, docx));
  let files: Uint8Array[];
  try {
    files = await source.files(families);
  } catch (error) {
    throw new Error(`the editor's fonts did not load: ${messageOf(error)}`);
  }
  // The editor fetches the files that it starts with by address.
  const fileUrls = files.map((file) =>
    URL.createObjectURL(new Blob([inOwnBuffer(file)], { type: "font/ttf" })),
  );
  const fontUrls = [
    ...fileUrls,
    ...(options.fontUrls ?? []).map((url) => (url instanceof URL ? url.href : url)),
  ];

  await startBefore;
  if (active !== null) active.destroy();
  const handle = new EditorHandle(glue, source, callbacksOf(options));
  const host: Record<string, unknown> = {
    container,
    uiFont,
    ...stateFields(options),
    ...handle.hostCallbacks(),
  };
  if (options.locale !== undefined) host["locale"] = options.locale;
  if (options.messages !== undefined) host["messages"] = { ...options.messages };
  if (options.uiFontFallbacks !== undefined) host["uiFontFallbacks"] = [...options.uiFontFallbacks];
  if (options.uiFontBytes !== undefined) host["uiFontBytes"] = [...options.uiFontBytes];
  if (options.chrome !== undefined) host["chrome"] = chromeFields(options.chrome);
  try {
    await settled(glue.start_editor(fontUrls, host, docx));
  } catch (error) {
    handle.startEnded(false);
    throw error;
  } finally {
    for (const url of fileUrls) URL.revokeObjectURL(url);
  }
  handle.startEnded(true);
  active = handle;
  return handle;
}
