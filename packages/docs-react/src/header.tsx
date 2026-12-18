import { ListIcon, MessageSquareDiffIcon } from "lucide-react";
import { DocsMark } from "./brand.js";
import { zoomOptions } from "./chrome.js";
import { PageControls, ThemeButton } from "./controls.js";
import { DocsName } from "./doc-name.js";
import { useDocs } from "./docs-provider.js";
import { DocsFidelityPill } from "./fidelity.js";
import { MarkupModeSwitcher } from "./markup-mode-switcher.js";
import { DocsMenuBar } from "./menus.js";
import { useDocsI18n } from "./i18n.js";
import { cn } from "./ui/utils.js";

export { DocsMark } from "./brand.js";

/** Mobile outline toggle button shown when a document is open and the outline panel is closed. */
export function DocsOutlineButton({ className }: { className?: string }) {
  const { t } = useDocsI18n();
  const { state, calls } = useDocs();
  if (state.name === null || state.outline) {
    return null;
  }
  const showOutline = t("viewer.outline.show");
  return (
    <button
      type="button"
      className={cn(
        "grid size-10 shrink-0 place-items-center rounded-full text-muted-foreground hover:bg-accent focus-visible:outline-2 focus-visible:outline-ring sm:hidden",
        className,
      )}
      aria-label={showOutline}
      title={showOutline}
      onClick={() => {
        calls.setOutline(true);
      }}
    >
      <ListIcon className="size-5" />
    </button>
  );
}

/**
 * The open doc's name ({@link DocsName}, which renames it in place where the rename is on) +
 * {@link DocsFidelityPill} + {@link DocsMenuBar}, bound to {@link useDocs}.
 */
export function DocsTitle({
  fallback = "F-Office Docs",
  className,
}: {
  fallback?: string;
  className?: string;
}) {
  const { state } = useDocs();
  return (
    <div className={cn("min-w-0 flex-1", className)}>
      <div className="flex min-w-0 items-center gap-2">
        {state.name === null ? (
          <h1 className="truncate text-lg leading-6">{fallback}</h1>
        ) : (
          <DocsName />
        )}
        <DocsFidelityPill />
      </div>
      <DocsMenuBar />
    </div>
  );
}

/** Compact page indicator and zoom dropdown shown at medium+ viewports when a document is open. */
export function DocsPageControls({ className }: { className?: string }) {
  const { t } = useDocsI18n();
  const { state, calls } = useDocs();
  if (state.name === null) {
    return null;
  }
  return (
    <PageControls
      currentPage={state.page + 1}
      pageCount={state.pageCount}
      layoutComplete={state.layoutComplete}
      zoomValue={state.zoom}
      zoomOptions={zoomOptions(state.zoomSteps, state.zoom, {
        fitWidth: t("common.zoom.fitWidth"),
        fitPage: t("common.zoom.fitPage"),
      })}
      onZoomChange={(value) => {
        calls.setZoom(value);
      }}
      {...(className ? { className } : {})}
    />
  );
}

/** Cycles between System, Light, and Dark theme via {@link useDocs}. */
export function DocsThemeButton({ className }: { className?: string }) {
  const { state, calls } = useDocs();
  return (
    <ThemeButton
      theme={state.theme}
      onThemeChange={(next) => {
        calls.setTheme(next);
      }}
      {...(className ? { className } : {})}
    />
  );
}

/** Primary button triggering the local DOCX file picker via {@link useDocs}: a text button of the
 * header, 36 pixels high with 12 pixels at each side. */
export function DocsOpenButton({ className }: { className?: string }) {
  const { t } = useDocsI18n();
  const { calls } = useDocs();
  const openDocx = t("viewer.openDocxButton");
  return (
    <button
      type="button"
      className={cn(
        "h-9 shrink-0 rounded-full bg-primary px-3 text-sm font-medium text-primary-foreground hover:opacity-90 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring",
        className,
      )}
      aria-label={openDocx}
      onClick={() => {
        calls.run("open");
      }}
    >
      <span className="hidden sm:inline">{openDocx}</span>
      <span className="sm:hidden">{t("common.open")}</span>
    </button>
  );
}

/** Markup mode dropdown shown when `review.enabled` is true and a document is open. */
export function DocsMarkupModeSwitcher({ className }: { className?: string }) {
  const { state, review } = useDocs();
  if (!review.enabled || state.name === null) {
    return null;
  }
  return (
    <MarkupModeSwitcher
      value={review.markupMode}
      onChange={review.setMarkupMode}
      disabled={review.busy}
      {...(className ? { className } : {})}
    />
  );
}

/** Toggle button for the opt-in review sidebar when `review.enabled` is true and a document is open. */
export function DocsReviewButton({ className }: { className?: string }) {
  const { t } = useDocsI18n();
  const { state, review } = useDocs();
  if (!review.enabled || state.name === null) {
    return null;
  }
  const count = review.revisions.length + review.comments.length;
  const toggleLabel = review.open
    ? t("viewer.review.hidePanel")
    : t("viewer.review.showPanel");
  return (
    <button
      type="button"
      aria-pressed={review.open}
      aria-label={toggleLabel}
      title={toggleLabel}
      onClick={() => {
        review.setOpen(!review.open);
      }}
      className={cn(
        "inline-flex h-8 shrink-0 items-center gap-1.5 rounded-md border border-border px-2.5 text-sm text-foreground transition-colors hover:bg-accent focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring",
        review.open && "bg-accent",
        className,
      )}
    >
      <MessageSquareDiffIcon className="size-4 shrink-0" aria-hidden="true" />
      <span>{t("viewer.review.title")}</span>
      {count > 0 ? (
        <span className="rounded-full bg-muted px-1.5 text-xs tabular-nums text-muted-foreground">
          {count}
        </span>
      ) : null}
    </button>
  );
}

/**
 * Default Google Docs-style header assembled from the composable primitives.
 * Hosts wanting custom navigation or branding can render their own `<header>` inside
 * {@link DocsProvider} using {@link DocsOutlineButton}, {@link DocsTitle}, {@link DocsThemeButton},
 * and {@link DocsOpenButton}. Page and zoom controls appear as transient HUDs inside
 * {@link DocsCanvas} (matching the local app); {@link DocsPageControls} remains exported for hosts
 * that explicitly want static header controls.
 */
export function DocsHeader({ className }: { className?: string }) {
  return (
    <header
      className={cn(
        "flex h-16 shrink-0 items-center gap-2 px-3 sm:gap-3 sm:px-4",
        className,
      )}
    >
      <DocsMark className="shrink-0" />
      <DocsOutlineButton />
      <DocsTitle />
      <DocsMarkupModeSwitcher />
      <DocsReviewButton />
      <DocsThemeButton />
      <DocsOpenButton />
    </header>
  );
}
