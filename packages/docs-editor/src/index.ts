/**
 * `@f-office/docs-editor`: the F-Office document editor in a web page. {@link createDocsEditor}
 * starts it in an element with the open fonts that stand in for Word's fonts, and gives a handle
 * that saves, replaces and changes the document; {@link canRunDocsEditor} says whether the
 * browser runs it.
 */

export { createDocsEditor } from "./editor.js";
export { DEFAULT_UI_FONT, START_FAMILIES } from "./fonts.js";
export { canRunDocsEditor } from "./support.js";
export type {
  DocsEditor,
  DocsEditorAction,
  DocsEditorActionType,
  DocsEditorCallbacks,
  DocsEditorCapabilities,
  DocsEditorChrome,
  DocsEditorError,
  DocsEditorFileActionType,
  DocsEditorFormat,
  DocsEditorHostState,
  DocsEditorLocalPresence,
  DocsEditorMenu,
  DocsEditorMenuItem,
  DocsEditorOptions,
  DocsEditorPageState,
  DocsEditorPlainActionType,
  DocsEditorPresence,
  DocsEditorPresenceRole,
  DocsEditorSavedFile,
  DocsEditorSelection,
  DocsEditorSync,
  DocsEditorTheme,
  DocsEditorUnit,
  DocsEditorUpdate,
  FontFetcher,
} from "./types.js";
