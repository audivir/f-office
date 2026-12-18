import type { BackendDocMeta } from "@f-office/docs/backend";
import {
  DocsMark,
  FidelityPill,
  ThemeButton,
  type Theme,
} from "@f-office/docs-react/http";
import {
  Columns2Icon,
  DownloadIcon,
  EllipsisIcon,
  MessageSquareTextIcon,
  Redo2Icon,
  SearchIcon,
  Undo2Icon,
} from "lucide-react";
import { useState } from "react";
import { useAppI18n } from "../i18n.js";
import type { AgentState, ConnectionStatus, DocState, ServerMeta } from "../store/types.js";
import { AgentPill } from "./AgentPill.js";
import { cx, FOCUS_RING, Popover, roundButton } from "./ui.js";

interface TopBarProps {
  readonly server: ServerMeta | null;
  readonly activeDoc: DocState | null;
  readonly docs: Readonly<Record<string, DocState>>;
  readonly docMeta: BackendDocMeta | null;
  readonly agents: readonly AgentState[];
  readonly connection: ConnectionStatus;
  readonly elevated: boolean;
  readonly notesOpen: boolean;
  readonly comparing: boolean;
  readonly onToggleNotes: () => void;
  readonly onToggleCompare: () => void;
  readonly onUndo: () => void;
  readonly onRedo: () => void;
  readonly undoBusy: boolean;
  readonly pulseUndo: boolean;
  readonly onOpenConnect: () => void;
  readonly onToggleSearch: () => void;
  readonly searchOpen: boolean;
  readonly theme: Theme;
  readonly onThemeChange: (next: Theme) => void;
  readonly onActivateDoc: (docId: string) => void;
  readonly downloadUrl: string | null;
  readonly exportPdfUrl: string | null;
  readonly exportMdUrl: string | null;
}

/**
 * Google Docs-faithful 64px header: `DocsMark` stays anchored first on the far left (never
 * overshadowed by a sidebar button), followed by the document title + `FidelityPill`, and quiet
 * right-side controls. Page count and zoom stay out of the resting header and appear transiently
 * on the canvas when scrolling or zooming.
 */
export function TopBar(props: TopBarProps) {
  const {
    server,
    activeDoc,
    docs,
    docMeta,
    agents,
    connection,
    elevated,
    notesOpen,
    comparing,
    onToggleNotes,
    onToggleCompare,
    onUndo,
    onRedo,
    undoBusy,
    pulseUndo,
    onOpenConnect,
    onToggleSearch,
    searchOpen,
    theme,
    onThemeChange,
    onActivateDoc,
    downloadUrl,
    exportPdfUrl,
    exportMdUrl,
  } = props;

  const { t } = useAppI18n();
  const [exportOpen, setExportOpen] = useState(false);
  const [moreOpen, setMoreOpen] = useState(false);

  const undoCount = activeDoc?.undo.length ?? 0;
  const redoCount = activeDoc?.redo.length ?? 0;
  const notesCount = activeDoc ? Object.keys(activeDoc.annotations).length : 0;
  const canCompare = Boolean(activeDoc && (undoCount > 0 || comparing));
  const offline = connection !== "connected";
  const missing = activeDoc?.status === "missing";
  const undoBlocked = undoCount === 0 || offline || missing || undoBusy;
  const lastSummary = activeDoc?.undo[0]?.summary ?? t("app.undo.lastEdit");
  const undoTitle = offline
    ? t("app.undo.offline")
    : missing
      ? t("app.undo.missingFile")
      : undoCount > 0
        ? t("app.undo.titleSummary", { summary: lastSummary })
        : t("app.undo.none");

  const themeName =
    theme === "light"
      ? t("viewer.theme.light")
      : theme === "dark"
        ? t("viewer.theme.dark")
        : t("viewer.theme.system");
  const themeLabel = t("viewer.theme.button", { theme: themeName });

  const exportLinks = [
    { href: downloadUrl, label: t("app.export.downloadDocx") },
    { href: exportPdfUrl, label: t("app.export.pdf") },
    { href: exportMdUrl, label: t("app.export.markdown") },
  ].filter((link): link is { href: string; label: string } => link.href !== null);

  return (
    <header
      className={cx(
        "flex h-16 shrink-0 items-center gap-2 border-b bg-background px-3 transition-colors duration-200 sm:gap-3 sm:px-4",
        elevated ? "border-border" : "border-transparent",
      )}
    >
      <DocsMark />

      <div className="flex min-w-0 flex-1 items-center gap-2">
        <h1 className="min-w-0 truncate text-lg leading-6 text-foreground">
          {activeDoc ? activeDoc.name : "F-Office"}
        </h1>
        {activeDoc?.dir_label ? (
          <span
            className="hidden min-w-0 max-w-[35%] shrink truncate text-sm text-muted-foreground lg:inline"
            title={activeDoc.dir_label}
          >
            {activeDoc.dir_label}
          </span>
        ) : null}
        {activeDoc && activeDoc.status === "ready" && docMeta ? (
          <FidelityPill report={docMeta.fidelity} />
        ) : null}
      </div>

      <div className="flex shrink-0 items-center gap-1 sm:gap-1.5">
        <AgentPill
          agents={agents}
          docs={docs}
          activeDocId={activeDoc?.doc_id ?? null}
          connection={connection}
          server={server}
          onOpenConnect={onOpenConnect}
          onActivateDoc={onActivateDoc}
        />

        {activeDoc ? (
          <div className="flex items-center">
            <button
              type="button"
              data-testid="undo-button"
              disabled={undoBlocked}
              aria-busy={undoBusy || undefined}
              onClick={onUndo}
              title={undoTitle}
              aria-label={t("app.undo.aria", { count: undoCount })}
              className={cx(
                "inline-flex h-8 items-center gap-1.5 rounded-full px-2.5 text-sm text-muted-foreground transition-colors duration-150 hover:bg-accent hover:text-foreground disabled:pointer-events-none disabled:opacity-40",
                FOCUS_RING,
              )}
            >
              <Undo2Icon className="size-4" aria-hidden="true" />
              <span
                className={cx(
                  "min-w-4 rounded-full px-1 text-center text-[11px] font-medium leading-4 tabular-nums transition-colors duration-300",
                  pulseUndo ? "bg-agent-soft text-primary" : "bg-muted",
                )}
              >
                {undoCount}
              </span>
            </button>
            {redoCount > 0 ? (
              <button
                type="button"
                data-testid="redo-button"
                disabled={offline || missing || undoBusy}
                onClick={onRedo}
                title={
                  activeDoc.redo[0]
                    ? t("app.redo.titleSummary", { summary: activeDoc.redo[0].summary })
                    : t("app.redo.title")
                }
                aria-label={t("app.redo.aria", { count: redoCount })}
                className={cx(
                  "grid size-8 place-items-center rounded-full text-muted-foreground transition-colors duration-150 hover:bg-accent hover:text-foreground disabled:pointer-events-none disabled:opacity-40",
                  FOCUS_RING,
                )}
              >
                <Redo2Icon className="size-4" aria-hidden="true" />
              </button>
            ) : null}
          </div>
        ) : null}

        {canCompare ? (
          <button
            type="button"
            data-testid="compare-toggle"
            onClick={onToggleCompare}
            aria-pressed={comparing}
            title={comparing ? t("app.compare.closeTitle") : t("app.compare.openTitle")}
            aria-label={comparing ? t("app.compare.close") : t("app.compare.open")}
            className={cx(roundButton("size-10", comparing), "max-sm:hidden")}
          >
            <Columns2Icon className="size-5" aria-hidden="true" />
          </button>
        ) : null}

        {activeDoc ? (
          <button
            type="button"
            data-testid="notes-toggle"
            onClick={onToggleNotes}
            aria-pressed={notesOpen}
            title={notesCount > 0 ? t("app.notes.countTitle", { count: notesCount }) : t("app.notes.title")}
            aria-label={notesCount > 0 ? t("app.notes.countAria", { count: notesCount }) : t("app.notes.label")}
            className={cx(
              "relative",
              roundButton("size-10", notesOpen),
              "max-sm:hidden",
            )}
          >
            <MessageSquareTextIcon className="size-5" aria-hidden="true" />
            {notesCount > 0 ? (
              <span className="absolute right-1 top-1 flex h-4 min-w-4 items-center justify-center rounded-full bg-primary px-1 text-[10px] font-medium leading-none tabular-nums text-primary-foreground">
                {notesCount}
              </span>
            ) : null}
          </button>
        ) : null}

        {activeDoc ? (
          <button
            type="button"
            onClick={onToggleSearch}
            aria-pressed={searchOpen}
            title={`${t("common.findInDocument")} (Ctrl+F)`}
            aria-label={t("common.findInDocument")}
            className={cx(roundButton("size-10", searchOpen), "max-sm:hidden")}
          >
            <SearchIcon className="size-5" aria-hidden="true" />
          </button>
        ) : null}

        {activeDoc && exportLinks.length > 0 ? (
          <div className="max-sm:hidden">
            <Popover
              open={exportOpen}
              onOpenChange={setExportOpen}
              label={t("app.export.menu")}
              className="w-52 p-1.5"
              trigger={
                <button
                  type="button"
                  aria-haspopup="menu"
                  aria-expanded={exportOpen}
                  title={t("app.export.menu")}
                  aria-label={t("app.export.menu")}
                  className={roundButton("size-10", exportOpen)}
                >
                  <DownloadIcon className="size-5" aria-hidden="true" />
                </button>
              }
            >
              <MenuLinks links={exportLinks} onPick={() => setExportOpen(false)} />
            </Popover>
          </div>
        ) : null}

        <ThemeButton theme={theme} onThemeChange={onThemeChange} className="max-sm:hidden" />

        <div className="sm:hidden">
          <Popover
            open={moreOpen}
            onOpenChange={setMoreOpen}
            label={t("common.more")}
            className="w-56 p-1.5"
            trigger={
              <button
                type="button"
                aria-haspopup="menu"
                aria-expanded={moreOpen}
                aria-label={t("common.more")}
                title={t("common.more")}
                className={roundButton("size-10", moreOpen)}
              >
                <EllipsisIcon className="size-5" aria-hidden="true" />
              </button>
            }
          >
            <div className="flex flex-col">
              {activeDoc ? (
                <MenuButton
                  onClick={() => {
                    setMoreOpen(false);
                    onToggleSearch();
                  }}
                >
                  {t("common.findInDocument")}
                </MenuButton>
              ) : null}
              {activeDoc ? (
                <MenuButton
                  onClick={() => {
                    setMoreOpen(false);
                    onToggleNotes();
                  }}
                >
                  {notesCount > 0 ? t("app.notes.countTitle", { count: notesCount }) : t("app.notes.label")}
                </MenuButton>
              ) : null}
              {canCompare ? (
                <MenuButton
                  onClick={() => {
                    setMoreOpen(false);
                    onToggleCompare();
                  }}
                >
                  {comparing ? t("app.compare.closeShort") : t("app.compare.openShort")}
                </MenuButton>
              ) : null}
              {activeDoc ? <MenuLinks links={exportLinks} onPick={() => setMoreOpen(false)} /> : null}
              <MenuButton
                onClick={() => {
                  onThemeChange(theme === "system" ? "light" : theme === "light" ? "dark" : "system");
                }}
              >
                {themeLabel}
              </MenuButton>
            </div>
          </Popover>
        </div>
      </div>
    </header>
  );
}

const MENU_ROW = cx(
  "flex h-8 w-full items-center rounded-lg px-3 text-left text-sm text-popover-foreground transition-colors hover:bg-accent",
  "outline-none focus-visible:bg-accent",
);

function MenuButton({ children, onClick }: { readonly children: string; readonly onClick: () => void }) {
  return (
    <button type="button" onClick={onClick} className={MENU_ROW}>
      {children}
    </button>
  );
}

function MenuLinks({
  links,
  onPick,
}: {
  readonly links: readonly { readonly href: string; readonly label: string }[];
  readonly onPick: () => void;
}) {
  return (
    <>
      {links.map((link) => (
        <a key={link.label} href={link.href} onClick={onPick} className={MENU_ROW}>
          {link.label}
        </a>
      ))}
    </>
  );
}
