import {
  createTranslator,
  localeDirection,
  type MessageKey,
  type Messages,
  type MessageValues,
  type PartialMessages,
  type Translate,
} from "@f-office/locales";

export type { MessageKey, Messages, MessageValues, PartialMessages, Translate };

/**
 * Built-in English-only defaults for `@f-office/docs` chrome, toolbar, outline, status,
 * commands, and keyboard shortcut descriptions. Non-English catalogs are never bundled here;
 * pass a lazily loaded `@f-office/locales/<lang>` catalog via `messages`.
 */
export const DOCS_ENGLISH_MESSAGES = Object.freeze({
  "common.aboutFOffice": "About F-Office",
  "common.close": "Close",
  "common.copy": "Copy",
  "common.downloadDocx": "Download (.docx)",
  "common.exportDocx": "Microsoft Word (.docx)",
  "common.exportMarkdown": "Markdown (.md)",
  "common.exportPdf": "PDF Document (.pdf)",
  "common.exportText": "Plain Text (.txt)",
  "common.findEllipsis": "Find…",
  "common.findInDocument": "Find in document",
  "common.keyboardShortcuts": "Keyboard shortcuts",
  "common.matchOfTotal": "{current, number} of {total, number}",
  "common.new": "New",
  "common.nextMatch": "Next match",
  "common.noResults": "No results",
  "common.openEllipsis": "Open…",
  "common.page": "Page",
  "common.previousMatch": "Previous match",
  "common.printEllipsis": "Print…",
  "common.rename": "Rename",
  "common.selectAll": "Select all",
  "common.zoom": "Zoom",
  "common.zoom.actualSize": "Zoom to 100%",
  "common.zoom.fitPage": "Fit page",
  "common.zoom.fitWidth": "Fit width",
  "common.zoom.in": "Zoom in",
  "common.zoom.out": "Zoom out",
  "viewer.advanced.menu": "Advanced settings…",
  "viewer.outline.empty": "This document has no headings.",
  "viewer.outline.hide": "Hide outline",
  "viewer.outline.show": "Show outline",
  "viewer.outline.title": "Outline",
  "viewer.pageMenu.openCommand": "Open the page menu",
  "viewer.search.close": "Close search",
  "viewer.shortcuts.clearOrClose": "Clear the selection or close the search",
  "viewer.shortcuts.followLink": "Follow a link",
  "viewer.shortcuts.nextPrevMatch": "Next and previous match in the search",
  "viewer.shortcuts.scroll": "Scroll",
  "viewer.shortcuts.startOrEnd": "Go to the start or the end",
  "viewer.status.downloading": "Downloading…",
  "viewer.status.exportingMarkdown": "Exporting Markdown…",
  "viewer.status.exportingText": "Exporting plain text…",
  "viewer.status.opening": "Opening…",
  "viewer.status.preparingPages": "Preparing the pages…",
} as const satisfies PartialMessages);

export type DocsMessageKey = keyof typeof DOCS_ENGLISH_MESSAGES;
export type DocsTranslator = Translate<DocsMessageKey>;

/** Creates an ICU translator for `@f-office/docs` with built-in English fallback. */
export function createDocsTranslator(
  locale = "en",
  messages?: PartialMessages | null,
): DocsTranslator {
  return createTranslator<DocsMessageKey>(
    locale || "en",
    (messages ?? {}) as Partial<Readonly<Record<DocsMessageKey, string>>>,
    DOCS_ENGLISH_MESSAGES,
  );
}

/** Resolves `"ltr"` or `"rtl"` text direction for a BCP-47 locale tag. */
export function resolveLocaleDir(locale?: string | null): "ltr" | "rtl" {
  return localeDirection(locale ?? undefined);
}
