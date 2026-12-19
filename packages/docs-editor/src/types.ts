/**
 * The public types of the editor's host: the options of {@link createDocsEditor}, the actions and
 * callbacks that the editor gives the page, and the handle of a running editor. Their names and
 * values are those of the editor's web host (`editor/src/host/web.rs` and
 * `editor/src/host/message.rs`), so that each option reaches the editor unchanged.
 */

import type { FontFetcher } from "@f-office/core";

export type { FontFetcher };

/** The editor's theme: the page's own setting, or the system's light or dark appearance. */
export type DocsEditorTheme = "system" | "light" | "dark";

/** The unit of the rulers and of the dialogs' lengths: inches, centimeters or millimeters. */
export type DocsEditorUnit = "in" | "cm" | "mm";

/**
 * The save state that the editor's header shows: `local` (a file of the person's device, with its
 * place in `syncDetail`), `saved`, `saving`, `notSaved` (with an optional reason in `syncDetail`),
 * or `agentUpdated` (with the agent's name in `syncDetail`).
 */
export type DocsEditorSync = "local" | "saved" | "saving" | "notSaved" | "agentUpdated";

/** The menus of the editor's menu bar, which the page's own items name. */
export type DocsEditorMenu = "file" | "edit" | "view" | "insert" | "format" | "tools" | "help";

/** A menu item of the page's own, which the editor hands back as `{ type: "custom", id }`. */
export interface DocsEditorMenuItem {
  /** The item's id, which the page's action gets back. */
  readonly id: string;
  /** The menu that holds the item. */
  readonly menu: DocsEditorMenu;
  /** The item's label. */
  readonly label: string;
  /** Its key, in the notation of the editor's command table, such as `secondary-shift-m`. */
  readonly shortcut?: string;
}

/** What the editor's chrome draws and offers; each field the page leaves out keeps its default. */
export interface DocsEditorChrome {
  /** Whether the editor draws its own header with the title and the save state (default true). */
  readonly header?: boolean;
  /** Whether the editor draws its menu bar (default true). */
  readonly menuBar?: boolean;
  /** Whether the editor draws its toolbar (default true). */
  readonly toolbar?: boolean;
  /** Whether the editor draws its rulers (default true). */
  readonly ruler?: boolean;
  /** Only the paper: no header, menu bar, toolbar or ruler (default false). */
  readonly paperOnly?: boolean;
  /** The ids of the commands, or families of commands, that the editor does not offer, such as
   * `print`, `align:justified` or `zoom`. */
  readonly hide?: readonly string[];
  /** The page's own menu items. */
  readonly customItems?: readonly DocsEditorMenuItem[];
}

/** The host actions that the page offers; each one the page leaves out is not offered. */
export interface DocsEditorCapabilities {
  /** File > Share. */
  readonly share?: boolean;
  /** Connect agent. */
  readonly connectAgent?: boolean;
  /** File > Open, the page's list of documents. */
  readonly openDocumentList?: boolean;
  /** File > Print. */
  readonly print?: boolean;
  /** File > Move to trash. */
  readonly moveToTrash?: boolean;
}

/** The host actions that carry a file that the editor wrote: its name and its bytes. Print
 * carries the PDF to print. */
export type DocsEditorFileActionType =
  | "downloadDocx"
  | "exportDocx"
  | "exportPdf"
  | "exportText"
  | "exportMarkdown"
  | "print";

/** The host actions that carry no field. */
export type DocsEditorPlainActionType =
  | "openDocumentList"
  | "newDocument"
  | "openFile"
  | "share"
  | "connectAgent"
  | "moveToTrash"
  | "closeDocument"
  | "about";

/** A host action of the editor, which the page carries out: a file to save or print, a new title,
 * a link to open, an action of the page's own, or one of the page's menu items. */
export type DocsEditorAction =
  | {
      readonly type: DocsEditorFileActionType;
      readonly fileName: string;
      readonly bytes: Uint8Array<ArrayBuffer>;
    }
  | { readonly type: "renameDocument"; readonly title: string }
  | { readonly type: "openUrl"; readonly url: string }
  | { readonly type: DocsEditorPlainActionType }
  | { readonly type: "custom"; readonly id: string }
  | { readonly type: "rename" };

/** The type of every host action. */
export type DocsEditorActionType = DocsEditorAction["type"];

/** The DOCX file that the person saves, with the document's revision that it holds. */
export interface DocsEditorSavedFile {
  /** The title with the extension `.docx`. */
  readonly fileName: string;
  /** The DOCX file. */
  readonly bytes: Uint8Array<ArrayBuffer>;
  /** The revision that the file holds, when the editor knows it. */
  readonly revision?: number;
}

/** A failed operation: a host action of the editor (`action` is its type), or the fonts that the
 * package loads for the editor (`action` is `loadFonts`). */
export interface DocsEditorError {
  /** The type of the action that failed. */
  readonly action: DocsEditorActionType | "loadFonts";
  /** What went wrong. */
  readonly message: string;
}

/** The formatting of the selection, for controls of the page's own; `null` where the selection
 * mixes values or the field has none, such as a link outside a link. */
export interface DocsEditorFormat {
  readonly bold: boolean | null;
  readonly italic: boolean | null;
  readonly underline: boolean | null;
  readonly strikethrough: boolean | null;
  readonly superscript: boolean | null;
  readonly subscript: boolean | null;
  /** The font's family, by Word's name. */
  readonly fontFamily: string | null;
  /** The size in points. */
  readonly fontSize: number | null;
  /** The text's color as hexadecimal RGB. */
  readonly textColor: string | null;
  /** The highlight, by Word's name. */
  readonly highlight: string | null;
  /** The paragraph's style, by the name of the editor's command table. */
  readonly style: string | null;
  /** The paragraph's alignment: `left`, `center`, `right`, `justified` or `thaiDistribute`. */
  readonly alignment: string | null;
  /** The paragraph's list: `bulleted`, `numbered` or `list`. */
  readonly listKind: string | null;
  /** The link at the caret. */
  readonly link: string | null;
}

/** The callbacks of the editor, each of which the page may leave out. */
export interface DocsEditorCallbacks {
  /**
   * Gets each host action. Without it, the package saves the files of Download, the exports and
   * Print as downloads of the browser, and opens links in a new tab.
   */
  readonly onAction?: (action: DocsEditorAction) => void;
  /** Gets the document's new revision after each edit, undo or redo. */
  readonly onDocumentChange?: (change: { readonly revision: number }) => void;
  /** Gets the file to save when the person saves. Without it, the file is a download of the
   * browser. */
  readonly onSave?: (file: DocsEditorSavedFile) => void;
  /** Called once, when the editor has drawn a page of the document. */
  readonly onFirstFrame?: () => void;
  /** Gets the selection's formatting each time it changes. The editor works it out only for a
   * page that gives this callback. */
  readonly onFormatChange?: (format: DocsEditorFormat) => void;
  /** Gets `{ compact }` each time the person hides or shows the menus. */
  readonly onChromeChange?: (state: { readonly compact: boolean }) => void;
  /** Gets the unit that the person chooses, never the unit that the editor starts with. */
  readonly onUnitChange?: (state: { readonly unit: DocsEditorUnit }) => void;
  /** Gets each failed operation. */
  readonly onError?: (error: DocsEditorError) => void;
  /** Gets Word's names of the font families that the editor needs and does not have, each once.
   * The package loads them itself unless `fonts` is `"none"`; this callback hears of them too. */
  readonly onFontsNeeded?: (families: readonly string[]) => void;
}

/** The host state that the page may change while the editor runs. */
export interface DocsEditorHostState {
  /** The document's title (default `Document1`, Word's name of a new document). */
  readonly title?: string;
  /** The save state. */
  readonly sync?: DocsEditorSync;
  /** The detail of the save state: the file's place, the reason or the agent's name. */
  readonly syncDetail?: string;
  /** For `local`, whether the file has changes that are not saved. */
  readonly syncModified?: boolean;
  /** How many agents are connected. */
  readonly agents?: number;
  /** The host actions that the page offers. */
  readonly capabilities?: DocsEditorCapabilities;
  /** The theme. */
  readonly theme?: DocsEditorTheme;
  /** The unit of the rulers and the dialogs. */
  readonly unit?: DocsEditorUnit;
}

/** A change of the running editor's host: its state and its callbacks. */
export type DocsEditorUpdate = DocsEditorHostState & DocsEditorCallbacks;

/** The options of {@link createDocsEditor}, each of which the page may leave out. */
export interface DocsEditorOptions extends DocsEditorHostState, DocsEditorCallbacks {
  /** The DOCX file to open; a new document when the page gives none. */
  readonly docx?: Uint8Array | ArrayBuffer;
  /** The person's language, a tag such as `en-GB` or `ja`; else the browser's first language. */
  readonly locale?: string;
  /** The messages of the editor's controls in that language, such as a catalog of
   * `@f-office/locales`; English where a message is missing. */
  readonly messages?: Readonly<Record<string, string>>;
  /** The family in which the editor draws its controls. It must be one of the fonts that the
   * editor starts with (default `Arimo CF`, which the open fonts hold). */
  readonly uiFont?: string;
  /** The families of the controls' fallbacks for other scripts, such as CJK. */
  readonly uiFontFallbacks?: readonly string[];
  /** The font files of those fallbacks, which only the controls use. */
  readonly uiFontBytes?: readonly Uint8Array[];
  /** What the editor's chrome draws and offers. */
  readonly chrome?: DocsEditorChrome;
  /**
   * Where the document's fonts come from: `"auto"` (default) loads the open Compatifont fonts
   * that stand in for Word's fonts, from `fontCdnUrl` or through `fontFetcher`; `"none"` loads
   * none, and the editor starts with the files of `fontUrls` only.
   */
  readonly fonts?: "auto" | "none";
  /** The base address of a Compatifont server or mirror, such as `/fonts` (default
   * `https://cdn.compatifont.com/v0.3.0`). Each file is checked against its SHA-256. */
  readonly fontCdnUrl?: string;
  /** The page's own source of font files, by Word's family names, in place of the server. */
  readonly fontFetcher?: FontFetcher;
  /** More font files that the editor fetches when it starts. */
  readonly fontUrls?: readonly (string | URL)[];
  /** The address of the editor's WebAssembly file, for a page that serves it itself. */
  readonly wasmUrl?: string | URL;
  /** The address of the editor's JavaScript glue (`./wasm-glue`), for a page that serves it
   * itself. */
  readonly glueUrl?: string | URL;
}

/** The page and the page count of the running editor. */
export interface DocsEditorPageState {
  /** The page that holds the middle of the editor's view, from 0. */
  readonly pageIndex: number;
  /** How many pages the editor has laid out. */
  readonly pageCount: number;
}

/** A running editor. One page runs one editor at a time: a new editor ends the one before. */
export interface DocsEditor {
  /** The DOCX file as the person has edited it. */
  getDocx(): Promise<Uint8Array<ArrayBuffer>>;
  /** Opens `docx` in place of the document; the view keeps its zoom, scroll and settings. */
  replaceDocument(docx: Uint8Array | ArrayBuffer, title?: string): Promise<void>;
  /** Changes the host's state and callbacks; the fields that `update` leaves out stay. */
  setHostState(update: DocsEditorUpdate): void;
  /** Sets the theme. */
  setTheme(theme: DocsEditorTheme): void;
  /** Switches the language of the editor's controls without opening the document again. */
  setLocale(
    locale: string,
    messages?: Readonly<Record<string, string>>,
    uiFontFallbacks?: readonly string[],
    uiFontBytes?: readonly Uint8Array[],
  ): Promise<void>;
  /** Adds font files and lays the document out again; gives how many faces it added. */
  addFonts(files: readonly Uint8Array[]): Promise<number>;
  /** Runs a command of the editor's command table, such as `bold` or `align:center`, or one of
   * the page's menu items, as its menu item does. */
  runCommand(id: string): Promise<void>;
  /** Inserts a PNG, JPEG, GIF, WebP or SVG picture at the selection. */
  insertImage(bytes: Uint8Array, fileName?: string): Promise<void>;
  /** The page that the editor shows and the page count. */
  getPageState(): Promise<DocsEditorPageState>;
  /** Scrolls to the page `pageIndex`, from 0. */
  goToPage(pageIndex: number): Promise<void>;
  /** Gives the keyboard focus back to the document, as after a dialog of the page. */
  focus(): Promise<void>;
  /** Ends the editor: its canvas leaves the container and its listeners go. */
  destroy(): void;
  /** Whether the editor has ended. */
  readonly destroyed: boolean;
}
