import type { DocumentBackend } from "@f-office/docs/backend";
import { CrispPageImage, useAnchoredZoom, useDebouncedDpi, ZoomHud } from "@f-office/docs-react/http";
import { ArrowDownIcon, ArrowLeftRightIcon, ChevronsLeftRightIcon, RotateCcwIcon, XIcon } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { useAppI18n } from "../i18n.js";
import type { DocState } from "../store/types.js";
import { formatClock, revisionLabel } from "../utils/format.js";
import { sliderValueForKey } from "../utils/layout.js";
import { cx, FOCUS_RING, GHOST_BUTTON, ROUND_BUTTON_XS, roundButton, ToolbarDivider } from "./ui.js";

const CSS_PX_PER_PT = 96 / 72;

interface CompareViewProps {
  readonly doc: DocState;
  readonly backend: DocumentBackend;
  readonly zoom: number;
  readonly onZoomChange: (zoom: number) => void;
  readonly onSelectPinnedRev: (rev: string) => void;
  readonly onRestoreRev: (rev: string) => void;
  readonly onExit: () => void;
}

/** The page under the viewport's middle, measured against the view's own box. */
interface PageFrame {
  readonly left: number;
  readonly width: number;
}

/**
 * The compare view: on each page the pinned revision lies under the current one, and one split
 * line at the same fraction of every page shows the earlier revision on its left and the current
 * one on its right. One knob, fixed at the middle of the viewport, drags the line or moves it by
 * keys; a press on a page moves the line there.
 */
export function CompareView({
  doc,
  backend,
  zoom,
  onZoomChange,
  onSelectPinnedRev,
  onRestoreRev,
  onExit,
}: CompareViewProps) {
  const { t } = useAppI18n();
  const rootRef = useRef<HTMLDivElement | null>(null);
  const scrollerRef = useRef<HTMLDivElement | null>(null);
  const pageRefs = useRef<Map<number, HTMLDivElement>>(new Map());
  const [fraction, setFraction] = useState(0.5);
  const [swapped, setSwapped] = useState(false);
  const [frame, setFrame] = useState<PageFrame | null>(null);
  const [dragging, setDragging] = useState(false);
  const [nextChange, setNextChange] = useState(0);

  const pinned = doc.pinned;
  const pinnedRev = pinned?.rev ?? doc.undo[0]?.rev ?? doc.rev;
  const pinnedPages = pinned?.page_count ?? doc.page_count;
  const maxPages = Math.max(doc.page_count, pinnedPages);
  const renderDpi = useDebouncedDpi(zoom, `${doc.doc_id}:${doc.rev}:${pinnedRev}`);
  const { refreshCenterAnchor } = useAnchoredZoom({
    scrollerRef,
    pageRefs,
    zoom,
    onZoomChange,
    pageCount: maxPages,
  });
  const percent = Math.round(fraction * 100);
  const beforeLabel = t("app.compare.before");
  const afterLabel = t("app.compare.after");
  const leftLabel = swapped ? afterLabel : beforeLabel;
  const rightLabel = swapped ? beforeLabel : afterLabel;

  // The last change's pages (counted from 1) are the changed pages when the pin is the revision
  // just before it.
  const changedPages =
    doc.last_change && pinned && doc.undo[0]?.rev === pinned.rev ? doc.last_change.changed_pages : [];

  const measure = useCallback(() => {
    const root = rootRef.current;
    const scroller = scrollerRef.current;
    if (!root || !scroller) {
      return;
    }
    const rootBox = root.getBoundingClientRect();
    const scrollBox = scroller.getBoundingClientRect();
    const middle = scrollBox.top + scrollBox.height / 2;
    let best: DOMRect | null = null;
    let bestDistance = Number.POSITIVE_INFINITY;
    for (const element of pageRefs.current.values()) {
      const box = element.getBoundingClientRect();
      const distance = middle < box.top ? box.top - middle : middle > box.bottom ? middle - box.bottom : 0;
      if (distance < bestDistance) {
        bestDistance = distance;
        best = box;
      }
    }
    if (best === null) {
      return;
    }
    const next = { left: best.left - rootBox.left, width: best.width };
    setFrame((prev) =>
      prev && Math.abs(prev.left - next.left) < 0.5 && Math.abs(prev.width - next.width) < 0.5 ? prev : next,
    );
  }, []);

  useLayoutEffect(() => {
    measure();
  }, [measure, zoom, maxPages]);

  useEffect(() => {
    const root = rootRef.current;
    if (!root || typeof ResizeObserver === "undefined") {
      return;
    }
    const observer = new ResizeObserver(measure);
    observer.observe(root);
    return () => observer.disconnect();
  }, [measure]);

  const fractionAt = (clientX: number, box: { left: number; width: number }) =>
    Math.min(1, Math.max(0, (clientX - box.left) / box.width));

  const fractionFromKnob = (clientX: number): number | null => {
    const root = rootRef.current;
    if (!root || !frame || frame.width <= 0) {
      return null;
    }
    const rootLeft = root.getBoundingClientRect().left;
    return fractionAt(clientX, { left: rootLeft + frame.left, width: frame.width });
  };

  const showNextChange = () => {
    if (changedPages.length === 0) {
      return;
    }
    const index = nextChange % changedPages.length;
    const page = changedPages[index];
    if (page !== undefined) {
      pageRefs.current.get(page)?.scrollIntoView({ behavior: "smooth", block: "start" });
    }
    setNextChange(index + 1);
  };

  const knobLeft = frame ? frame.left + fraction * frame.width : null;

  return (
    <div
      ref={rootRef}
      id="doc-canvas"
      role="tabpanel"
      aria-labelledby={`doc-tab-button-${doc.doc_id}`}
      data-testid="compare-view"
      className="relative flex min-h-0 min-w-0 flex-1 flex-col bg-background"
    >
      <div
        role="toolbar"
        aria-label={t("app.compare.toolbar")}
        className="absolute left-1/2 top-3 z-30 flex h-9 max-w-[calc(100%-1.5rem)] -translate-x-1/2 items-center gap-0.5 rounded-full border border-border bg-card pl-3 pr-1 text-sm shadow-sm animate-pop-in"
      >
        <span className="shrink-0 text-xs text-muted-foreground">{beforeLabel}</span>
        <select
          aria-label={t("app.compare.earlierSelect")}
          value={pinnedRev}
          onChange={(event) => onSelectPinnedRev(event.target.value)}
          className={cx(
            "h-7 min-w-0 max-w-[min(18rem,40vw)] truncate rounded-full bg-transparent px-2 text-sm text-foreground transition-colors hover:bg-accent",
            FOCUS_RING,
          )}
        >
          {doc.undo.map((entry) => (
            <option key={entry.rev} value={entry.rev}>
              {revisionLabel(entry)}
            </option>
          ))}
          {pinned && !doc.undo.some((entry) => entry.rev === pinned.rev) ? (
            <option value={pinned.rev}>
              {[formatClock(pinned.at), pinned.summary].filter((part) => part.length > 0).join(" · ")}
            </option>
          ) : null}
        </select>
        <ToolbarDivider />
        <button
          type="button"
          onClick={() => setSwapped((value) => !value)}
          aria-pressed={swapped}
          title={t("app.compare.swap")}
          aria-label={t("app.compare.swap")}
          className={roundButton("size-7", swapped)}
        >
          <ArrowLeftRightIcon className="size-3.5" aria-hidden="true" />
        </button>
        {changedPages.length > 0 ? (
          <button type="button" onClick={showNextChange} className={cx(GHOST_BUTTON, "max-sm:hidden")}>
            <ArrowDownIcon className="size-3.5" aria-hidden="true" />
            {t("app.compare.nextChange")}
          </button>
        ) : null}
        <button
          type="button"
          onClick={() => onRestoreRev(pinnedRev)}
          title={t("app.compare.restoreTitle")}
          className={GHOST_BUTTON}
        >
          <RotateCcwIcon className="size-3.5" aria-hidden="true" />
          {t("app.compare.restore")}
        </button>
        <button
          type="button"
          onClick={onExit}
          title={t("app.compare.leaveTitle")}
          aria-label={t("app.compare.leave")}
          className={ROUND_BUTTON_XS}
        >
          <XIcon className="size-3.5" aria-hidden="true" />
        </button>
      </div>

      <div
        ref={scrollerRef}
        onScroll={() => {
          measure();
          refreshCenterAnchor();
        }}
        className="relative min-h-0 flex-1 overflow-auto px-4 pb-8 pt-16 sm:px-6"
      >
        <div className="mx-auto flex w-max min-w-full flex-col items-center gap-4">
          {Array.from({ length: maxPages }, (_, idx) => {
            const pageNum = idx + 1;
            const size = doc.pages[idx] ?? pinned?.pages[idx] ?? { width_pt: 595, height_pt: 842 };
            const widthPx = size.width_pt * CSS_PX_PER_PT * zoom;
            const heightPx = size.height_pt * CSS_PX_PER_PT * zoom;
            const leftRev = swapped ? doc.rev : pinnedRev;
            const rightRev = swapped ? pinnedRev : doc.rev;
            const leftExists = swapped ? idx < doc.page_count : idx < pinnedPages;
            const rightExists = swapped ? idx < pinnedPages : idx < doc.page_count;
            const changed = changedPages.includes(pageNum);

            return (
              <div
                key={`cmp-${String(pageNum)}`}
                ref={(element) => {
                  if (element) {
                    pageRefs.current.set(pageNum, element);
                  } else {
                    pageRefs.current.delete(pageNum);
                  }
                }}
                style={{ width: `${String(widthPx)}px`, height: `${String(heightPx)}px` }}
                onPointerDown={(event) => {
                  if (event.button !== 0) {
                    return;
                  }
                  event.currentTarget.setPointerCapture(event.pointerId);
                  setDragging(true);
                  setFraction(fractionAt(event.clientX, event.currentTarget.getBoundingClientRect()));
                }}
                onPointerMove={(event) => {
                  if (event.currentTarget.hasPointerCapture(event.pointerId)) {
                    setFraction(fractionAt(event.clientX, event.currentTarget.getBoundingClientRect()));
                  }
                }}
                onPointerUp={() => setDragging(false)}
                onPointerCancel={() => setDragging(false)}
                className="relative shrink-0 cursor-ew-resize touch-none select-none overflow-hidden bg-white shadow-[0_0_0_1px_var(--f-office-page-line)]"
              >
                <ComparePage
                  exists={leftExists}
                  src={backend.pageImageUrl(doc.doc_id, pageNum, renderDpi, leftRev)}
                  label={leftLabel}
                  pageNum={pageNum}
                />
                <div style={{ clipPath: `inset(0 0 0 ${String(percent)}%)` }} className="absolute inset-0">
                  <ComparePage
                    exists={rightExists}
                    src={backend.pageImageUrl(doc.doc_id, pageNum, renderDpi, rightRev)}
                    label={rightLabel}
                    pageNum={pageNum}
                  />
                </div>
                <div
                  aria-hidden="true"
                  style={{ left: `${String(fraction * 100)}%`, background: "var(--f-office-paper-split)" }}
                  className="pointer-events-none absolute inset-y-0 w-0.5 -translate-x-1/2 shadow-[0_0_0_1px_rgb(255_255_255/0.55)]"
                />
                {changed ? (
                  <span
                    title={t("app.compare.changedTitle")}
                    className="pointer-events-none absolute bottom-2 right-2 inline-flex items-center gap-1 rounded-full border border-border bg-card/95 px-2 py-0.5 text-[11px] font-medium text-foreground shadow-sm"
                  >
                    <span aria-hidden="true" className="size-1.5 rounded-full bg-primary" />
                    {t("app.compare.changed")}
                  </span>
                ) : null}
              </div>
            );
          })}
        </div>
      </div>

      {frame ? (
        <>
          <span
            aria-hidden="true"
            style={{ left: frame.left + 12 }}
            className={cx(
              "pointer-events-none absolute top-[76px] z-10 rounded-full border border-border bg-card/95 px-2 py-0.5 text-xs font-medium text-foreground shadow-sm transition-opacity duration-150",
              fraction < 0.14 && "opacity-0",
            )}
          >
            {leftLabel}
          </span>
          <span
            aria-hidden="true"
            style={{ left: frame.left + frame.width - 12 }}
            className={cx(
              "pointer-events-none absolute top-[76px] z-10 -translate-x-full rounded-full border border-border bg-card/95 px-2 py-0.5 text-xs font-medium text-foreground shadow-sm transition-opacity duration-150",
              fraction > 0.86 && "opacity-0",
            )}
          >
            {rightLabel}
          </span>
        </>
      ) : null}

      {knobLeft !== null ? (
        <button
          type="button"
          role="slider"
          aria-label={t("app.compare.dividerAria")}
          aria-orientation="horizontal"
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={percent}
          aria-valuetext={t("app.compare.dividerValue", { percent, label: leftLabel })}
          style={{ left: knobLeft }}
          onPointerDown={(event) => {
            if (event.button !== 0) {
              return;
            }
            event.preventDefault();
            event.currentTarget.setPointerCapture(event.pointerId);
            event.currentTarget.focus();
            setDragging(true);
          }}
          onPointerMove={(event) => {
            if (!event.currentTarget.hasPointerCapture(event.pointerId)) {
              return;
            }
            const next = fractionFromKnob(event.clientX);
            if (next !== null) {
              setFraction(next);
            }
          }}
          onPointerUp={() => setDragging(false)}
          onPointerCancel={() => setDragging(false)}
          onKeyDown={(event) => {
            const next = sliderValueForKey(event.key, event.shiftKey, fraction);
            if (next !== null) {
              event.preventDefault();
              setFraction(next);
            }
          }}
          className="group absolute top-1/2 z-20 grid size-11 -translate-x-1/2 -translate-y-1/2 cursor-ew-resize touch-none place-items-center rounded-full outline-none"
        >
          <span
            className={cx(
              "grid size-7 place-items-center rounded-full border border-border bg-card text-foreground shadow-sm transition-transform duration-150 group-hover:scale-105 group-focus-visible:outline-2 group-focus-visible:outline-offset-2 group-focus-visible:outline-ring",
              dragging && "scale-95",
            )}
          >
            <ChevronsLeftRightIcon className="size-4" aria-hidden="true" />
          </span>
        </button>
      ) : null}

      <ZoomHud zoom={zoom} onZoomChange={onZoomChange} />
    </div>
  );
}

function ComparePage({
  exists,
  src,
  label,
  pageNum,
}: {
  readonly exists: boolean;
  readonly src: string;
  readonly label: string;
  readonly pageNum: number;
}) {
  const { t } = useAppI18n();
  if (!exists) {
    return (
      <div className="grid h-full w-full place-items-center bg-white text-sm text-[#5a5d68]">
        {t("app.compare.noPage", { page: pageNum })}
      </div>
    );
  }
  return <CrispPageImage src={src} alt={t("app.compare.pageAlt", { label, page: pageNum })} />;
}
