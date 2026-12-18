import { MinusIcon, PlusIcon } from "lucide-react";
import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type SyntheticEvent,
} from "react";
import { useDocsI18n } from "./i18n.js";
import { cn } from "./ui/utils.js";

const HUD_IDLE_MS = 2_600;
const ZOOM_MIN = 0.5;
const ZOOM_MAX = 2.5;
const ZOOM_QUICK_PRESETS = [0.75, 1, 1.25, 1.5] as const;

export interface PageHudProps {
  /** 1-based current page number. */
  readonly currentPage: number;
  readonly pageCount: number;
  /** Shifts down when the find bar occupies the top-right corner. */
  readonly offsetTop?: boolean;
  readonly onJumpToPage: (page1Based: number) => void;
}

/**
 * Transient top-right page indicator: hidden at rest, appears when the person moves across pages,
 * fades out after a few seconds (staying open while hovered/focused), and turns into a manual
 * page-number input on click.
 */
export function PageHud({
  currentPage,
  pageCount,
  offsetTop = false,
  onJumpToPage,
}: PageHudProps) {
  const { t } = useDocsI18n();
  const [visible, setVisible] = useState(false);
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState("");
  const hoveredRef = useRef(false);
  const prevPageRef = useRef(currentPage);
  const timerRef = useRef<number | undefined>(undefined);

  const scheduleHide = useCallback(() => {
    window.clearTimeout(timerRef.current);
    timerRef.current = window.setTimeout(() => {
      if (!hoveredRef.current) {
        setVisible(false);
      }
    }, HUD_IDLE_MS);
  }, []);

  useEffect(() => {
    if (pageCount <= 1) {
      return;
    }
    if (prevPageRef.current === currentPage) {
      return;
    }
    prevPageRef.current = currentPage;
    const showTimer = window.setTimeout(() => {
      setVisible(true);
      scheduleHide();
    }, 0);
    return () => window.clearTimeout(showTimer);
  }, [currentPage, pageCount, scheduleHide]);

  useEffect(() => () => window.clearTimeout(timerRef.current), []);

  if (pageCount <= 1 || (!visible && !editing)) {
    return null;
  }

  const commitPage = (event: SyntheticEvent) => {
    event.preventDefault();
    const parsed = Number.parseInt(draft.trim(), 10);
    if (Number.isFinite(parsed)) {
      const clamped = Math.min(pageCount, Math.max(1, parsed));
      onJumpToPage(clamped);
    }
    setEditing(false);
    scheduleHide();
  };

  return (
    <div
      data-testid="page-hud"
      onMouseEnter={() => {
        hoveredRef.current = true;
        window.clearTimeout(timerRef.current);
      }}
      onMouseLeave={() => {
        hoveredRef.current = false;
        if (!editing) {
          scheduleHide();
        }
      }}
      className={cn(
        "absolute right-4 z-20 flex h-8 items-center rounded-full border border-border bg-card/95 px-3 text-xs font-medium text-foreground shadow-sm backdrop-blur-sm transition-opacity duration-200 animate-pop-in",
        offsetTop ? "top-16" : "top-3",
      )}
    >
      {editing ? (
        <form onSubmit={commitPage} className="flex items-center gap-1.5">
          <span className="text-muted-foreground">{t("common.page")}</span>
          <input
            type="text"
            inputMode="numeric"
            autoFocus
            value={draft}
            onChange={(event) => setDraft(event.target.value)}
            onBlur={() => {
              setEditing(false);
              scheduleHide();
            }}
            onKeyDown={(event) => {
              if (event.key === "Escape") {
                event.preventDefault();
                event.stopPropagation();
                setEditing(false);
                scheduleHide();
              }
            }}
            aria-label={t("viewer.hud.goToPage")}
            className="w-10 rounded border border-border bg-background px-1.5 py-0.5 text-center text-xs tabular-nums text-foreground focus:outline-2 focus:outline-ring"
          />
          <span className="tabular-nums text-muted-foreground">
            {t("viewer.hud.pageOfSuffix", { total: pageCount })}
          </span>
        </form>
      ) : (
        <button
          type="button"
          onClick={() => {
            window.clearTimeout(timerRef.current);
            setDraft(String(currentPage));
            setEditing(true);
          }}
          title={t("viewer.hud.pageTitle")}
          aria-label={t("viewer.hud.pageAria", {
            current: currentPage,
            total: pageCount,
          })}
          className="cursor-pointer tabular-nums text-foreground focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
        >
          {t("common.pageOfTotal", { current: currentPage, total: pageCount })}
        </button>
      )}
    </div>
  );
}

export interface ZoomHudProps {
  readonly zoom: number;
  /** Shifts above the selection chip when a selection is visible at the bottom. */
  readonly offsetBottom?: boolean;
  readonly onZoomChange: (zoom: number) => void;
}

/**
 * Transient bottom zoom pill: hidden at rest, appears when the person zooms, fades out after a
 * few seconds (staying open while hovered/focused), and opens manual zoom input/presets on click.
 */
export function ZoomHud({
  zoom,
  offsetBottom = false,
  onZoomChange,
}: ZoomHudProps) {
  const { t } = useDocsI18n();
  const [visible, setVisible] = useState(false);
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState("");
  const hoveredRef = useRef(false);
  const prevZoomRef = useRef(zoom);
  const timerRef = useRef<number | undefined>(undefined);

  const scheduleHide = useCallback(() => {
    window.clearTimeout(timerRef.current);
    timerRef.current = window.setTimeout(() => {
      if (!hoveredRef.current) {
        setVisible(false);
      }
    }, HUD_IDLE_MS);
  }, []);

  useEffect(() => {
    if (Math.abs(prevZoomRef.current - zoom) < 0.001) {
      return;
    }
    prevZoomRef.current = zoom;
    const showTimer = window.setTimeout(() => {
      setVisible(true);
      scheduleHide();
    }, 0);
    return () => window.clearTimeout(showTimer);
  }, [zoom, scheduleHide]);

  useEffect(() => () => window.clearTimeout(timerRef.current), []);

  if (!visible && !editing) {
    return null;
  }

  const percent = Math.round(zoom * 100);
  const applyPercent = (pct: number) => {
    const next = Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, pct / 100));
    const rounded = Number(next.toFixed(2));
    setDraft(String(Math.round(rounded * 100)));
    onZoomChange(rounded);
  };

  const commitZoom = (event: SyntheticEvent) => {
    event.preventDefault();
    const parsed = Number.parseFloat(draft.replace("%", "").trim());
    if (Number.isFinite(parsed) && parsed > 0) {
      applyPercent(parsed);
    }
    setEditing(false);
    scheduleHide();
  };

  return (
    <div
      data-testid="zoom-hud"
      onMouseEnter={() => {
        hoveredRef.current = true;
        window.clearTimeout(timerRef.current);
      }}
      onMouseLeave={() => {
        hoveredRef.current = false;
        if (!editing) {
          scheduleHide();
        }
      }}
      className={cn(
        "absolute left-1/2 z-20 flex h-8 -translate-x-1/2 items-center gap-1 rounded-full border border-border bg-card/95 px-2 text-xs font-medium text-foreground shadow-sm backdrop-blur-sm transition-opacity duration-200 animate-pop-in",
        offsetBottom ? "bottom-14" : "bottom-3",
      )}
    >
      {editing ? (
        <form
          onSubmit={commitZoom}
          onBlur={(event) => {
            if (!event.currentTarget.contains(event.relatedTarget)) {
              setEditing(false);
              scheduleHide();
            }
          }}
          className="flex items-center gap-1"
        >
          <button
            type="button"
            onClick={() => applyPercent(percent - 10)}
            aria-label={t("common.zoom.out")}
            className="inline-flex size-6 items-center justify-center rounded-full text-muted-foreground hover:bg-accent hover:text-foreground"
          >
            <MinusIcon className="size-3.5" aria-hidden="true" />
          </button>
          <input
            type="text"
            inputMode="numeric"
            autoFocus
            value={draft}
            onChange={(event) => setDraft(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Escape") {
                event.preventDefault();
                event.stopPropagation();
                setEditing(false);
                scheduleHide();
              }
            }}
            aria-label={t("viewer.hud.zoomPercentage")}
            className="w-12 rounded border border-border bg-background px-1.5 py-0.5 text-center text-xs tabular-nums text-foreground focus:outline-2 focus:outline-ring"
          />
          <span className="text-muted-foreground">%</span>
          <button
            type="button"
            onClick={() => applyPercent(percent + 10)}
            aria-label={t("common.zoom.in")}
            className="inline-flex size-6 items-center justify-center rounded-full text-muted-foreground hover:bg-accent hover:text-foreground"
          >
            <PlusIcon className="size-3.5" aria-hidden="true" />
          </button>
          <span aria-hidden="true" className="mx-0.5 h-4 w-px bg-border" />
          {ZOOM_QUICK_PRESETS.map((preset) => (
            <button
              key={preset}
              type="button"
              onClick={() => {
                onZoomChange(preset);
                setEditing(false);
                scheduleHide();
              }}
              className={cn(
                "rounded-full px-1.5 py-0.5 text-[11px] tabular-nums transition-colors hover:bg-accent",
                Math.abs(zoom - preset) < 0.01
                  ? "bg-accent text-foreground"
                  : "text-muted-foreground",
              )}
            >
              {Math.round(preset * 100)}%
            </button>
          ))}
        </form>
      ) : (
        <button
          type="button"
          onClick={() => {
            window.clearTimeout(timerRef.current);
            setDraft(String(percent));
            setEditing(true);
          }}
          title={t("viewer.hud.zoomTitle")}
          aria-label={t("viewer.hud.zoomAria", { percent })}
          className="cursor-pointer px-1.5 tabular-nums text-foreground focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
        >
          {percent}%
        </button>
      )}
    </div>
  );
}
