import { createContext, use, useMemo, type ReactNode } from "react";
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
 * Built-in English-only defaults for `@f-office/docs-react`.
 * Non-English catalogs are never bundled here; pass a lazily loaded `@f-office/locales/<lang>`
 * catalog via `<DocsI18nProvider>`, `<DocsProvider>`, `<DocsApp>`, or `<FOfficeDocs>`.
 */
export const DOCS_REACT_ENGLISH_MESSAGES = Object.freeze({
  "common.aboutFOffice": "About F-Office",
  "common.all": "All",
  "common.cancel": "Cancel",
  "common.close": "Close",
  "common.copy": "Copy",
  "common.copyLink": "Copy link",
  "common.delete": "Delete",
  "common.done": "Done",
  "common.downloadDocx": "Download (.docx)",
  "common.edit": "Edit",
  "common.export": "Export",
  "common.exportDocx": "Microsoft Word (.docx)",
  "common.exportMarkdown": "Markdown (.md)",
  "common.exportPdf": "PDF Document (.pdf)",
  "common.exportText": "Plain Text (.txt)",
  "common.file": "File",
  "common.findEllipsis": "Find…",
  "common.findInDocument": "Find in document",
  "common.help": "Help",
  "common.keyboardShortcuts": "Keyboard shortcuts",
  "common.matchOfTotal": "{current, number} of {total, number}",
  "common.new": "New",
  "common.nextMatch": "Next match",
  "common.noResults": "No results",
  "common.open": "Open",
  "common.openEllipsis": "Open…",
  "common.openLink": "Open link",
  "common.page": "Page",
  "common.pageNumber": "Page {page, number}",
  "common.pageOfTotal": "Page {current, number} of {total, number}",
  "common.pageOfTotalStreaming": "Page {current, number} of {total, number}…",
  "common.previousMatch": "Previous match",
  "common.printEllipsis": "Print…",
  "common.rename": "Rename",
  "common.selectAll": "Select all",
  "common.send": "Send",
  "common.theme": "Theme",
  "common.theme.dark": "Dark",
  "common.theme.label": "Theme: {theme}",
  "common.theme.light": "Light",
  "common.theme.system": "System",
  "common.tools": "Tools",
  "common.view": "View",
  "common.zoom": "Zoom",
  "common.zoom.actualSize": "Zoom to 100%",
  "common.zoom.fitPage": "Fit page",
  "common.zoom.fitWidth": "Fit width",
  "common.zoom.in": "Zoom in",
  "common.zoom.out": "Zoom out",
  "viewer.about.description":
    "F-Office draws the pages of DOCX files as Word lays them out, in your browser. The file that you open stays in this browser.",
  "viewer.advanced.description":
    "Target: which Word the layout copies. Not ready yet: this setting exists only for testing.",
  "viewer.advanced.menu": "Advanced settings…",
  "viewer.advanced.target": "Target",
  "viewer.advanced.title": "Advanced settings",
  "viewer.canvas.addNote": "Add a note for agents",
  "viewer.canvas.addNoteTitle": "Add a note for agents (Ctrl+Alt+M)",
  "viewer.canvas.cancelNote": "Cancel the note",
  "viewer.canvas.clearSelection": "Clear the selection",
  "viewer.canvas.clearTitle": "Clear (Escape)",
  "viewer.canvas.closeFindBar": "Close the find bar",
  "viewer.canvas.closeFindTitle": "Close (Escape)",
  "viewer.canvas.copied": "Copied",
  "viewer.canvas.copyAddress": "Copy the file and address",
  "viewer.canvas.dropToOpen": "Drop the file to open it",
  "viewer.canvas.layingOut": "Laying out the document",
  "viewer.canvas.loadingProgress": "Document loading progress",
  "viewer.canvas.nextMatchTitle": "Next match (Enter)",
  "viewer.canvas.noteForAgents": "Note for agents",
  "viewer.canvas.notePlaceholder": "Tell the agent what to change here",
  "viewer.canvas.noteText": "Note text",
  "viewer.canvas.previousMatchTitle": "Previous match (Shift+Enter)",
  "viewer.compareWithWord": "Compare with Word",
  "viewer.compareWithWordEllipsis": "Compare with Word…",
  "viewer.error.newProblem": "The new document could not be made",
  "viewer.error.openProblem": "The file cannot be opened",
  "viewer.error.renameProblem": "The new name was not saved",
  "viewer.fidelity.allMatched": "All fonts matched",
  "viewer.fidelity.allMatchedDescription":
    "All document fonts matched natively or with verified metric stand-ins.",
  "viewer.fidelity.allMatchedTitle": "All fonts matched — click for details",
  "viewer.fidelity.approxLayout": "Approximate layout",
  "viewer.fidelity.ariaLabel": "Document fidelity: {label}",
  "viewer.fidelity.close": "Close document fidelity",
  "viewer.fidelity.colDocumentFont": "Document font",
  "viewer.fidelity.colMatch": "Match",
  "viewer.fidelity.colRenderedWith": "Rendered with",
  "viewer.fidelity.defaultFont": "Default font",
  "viewer.fidelity.fallbackFonts":
    "{count, plural, =1 {1 fallback font} other {# fallback fonts}}",
  "viewer.fidelity.fontsHeading": "Fonts",
  "viewer.fidelity.looksDifferent": "Looks different from Word?",
  "viewer.fidelity.match.exactStandIn": "Exact layout",
  "viewer.fidelity.match.fallback": "Fallback",
  "viewer.fidelity.match.metricStandIn": "Metric match",
  "viewer.fidelity.match.missing": "Missing",
  "viewer.fidelity.match.native": "Native",
  "viewer.fidelity.match.otherVersion": "Other version",
  "viewer.fidelity.match.widths": "Approximate match",
  "viewer.fidelity.missingCharsHeading": "Missing characters",
  "viewer.fidelity.missingCount": "{count, number} missing",
  "viewer.fidelity.missingGlyphs": "Missing glyphs",
  "viewer.fidelity.noFontRequests": "No font requests recorded.",
  "viewer.fidelity.notesTitle": "Document rendering notes — click for details",
  "viewer.fidelity.otherNotesHeading": "Other render notes",
  "viewer.fidelity.renderNotes":
    "{count, plural, =1 {1 render note} other {# render notes}}",
  "viewer.fidelity.substitutedFonts":
    "{count, plural, =1 {1 substituted font} other {# substituted fonts}}",
  "viewer.fidelity.title": "Document Fidelity",
  "viewer.fidelity.unknownFont": "Unknown font",
  "viewer.fonts.documentFonts": "Document fonts…",
  "viewer.fonts.installed": "Installed fonts",
  "viewer.fonts.installedFallbackNote":
    "The installed fonts cannot be read ({reason}), so the pages use the open fonts.",
  "viewer.fonts.menu": "Fonts",
  "viewer.fonts.open": "Open fonts",
  "viewer.hud.goToPage": "Go to page",
  "viewer.hud.pageAria":
    "Page {current, number} of {total, number}. Click to enter a page number",
  "viewer.hud.pageOfSuffix": "of {total, number}",
  "viewer.hud.pageTitle": "Click to jump to a page",
  "viewer.hud.zoomAria": "Zoom {percent, number}%. Click to enter a zoom level",
  "viewer.hud.zoomPercentage": "Zoom percentage",
  "viewer.hud.zoomTitle": "Click to set zoom",
  "viewer.markup.all": "All Markup",
  "viewer.markup.allDesc":
    "Inline insertions, deletions, and comment highlights",
  "viewer.markup.aria": "Markup mode: {label}",
  "viewer.markup.label": "Markup mode",
  "viewer.markup.no": "No Markup",
  "viewer.markup.noDesc": "Clean final text with all changes applied",
  "viewer.markup.original": "Original",
  "viewer.markup.originalDesc": "Pre-redline text before tracked changes",
  "viewer.markup.simple": "Simple Markup",
  "viewer.markup.simpleDesc": "Final text with left-margin change bars",
  "viewer.menus.aria": "Menus",
  "viewer.openDocxButton": "Open a DOCX file",
  "viewer.outline.empty": "This document has no headings.",
  "viewer.outline.hide": "Hide outline",
  "viewer.outline.show": "Show outline",
  "viewer.outline.title": "Outline",
  "viewer.pageMenu.aria": "Page",
  "viewer.pageMenu.openCommand": "Open the page menu",
  "viewer.report.affectedPages": "Affected pages (optional)",
  "viewer.report.affectedPlaceholder": "e.g. 1 or 2-4",
  "viewer.report.description":
    "Upload {name} to Fidelity Check to compare its pages against Microsoft Word. Uploaded files auto-delete after 30 days and can be deleted immediately at any time.",
  "viewer.report.noteLabel": "What looks different? (optional)",
  "viewer.report.notePlaceholder":
    "Describe the line break, table, or spacing difference…",
  "viewer.report.openCheck": "Open Fidelity Check",
  "viewer.report.privateOption":
    "Private (only accessible with your private manage key)",
  "viewer.report.publicLinkOption":
    "Public link (anyone with the link sees page images, never the .docx)",
  "viewer.report.startedDescription":
    "Microsoft Word is rendering {name} for comparison. Open your check page if a new tab did not open automatically.",
  "viewer.report.startedTitle": "Fidelity Check started",
  "viewer.report.title": "Compare with Microsoft Word",
  "viewer.report.uploading": "Uploading…",
  "viewer.report.visibility": "Visibility",
  "viewer.review.accept": "Accept",
  "viewer.review.acceptAll": "Accept all",
  "viewer.review.acceptChangeAria": "Accept change {id}",
  "viewer.review.allAuthors": "All authors",
  "viewer.review.changes": "Changes",
  "viewer.review.closePanel": "Close review panel",
  "viewer.review.comments": "Comments",
  "viewer.review.counts":
    "{revisions, plural, =1 {1 change} other {# changes}} · {comments, plural, =1 {1 comment} other {# comments}}",
  "viewer.review.deleteCommentAria": "Delete comment {id}",
  "viewer.review.deleteReplyAria": "Delete reply {id}",
  "viewer.review.documentGroup": "Document",
  "viewer.review.empty": "No tracked changes or comments in this document.",
  "viewer.review.emptyFiltered": "No review items match the active filters.",
  "viewer.review.filterAuthor": "Filter by author",
  "viewer.review.filterItems": "Filter review items",
  "viewer.review.hidePanel": "Hide review panel",
  "viewer.review.kind.delete": "Deleted",
  "viewer.review.kind.formatChange": "Formatting",
  "viewer.review.kind.insert": "Inserted",
  "viewer.review.kind.moveFrom": "Moved from",
  "viewer.review.kind.moveTo": "Moved to",
  "viewer.review.kind.other": "Change",
  "viewer.review.kind.paragraphDelete": "Paragraph deleted",
  "viewer.review.kind.paragraphInsert": "Paragraph inserted",
  "viewer.review.kind.rowDelete": "Row deleted",
  "viewer.review.kind.rowInsert": "Row inserted",
  "viewer.review.panelAria": "Review panel",
  "viewer.review.reject": "Reject",
  "viewer.review.rejectAll": "Reject all",
  "viewer.review.rejectChangeAria": "Reject change {id}",
  "viewer.review.reopen": "Reopen",
  "viewer.review.reopenCommentAria": "Reopen comment {id}",
  "viewer.review.reply": "Reply",
  "viewer.review.replyAria": "Reply to comment {id}",
  "viewer.review.replyPlaceholder": "Write a reply…",
  "viewer.review.replyTextAria": "Reply text for comment {id}",
  "viewer.review.resetFilters": "Reset filters",
  "viewer.review.resolve": "Resolve",
  "viewer.review.resolveCommentAria": "Resolve comment {id}",
  "viewer.review.resolved": "Resolved",
  "viewer.review.showPanel": "Show review panel",
  "viewer.review.title": "Review",
  "viewer.review.unknownAuthor": "Unknown author",
  "viewer.search.close": "Close search",
  "viewer.shortcuts.clearOrClose": "Clear the selection or close the search",
  "viewer.shortcuts.description":
    "Click the pages first, so that the keys of the text reach the document.",
  "viewer.shortcuts.followLink": "Follow a link",
  "viewer.shortcuts.nextPrevMatch": "Next and previous match in the search",
  "viewer.shortcuts.scroll": "Scroll",
  "viewer.shortcuts.startOrEnd": "Go to the start or the end",
  "viewer.start.blankDocument": "Blank document",
  "viewer.start.openOrDrop": "Open a DOCX file or drop it here",
  "viewer.start.staysInBrowser": "The file stays in this browser.",
  "viewer.status.downloading": "Downloading…",
  "viewer.status.exportingMarkdown": "Exporting Markdown…",
  "viewer.status.exportingText": "Exporting plain text…",
  "viewer.status.opening": "Opening…",
  "viewer.status.preparingPages": "Preparing the pages…",
} as const satisfies PartialMessages);

export type DocsReactMessageKey = keyof typeof DOCS_REACT_ENGLISH_MESSAGES;

export interface DocsI18nValue {
  readonly locale: string;
  readonly dir: "ltr" | "rtl";
  readonly messages: PartialMessages | undefined;
  readonly t: Translate<DocsReactMessageKey>;
  readonly formatDate: (date: string | null) => string | null;
}

function makeDateFormatter(
  locale: string,
): (date: string | null) => string | null {
  return (date) => {
    if (!date) return null;
    const parsed = new Date(date);
    if (Number.isNaN(parsed.getTime())) {
      return date;
    }
    try {
      return parsed.toLocaleDateString(locale, {
        month: "short",
        day: "numeric",
        year: "numeric",
      });
    } catch {
      return parsed.toLocaleDateString("en", {
        month: "short",
        day: "numeric",
        year: "numeric",
      });
    }
  };
}

function buildI18nValue(
  locale: string,
  messages: PartialMessages | undefined,
): DocsI18nValue {
  const safeLocale = locale || "en";
  return {
    locale: safeLocale,
    dir: localeDirection(safeLocale),
    messages,
    t: createTranslator<DocsReactMessageKey>(
      safeLocale,
      messages ?? {},
      DOCS_REACT_ENGLISH_MESSAGES,
    ),
    formatDate: makeDateFormatter(safeLocale),
  };
}

const DEFAULT_I18N: DocsI18nValue = buildI18nValue("en", undefined);

const DocsI18nContext = createContext<DocsI18nValue>(DEFAULT_I18N);

export interface DocsI18nProviderProps {
  /** BCP-47 UI locale (drives `Intl` formatting and `dir`; defaults to `"en"`). */
  readonly locale?: string | undefined;
  /** Partial message catalog overrides (falls back to built-in English defaults). */
  readonly messages?: PartialMessages | undefined;
  readonly children: ReactNode;
}

/**
 * Provides UI localization (`locale`, `dir`, `messages`, `t`) to all `@f-office/docs-react`
 * and `@f-office/app` components without bundling non-English catalogs.
 */
export function DocsI18nProvider({
  locale,
  messages,
  children,
}: DocsI18nProviderProps) {
  const parent = use(DocsI18nContext);
  const resolvedLocale = locale ?? parent.locale;
  const resolvedMessages = useMemo<PartialMessages | undefined>(() => {
    if (!parent.messages) return messages;
    if (!messages) return parent.messages;
    return { ...parent.messages, ...messages };
  }, [parent.messages, messages]);

  const value = useMemo(
    () => buildI18nValue(resolvedLocale, resolvedMessages),
    [resolvedLocale, resolvedMessages],
  );

  return <DocsI18nContext value={value}>{children}</DocsI18nContext>;
}

/** Reads the active UI locale, direction, and translator from {@link DocsI18nProvider}. */
export function useDocsI18n(): DocsI18nValue {
  return use(DocsI18nContext);
}
