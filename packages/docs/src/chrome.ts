export {
  ariaKeys,
  available,
  COMMAND_MESSAGE_KEYS,
  commandIsCmd,
  commandLabel,
  COMMANDS,
  keyTexts,
  pageCommand,
  shortcutRows,
  type CommandId,
  type KeyPlace,
  type Taker,
} from "./viewer/commands.js";
export {
  createDocsTranslator,
  DOCS_ENGLISH_MESSAGES,
  resolveLocaleDir,
  type DocsMessageKey,
  type DocsTranslator,
  type MessageKey,
  type Messages,
  type MessageValues,
  type PartialMessages,
  type Translate,
} from "./i18n.js";
export {
  CORE_MODULE_SPECIFIER,
  defaultDictionariesUrl,
  fileAttributes,
  UNHASHED,
  viewerFiles,
  viewerFilesSchema,
  type ViewerFiles,
} from "./viewer/files.js";
export {
  canReadInstalledFonts,
  fontFolder,
  INSTALLED_FONTS_NEED_HTTPS,
  installedFonts,
  installedSource,
  NO_INSTALLED_FONTS,
  noInstalledFonts,
  urlFontMode,
  type FontMode,
  type FontSource,
  type LocalFont,
} from "./viewer/fonts.js";
export { copiedAddress } from "./viewer/links.js";
export { NARROW } from "./viewer/outline.js";
export { linkOfElement, pageLinkElement } from "./viewer/page-links.js";
export { printTarget } from "./viewer/print.js";
export {
  viewSchema,
  type FidelityLevel,
  type FidelityReport,
  type FontMatchKind,
  type FontStatus,
  type Link,
  type MenuRequest,
  type MissingGlyphGroup,
  type Omission,
  type OmissionDetail,
  type OpenProgress,
  type OpenProgressStage,
  type View,
  type ZoomKind,
} from "./viewer/protocol.js";
export {
  docxFile,
  setUrlTarget,
  setUrlValue,
  TARGETS,
  urlTarget,
} from "./viewer/targets.js";
export { fixedValue, readZoom } from "./viewer/toolbar.js";

import { viewSchema as _viewSchema, type View as _View } from "./viewer/protocol.js";

/** Validates a serialized view payload without requiring callers to depend on Zod directly. */
export function parseView(raw: unknown): _View | null {
  const parsed = _viewSchema.safeParse(raw);
  return parsed.success ? parsed.data : null;
}
