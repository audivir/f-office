import { LocalHttpDocumentBackend, type BackendDocMeta } from "@f-office/docs/backend";
import type { HighlightItem } from "@f-office/docs";
import {
  DocsI18nProvider,
  HttpDocumentCanvas,
  loadTheme,
  PortalThemeContext,
  saveTheme,
  type HttpCanvasDocument,
  type Theme,
} from "@f-office/docs-react/http";
import type { PartialMessages } from "@f-office/locales";
import { useCallback, useEffect, useMemo, useRef, useState, type DragEvent } from "react";
import { CompareView } from "./components/CompareView.js";
import { useDelayedFlag, useMediaQuery, useViewportWidth } from "./components/hooks.js";
import { NotesPane } from "./components/NotesPane.js";
import { TopBar } from "./components/TopBar.js";
import { useDocRoute } from "./components/use-doc-route.js";
import {
  BootView,
  ConnectDialog,
  ConnectionBanner,
  LinkLostOverlay,
  QuickOpenDialog,
  ToastViewport,
  WelcomeView,
} from "./components/WelcomeAndDialogs.js";
import { RailRevealButton, WorkspaceRail } from "./components/WorkspaceRail.js";
import { useAppI18n } from "./i18n.js";
import { createWorkspaceApi, workspaceApi as defaultWorkspaceApi } from "./store/api.js";
import { eventStore as defaultEventStore, LocalEventStore, useStoreSnapshot } from "./store/event-store.js";
import type { DocState, Signal } from "./store/types.js";
import { docHref, neighbourDoc } from "./utils/doc-route.js";
import { canDock, NOTES_WIDTH, parseRailWidth } from "./utils/layout.js";
import {
  delayToasts,
  editActor,
  editToast,
  editToastKey,
  findToast,
  nextExpiry,
  plainToast,
  pruneToasts,
  toastLevel,
  upsertToast,
  type EditEvent,
  type ToastAction,
  type ToastItem,
} from "./utils/toasts.js";

const THEME_KEY = "f-office-local:theme";
const RAIL_KEY = "f-office-local:rail-open";
const RAIL_WIDTH_KEY = "f-office-local:rail-width";
/** The rail docks beside the canvas from this width; below it, it is a drawer. */
const RAIL_DOCK_QUERY = "(min-width: 1024px)";
/** The banner shows only after the server stayed silent this long; short drops stay quiet. */
const BANNER_DELAY_MS = 10_000;
/** How long the Undo badge stays in the agent color after an edit. */
const UNDO_PULSE_MS = 2_400;
/** The pulse length when a signal gives none. */
const DEFAULT_PULSE_MS = 2_400;

function readStorage(key: string): string | null {
  try {
    return window.localStorage.getItem(key);
  } catch {
    return null;
  }
}

function writeStorage(key: string, value: string): void {
  try {
    window.localStorage.setItem(key, value);
  } catch {
    // A page without storage keeps its choices for the session only.
  }
}

function loadInitialRailOpen(): boolean {
  if (typeof window.matchMedia === "function" && !window.matchMedia(RAIL_DOCK_QUERY).matches) {
    return false;
  }
  return readStorage(RAIL_KEY) !== "false";
}

function toCanvasDocument(doc: DocState): HttpCanvasDocument {
  const status =
    doc.status === "loading" || doc.status === "error" || doc.status === "missing"
      ? doc.status
      : "ready";
  return {
    docId: doc.doc_id,
    name: doc.name,
    rev: doc.rev,
    status,
    error: doc.error,
    pages: doc.pages,
    selection: doc.selection
      ? {
          addresses: doc.selection.addresses,
          textPreview: doc.selection.text_preview,
        }
      : null,
  };
}

function errorText(error: unknown, fallback: string): string {
  return error instanceof Error && error.message ? error.message : fallback;
}

export interface FOfficeAppProps {
  /** Base URL of the `foffice serve` backend (default `""` same-origin). */
  readonly baseUrl?: string;
  /** BCP-47 UI locale (drives `Intl` formatting and `dir`; defaults to `"en"`). */
  readonly locale?: string;
  /** Partial UI message overrides (falls back to built-in English defaults). */
  readonly messages?: PartialMessages;
}

export function FOfficeApp({ baseUrl = "", locale, messages }: FOfficeAppProps = {}) {
  return (
    <DocsI18nProvider locale={locale} messages={messages}>
      <FOfficeAppInner baseUrl={baseUrl} />
    </DocsI18nProvider>
  );
}

function FOfficeAppInner({ baseUrl }: { readonly baseUrl: string }) {
  const { dir, t } = useAppI18n();
  const eventStore = useMemo(
    () => (baseUrl ? new LocalEventStore(baseUrl) : defaultEventStore),
    [baseUrl],
  );
  const workspaceApi = useMemo(
    () => (baseUrl ? createWorkspaceApi(baseUrl) : defaultWorkspaceApi),
    [baseUrl],
  );
  const backend = useMemo(() => new LocalHttpDocumentBackend(baseUrl), [baseUrl]);
  const { state, connection } = useStoreSnapshot(eventStore);

  useEffect(() => {
    if (!baseUrl) {
      return;
    }
    eventStore.start();
    return () => eventStore.stop();
  }, [baseUrl, eventStore]);

  const railDocked = useMediaQuery(RAIL_DOCK_QUERY);
  const viewportWidth = useViewportWidth();

  const [theme, setTheme] = useState<Theme>(() => loadTheme(undefined, THEME_KEY));
  const [railOpen, setRailOpen] = useState<boolean>(loadInitialRailOpen);
  const [railWidth, setRailWidth] = useState(() => parseRailWidth(readStorage(RAIL_WIDTH_KEY)));
  const [notesOpen, setNotesOpen] = useState(false);
  const [quickOpen, setQuickOpen] = useState(false);
  const [connectOpen, setConnectOpen] = useState(false);
  const [searchOpen, setSearchOpen] = useState(false);
  const [composerOpen, setComposerOpen] = useState(false);
  const [zoom, setZoom] = useState(1.0);
  const [currentPage, setCurrentPage] = useState(1);
  const [canvasScrolled, setCanvasScrolled] = useState(false);
  const [undoBusy, setUndoBusy] = useState(false);
  const [pulseUndo, setPulseUndo] = useState(false);

  const [docMeta, setDocMeta] = useState<BackendDocMeta | null>(null);
  const [pulseHighlights, setPulseHighlights] = useState<readonly HighlightItem[]>([]);
  const [editBars, setEditBars] = useState<readonly HighlightItem[]>([]);
  const [pulseKey, setPulseKey] = useState(0);
  const [pulseDurationMs, setPulseDurationMs] = useState(DEFAULT_PULSE_MS);
  const [scrollRequest, setScrollRequest] = useState<{ page: number; seq: number } | null>(null);

  const [toasts, setToasts] = useState<readonly ToastItem[]>([]);
  const [toastsPaused, setToastsPaused] = useState(false);
  const toastSeq = useRef(0);
  const pausedAt = useRef<number | null>(null);
  const pulseTimer = useRef<number | undefined>(undefined);
  const undoPulseTimer = useRef<number | undefined>(undefined);
  const unreadBefore = useRef<ReadonlySet<string>>(new Set());
  const railCollapseRef = useRef<HTMLButtonElement | null>(null);
  const railRevealRef = useRef<HTMLButtonElement | null>(null);

  const nextToastId = useCallback(() => {
    toastSeq.current += 1;
    return `t-${String(toastSeq.current)}`;
  }, []);

  const showToast = useCallback(
    (input: Parameters<typeof plainToast>[0]) => {
      const toast = plainToast(input, Date.now(), nextToastId());
      setToasts((prev) => upsertToast(prev, toast));
    },
    [nextToastId],
  );

  const handleOpenError = useCallback(
    (_docId: string, error: unknown) => {
      showToast({
        level: "error",
        title: errorText(error, t("app.error.openFailed")),
      });
    },
    [showToast, t],
  );

  const { shownDocId, opening, showDoc, isLead } = useDocRoute({
    state,
    workspaceApi,
    onOpenError: handleOpenError,
  });

  const activeDocId = shownDocId;
  const activeDoc = activeDocId && state ? (state.docs[activeDocId] ?? null) : null;
  const agents = useMemo(() => (state ? Object.values(state.agents) : []), [state]);
  const comparing = Boolean(activeDoc?.pinned);
  const showBanner = useDelayedFlag(connection === "reconnecting", BANNER_DELAY_MS);
  const notesDocked = canDock(viewportWidth - (railDocked && railOpen ? railWidth : 0), NOTES_WIDTH);

  // ---- Toasts -------------------------------------------------------------------------------

  const dismissToast = useCallback((id: string) => {
    setToasts((prev) => prev.filter((toast) => toast.id !== id));
  }, []);

  const handleToastPause = useCallback((paused: boolean) => {
    if (paused) {
      pausedAt.current ??= Date.now();
    } else if (pausedAt.current !== null) {
      const pausedFor = Date.now() - pausedAt.current;
      pausedAt.current = null;
      setToasts((prev) => delayToasts(prev, pausedFor));
    }
    setToastsPaused(paused);
  }, []);

  // One timer for the toast that closes first; none while the pointer or focus holds them.
  useEffect(() => {
    if (toastsPaused) {
      return;
    }
    const at = nextExpiry(toasts);
    if (at === null) {
      return;
    }
    const timer = window.setTimeout(
      () =>
        setToasts((prev) => {
          const next = pruneToasts(prev, Date.now());
          return next.length === prev.length ? prev : next;
        }),
      Math.max(0, at - Date.now()) + 16,
    );
    return () => window.clearTimeout(timer);
  }, [toasts, toastsPaused]);

  // ---- Persistence --------------------------------------------------------------------------

  useEffect(() => {
    document.title = activeDoc ? `${activeDoc.name} — F-Office` : "F-Office";
  }, [activeDoc]);

  useEffect(() => {
    saveTheme(theme, undefined, THEME_KEY);
  }, [theme]);

  useEffect(() => {
    const timer = window.setTimeout(() => writeStorage(RAIL_WIDTH_KEY, String(railWidth)), 200);
    return () => window.clearTimeout(timer);
  }, [railWidth]);

  // The drawer closes when the window narrows; the docked rail comes back as the person left it.
  useEffect(() => {
    setRailOpen(railDocked ? readStorage(RAIL_KEY) !== "false" : false);
  }, [railDocked]);

  /** Opens or closes the rail; only the docked rail's choice is kept. */
  const setRail = useCallback(
    (open: boolean) => {
      setRailOpen(open);
      if (railDocked) {
        writeStorage(RAIL_KEY, String(open));
      }
    },
    [railDocked],
  );
  const toggleRail = useCallback(() => setRail(!railOpen), [railOpen, setRail]);

  // ---- Document data ------------------------------------------------------------------------

  useEffect(() => {
    if (!activeDoc || activeDoc.status !== "ready") {
      setDocMeta(null);
      return;
    }
    const controller = new AbortController();
    backend
      .loadMeta(activeDoc.doc_id, controller.signal)
      .then((meta) => setDocMeta(meta))
      .catch(() => {});
    return () => controller.abort();
  }, [backend, activeDoc?.doc_id, activeDoc?.rev, activeDoc?.status]);

  // ---- Edit pulse ---------------------------------------------------------------------------

  /** Plays the pulse over `items` and keeps them as the edit bars. */
  const playPulse = useCallback((items: readonly HighlightItem[], durationMs: number) => {
    setEditBars(items);
    setPulseHighlights(items);
    setPulseDurationMs(durationMs);
    setPulseKey((key) => key + 1);
    window.clearTimeout(pulseTimer.current);
    pulseTimer.current = window.setTimeout(() => setPulseHighlights([]), durationMs);
  }, []);

  const replayPulse = useCallback(() => {
    if (editBars.length > 0) {
      playPulse(editBars, pulseDurationMs);
    }
  }, [editBars, playPulse, pulseDurationMs]);

  useEffect(
    () => () => {
      window.clearTimeout(pulseTimer.current);
      window.clearTimeout(undoPulseTimer.current);
    },
    [],
  );

  // A new tab starts clean. A tab that changed in the background replays its last change once.
  useEffect(() => {
    window.clearTimeout(pulseTimer.current);
    setPulseHighlights([]);
    setEditBars([]);
    setCurrentPage(1);
    setComposerOpen(false);
    if (!activeDocId) {
      return;
    }
    const doc = eventStore.getSnapshot().state?.docs[activeDocId];
    const change = doc?.last_change;
    const wasUnread = unreadBefore.current.has(activeDocId) || Boolean(doc?.unread_update);
    if (!doc || !change || !wasUnread || change.changed_addresses.length === 0) {
      return;
    }
    let cancelled = false;
    backend
      .resolveHighlights(activeDocId, change.changed_addresses, "agent-edit")
      .then((items) => {
        if (!cancelled && items.length > 0) {
          playPulse(items, DEFAULT_PULSE_MS);
        }
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [activeDocId, backend, playPulse]);

  // Declared after the effect above, so that it reads the flags of the snapshot before this one.
  useEffect(() => {
    const unread = new Set<string>();
    for (const doc of Object.values(state?.docs ?? {})) {
      if (doc.unread_update) {
        unread.add(doc.doc_id);
      }
    }
    unreadBefore.current = unread;
  }, [state]);

  // ---- Server signals -----------------------------------------------------------------------

  useEffect(() => {
    return eventStore.onSignal((signal: Signal) => {
      const snapshot = eventStore.getSnapshot().state;
      if (signal.kind === "highlight") {
        if (signal.doc_id !== activeDocId) {
          return;
        }
        backend
          .resolveHighlights(signal.doc_id, signal.addresses, "agent-edit")
          .then((items) => {
            playPulse(items, signal.duration_ms || DEFAULT_PULSE_MS);
            setPulseUndo(true);
            window.clearTimeout(undoPulseTimer.current);
            undoPulseTimer.current = window.setTimeout(() => setPulseUndo(false), UNDO_PULSE_MS);
          })
          .catch(() => {});
      } else if (signal.kind === "focus") {
        if (signal.doc_id === activeDocId || isLead()) {
          if (signal.doc_id !== activeDocId) {
            showDoc(signal.doc_id);
          }
          if (signal.page) {
            setScrollRequest({ page: signal.page, seq: Date.now() });
          }
        }
      } else {
        const level = toastLevel(signal.level);
        // Edits of a background document make no toast: the sidebar dot tells it.
        if (level === "info" && signal.doc_id !== null && signal.doc_id !== activeDocId) {
          return;
        }
        const doc = signal.doc_id && snapshot ? snapshot.docs[signal.doc_id] : undefined;
        const change = doc?.last_change;
        const now = Date.now();
        const id = nextToastId();
        if (level === "info" && doc && change && snapshot) {
          const edit: EditEvent = {
            docId: doc.doc_id,
            docName: doc.name,
            source: change.source,
            summary: change.summary || signal.message,
            actor: editActor(change, Object.values(snapshot.agents), doc.doc_id),
          };
          setToasts((prev) => upsertToast(prev, editToast(findToast(prev, editToastKey(edit)), edit, now, id)));
        } else {
          setToasts((prev) =>
            upsertToast(prev, plainToast({ level, title: signal.message, docId: signal.doc_id }, now, id)),
          );
        }
      }
    });
  }, [activeDocId, backend, isLead, nextToastId, playPulse, showDoc]);

  // ---- Commands -----------------------------------------------------------------------------

  const runHistory = useCallback(
    async (kind: "undo" | "redo", docId: string) => {
      setUndoBusy(true);
      try {
        await (kind === "undo" ? workspaceApi.undo(docId) : workspaceApi.redo(docId));
      } catch (error) {
        showToast({
          level: "error",
          title: errorText(error, kind === "undo" ? t("app.error.undoFailed") : t("app.error.redoFailed")),
          docId,
        });
      } finally {
        setUndoBusy(false);
      }
    },
    [showToast, t],
  );

  const handleUndo = useCallback(() => {
    if (activeDoc && !undoBusy && activeDoc.undo.length > 0) {
      void runHistory("undo", activeDoc.doc_id);
    }
  }, [activeDoc, runHistory, undoBusy]);

  const handleRedo = useCallback(() => {
    if (activeDoc && !undoBusy && activeDoc.redo.length > 0) {
      void runHistory("redo", activeDoc.doc_id);
    }
  }, [activeDoc, runHistory, undoBusy]);

  const startCompare = useCallback(
    (docId: string) => {
      const doc = eventStore.getSnapshot().state?.docs[docId];
      const before = doc?.undo[0];
      if (!before) {
        return;
      }
      showDoc(docId);
      void workspaceApi.pinRev(docId, before.rev).catch(() => {});
    },
    [eventStore, showDoc, workspaceApi],
  );

  const handleToggleCompare = useCallback(() => {
    if (!activeDoc) {
      return;
    }
    if (activeDoc.pinned) {
      void workspaceApi.pinRev(activeDoc.doc_id, null).catch(() => {});
    } else {
      startCompare(activeDoc.doc_id);
    }
  }, [activeDoc, startCompare, workspaceApi]);

  const handleToastAction = useCallback(
    (toast: ToastItem, action: ToastAction) => {
      const docId = toast.docId;
      if (!docId) {
        return;
      }
      if (action === "compare") {
        startCompare(docId);
      } else if (!undoBusy) {
        void runHistory(action, docId);
      }
    },
    [runHistory, startCompare, undoBusy],
  );

  const showFromRail = useCallback(
    (docId: string) => {
      showDoc(docId);
      if (!railDocked) {
        setRailOpen(false);
      }
    },
    [railDocked, showDoc],
  );

  const clearSelection = useCallback(() => {
    if (activeDoc?.selection?.addresses.length) {
      void workspaceApi.updateSelection(activeDoc.doc_id, currentPage, [], null).catch(() => {});
    }
  }, [activeDoc, currentPage]);

  // ---- Keys ---------------------------------------------------------------------------------

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      const target = event.target as HTMLElement | null;
      const inField =
        target !== null &&
        (target.tagName === "INPUT" ||
          target.tagName === "TEXTAREA" ||
          target.tagName === "SELECT" ||
          target.isContentEditable);
      const mod = event.metaKey || event.ctrlKey;
      const key = event.key.toLowerCase();

      if (mod && key === "o") {
        event.preventDefault();
        setQuickOpen(true);
        return;
      }
      if (mod && event.key === "\\") {
        event.preventDefault();
        toggleRail();
        return;
      }
      if (mod && key === "f" && activeDoc) {
        event.preventDefault();
        setSearchOpen(true);
        return;
      }
      if (inField) {
        return;
      }
      if (mod && event.altKey && event.code === "KeyM" && activeDoc?.selection?.addresses.length) {
        event.preventDefault();
        setComposerOpen(true);
        return;
      }
      if (mod && !event.shiftKey && key === "z" && activeDoc?.undo.length) {
        event.preventDefault();
        handleUndo();
        return;
      }
      if (((mod && event.shiftKey && key === "z") || (mod && key === "y")) && activeDoc?.redo.length) {
        event.preventDefault();
        handleRedo();
        return;
      }
      if (event.altKey && event.code === "KeyW" && activeDoc) {
        event.preventDefault();
        void workspaceApi.closeDoc(activeDoc.doc_id).catch(() => {});
        return;
      }
      if (event.altKey && event.code === "KeyC" && activeDoc && (activeDoc.undo.length > 0 || activeDoc.pinned)) {
        event.preventDefault();
        handleToggleCompare();
        return;
      }
      if (event.altKey && event.code === "KeyN" && activeDoc) {
        event.preventDefault();
        setNotesOpen((open) => !open);
        return;
      }
      if (mod && (event.key === "=" || event.key === "+" || event.code === "NumpadAdd") && activeDoc) {
        event.preventDefault();
        setZoom((z) => Math.min(2.5, Number((z + 0.1).toFixed(2))));
        return;
      }
      if (mod && (event.key === "-" || event.key === "_" || event.code === "NumpadSubtract") && activeDoc) {
        event.preventDefault();
        setZoom((z) => Math.max(0.5, Number((z - 0.1).toFixed(2))));
        return;
      }
      if (mod && (event.key === "0" || event.code === "Numpad0") && activeDoc) {
        event.preventDefault();
        setZoom(1);
        return;
      }
      const order = state?.workspace.tab_order ?? [];
      if (event.altKey && (event.code === "BracketLeft" || event.code === "BracketRight")) {
        const next = neighbourDoc(order, activeDocId, event.code === "BracketRight" ? 1 : -1);
        if (next) {
          event.preventDefault();
          showDoc(next);
        }
        return;
      }
      const digit = /^Digit([1-9])$/.exec(event.code);
      if (event.altKey && !mod && digit) {
        const next = order[Number(digit[1]) - 1];
        if (next) {
          event.preventDefault();
          showDoc(next);
        }
        return;
      }
      if (event.key === "Escape") {
        if (quickOpen) {
          setQuickOpen(false);
        } else if (connectOpen) {
          setConnectOpen(false);
        } else if (composerOpen) {
          setComposerOpen(false);
        } else if (searchOpen) {
          setSearchOpen(false);
        } else if (!railDocked && railOpen) {
          setRailOpen(false);
        } else if (notesOpen && !notesDocked) {
          setNotesOpen(false);
        } else if (comparing && activeDoc) {
          void workspaceApi.pinRev(activeDoc.doc_id, null).catch(() => {});
        } else {
          clearSelection();
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [
    activeDoc,
    activeDocId,
    clearSelection,
    comparing,
    composerOpen,
    connectOpen,
    handleRedo,
    handleToggleCompare,
    handleUndo,
    notesDocked,
    notesOpen,
    quickOpen,
    railDocked,
    railOpen,
    searchOpen,
    showDoc,
    state,
    toggleRail,
  ]);

  const handleDrop = (event: DragEvent) => {
    event.preventDefault();
    if (event.dataTransfer.files.length > 0) {
      showToast({
        level: "warning",
        title: t("app.dropWarning"),
      });
    }
  };

  const openConnect = () => setConnectOpen(true);
  const openQuickOpen = () => setQuickOpen(true);
  const canvasDoc = useMemo(() => (activeDoc ? toCanvasDocument(activeDoc) : null), [activeDoc]);
  const hrefForDoc = useCallback((docId: string) => docHref(window.location, docId, state), [state]);

  return (
    <PortalThemeContext.Provider value={theme}>
      <div
        dir={dir}
        data-f-office-theme={theme}
        onDragOver={(event) => event.preventDefault()}
        onDrop={handleDrop}
        className="f-office-docs-root flex h-full w-full flex-col bg-background text-foreground"
      >
        <TopBar
          server={state?.server ?? null}
          activeDoc={activeDoc}
          docs={state?.docs ?? {}}
          docMeta={docMeta}
          agents={agents}
          connection={connection}
          elevated={canvasScrolled && !comparing}
          notesOpen={notesOpen}
          comparing={comparing}
          onToggleNotes={() => setNotesOpen((open) => !open)}
          onToggleCompare={handleToggleCompare}
          onUndo={handleUndo}
          onRedo={handleRedo}
          undoBusy={undoBusy}
          pulseUndo={pulseUndo}
          onOpenConnect={openConnect}
          onToggleSearch={() => setSearchOpen((open) => !open)}
          searchOpen={searchOpen}
          theme={theme}
          onThemeChange={setTheme}
          onActivateDoc={showDoc}
          downloadUrl={activeDoc ? backend.downloadUrl(activeDoc.doc_id) : null}
          exportPdfUrl={activeDoc ? backend.exportUrl(activeDoc.doc_id, "pdf") : null}
          exportMdUrl={activeDoc ? backend.exportUrl(activeDoc.doc_id, "md") : null}
        />

      <div className="relative flex min-h-0 flex-1">
        <WorkspaceRail
          open={railOpen}
          docked={railDocked}
          width={railWidth}
          onWidthChange={setRailWidth}
          onClose={() => {
            setRail(false);
            window.requestAnimationFrame(() => railRevealRef.current?.focus());
          }}
          collapseRef={railCollapseRef}
          folders={state?.folders ?? {}}
          recent={state?.workspace.recent ?? []}
          docs={state?.docs ?? {}}
          openOrder={state?.workspace.tab_order ?? []}
          currentDocId={activeDocId}
          agents={agents}
          server={state?.server ?? null}
          connection={connection}
          hrefFor={hrefForDoc}
          onShowDoc={showFromRail}
          onCloseDoc={(id) => void workspaceApi.closeDoc(id).catch(() => {})}
          onReorderOpen={(order) => void workspaceApi.reorderTabs(order).catch(() => {})}
          onQuickOpen={openQuickOpen}
          onMountFolder={async (path) => {
            await workspaceApi.mountFolder(path);
          }}
          onUnmountFolder={(folderId) => void workspaceApi.unmountFolder(folderId).catch(() => {})}
          onRemoveRecent={(docId) => void workspaceApi.removeRecent(docId).catch(() => {})}
          onOpenConnect={openConnect}
        />

        <div className="relative flex min-h-0 min-w-0 flex-1 flex-col">
          {!railOpen ? (
            <RailRevealButton
              ref={railRevealRef}
              onOpen={() => {
                setRail(true);
                window.requestAnimationFrame(() => railCollapseRef.current?.focus());
              }}
            />
          ) : null}

          <ConnectionBanner show={showBanner} onRetry={() => eventStore.reconnectNow()} />

          <div className="relative flex min-h-0 flex-1">
            {connection === "auth-lost" ? (
              <LinkLostOverlay />
            ) : !state || opening ? (
              <BootView />
            ) : !activeDoc ? (
              <WelcomeView
                server={state.server}
                agents={agents}
                recent={state.workspace.recent}
                onOpenRecent={showDoc}
                onQuickOpen={openQuickOpen}
              />
            ) : comparing ? (
              <CompareView
                doc={activeDoc}
                backend={backend}
                zoom={zoom}
                onZoomChange={setZoom}
                onSelectPinnedRev={(rev) => void workspaceApi.pinRev(activeDoc.doc_id, rev).catch(() => {})}
                onRestoreRev={(rev) => void workspaceApi.restoreRev(activeDoc.doc_id, rev).catch(() => {})}
                onExit={() => void workspaceApi.pinRev(activeDoc.doc_id, null).catch(() => {})}
              />
            ) : canvasDoc ? (
              <HttpDocumentCanvas
                doc={canvasDoc}
                backend={backend}
                zoom={zoom}
                currentPage={currentPage}
                onZoomChange={setZoom}
                hasAgent={agents.length > 0}
                searchOpen={searchOpen}
                onCloseSearch={() => setSearchOpen(false)}
                onCurrentPageChange={setCurrentPage}
                onScrolledChange={setCanvasScrolled}
                onSelectBlock={(page, addresses, preview) =>
                  void workspaceApi.updateSelection(canvasDoc.docId, page, addresses, preview).catch(() => {})
                }
                onClearSelection={clearSelection}
                onAddAnnotation={async (addresses, note) => {
                  await workspaceApi.addAnnotation(canvasDoc.docId, addresses, note);
                  setNotesOpen(true);
                }}
                onReloadDoc={() => void workspaceApi.reloadDoc(canvasDoc.docId).catch(() => {})}
                onCloseDoc={() => void workspaceApi.closeDoc(canvasDoc.docId).catch(() => {})}
                activePulseHighlights={pulseHighlights}
                persistentEditBars={editBars}
                pulseKey={pulseKey}
                pulseDurationMs={pulseDurationMs}
                onReplayPulse={replayPulse}
                composerOpen={composerOpen}
                onComposerOpenChange={setComposerOpen}
                scrollToPageRequest={scrollRequest}
              />
            ) : null}

            {activeDoc ? (
              <NotesPane
                open={notesOpen}
                docked={notesDocked}
                annotations={activeDoc.annotations}
                onClose={() => setNotesOpen(false)}
                onDelete={(annId) => void workspaceApi.deleteAnnotation(activeDoc.doc_id, annId).catch(() => {})}
                onJumpToAddress={(address) => {
                  void backend
                    .resolveHighlights(activeDoc.doc_id, [address], "note")
                    .then((items) => {
                      const first = items[0];
                      if (first) {
                        setScrollRequest({ page: first.page + 1, seq: Date.now() });
                      }
                    })
                    .catch(() => {});
                }}
              />
            ) : null}
          </div>
        </div>
      </div>

      <QuickOpenDialog
        open={quickOpen}
        folders={state?.folders ?? {}}
        recent={state?.workspace.recent ?? []}
        onClose={() => setQuickOpen(false)}
        onOpenDocId={(id, focus) => {
          if (focus) {
            showDoc(id);
          } else {
            void workspaceApi.openDocId(id, false).catch(() => {});
          }
        }}
        onOpenPath={async (path) => {
          const { doc_id } = await workspaceApi.openPath(path, true);
          showDoc(doc_id);
        }}
      />

      <ConnectDialog
        open={connectOpen}
        server={state?.server ?? null}
        agents={agents}
        onClose={() => setConnectOpen(false)}
      />

      <ToastViewport
        toasts={toasts}
        onDismiss={dismissToast}
        onAction={handleToastAction}
        onPauseChange={handleToastPause}
      />
      </div>
    </PortalThemeContext.Provider>
  );
}

export const App = FOfficeApp;
