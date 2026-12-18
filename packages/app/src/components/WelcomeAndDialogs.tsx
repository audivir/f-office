import {
  CircleAlertIcon,
  CornerDownLeftIcon,
  SearchIcon,
  TriangleAlertIcon,
  UnplugIcon,
  XIcon,
} from "lucide-react";
import { useEffect, useId, useMemo, useRef, useState, type ReactNode, type RefObject } from "react";
import { useAppI18n } from "../i18n.js";
import type { AgentState, FolderState, RecentEntry, ServerMeta } from "../store/types.js";
import { formatAge, formatClientName } from "../utils/disambiguate.js";
import { isApplePlatform, lastSegment, modKey } from "../utils/format.js";
import { quickOpenItems, type QuickOpenItem } from "../utils/quick-open.js";
import type { ToastAction, ToastItem } from "../utils/toasts.js";
import { DocsMark, DocsWordmark } from "@f-office/docs-react/http";
import { useDelayedFlag, useDialogFocus } from "./hooks.js";
import {
  CommandLine,
  cx,
  FOCUS_RING_INSET,
  Highlighted,
  Kbd,
  QUIET_BUTTON,
  ROUND_BUTTON_2XS,
  ROUND_BUTTON_XS,
  SECTION_HEAD,
} from "./ui.js";

const APPLE = typeof navigator !== "undefined" && isApplePlatform(navigator.userAgent);

function Section({
  title,
  aside,
  children,
}: {
  readonly title: string;
  readonly aside?: ReactNode;
  readonly children: ReactNode;
}) {
  return (
    <section aria-label={title} className="rounded-xl border border-border bg-card p-4">
      <div className="mb-3 flex items-center justify-between gap-3">
        <h2 className={SECTION_HEAD}>{title}</h2>
        {aside}
      </div>
      {children}
    </section>
  );
}

function AgentStatus({ agents }: { readonly agents: readonly AgentState[] }) {
  const { t } = useAppI18n();
  if (agents.length === 0) {
    return (
      <span className="text-xs text-muted-foreground">
        {t("app.agent.connectedStatus", { count: 0, name: "", extra: 0 })}
      </span>
    );
  }
  const first = formatClientName(agents[0]?.client_name);
  const text = t("app.agent.connectedStatus", {
    count: agents.length,
    name: first,
    extra: Math.max(0, agents.length - 1),
  });
  return (
    <span className="inline-flex min-w-0 items-center gap-1.5 text-xs text-foreground">
      <span aria-hidden="true" className="size-2 shrink-0 rounded-full bg-fidelity-exact-fg" />
      <span className="truncate">{text}</span>
    </span>
  );
}

/** How an agent reaches this server: a command that finds it, or its URL. */
function ConnectRows({ server }: { readonly server: ServerMeta | null }) {
  const { t } = useAppI18n();
  return (
    <div className="space-y-3">
      <div className="space-y-1.5">
        <p className="text-xs text-muted-foreground">{t("app.connect.commandHint")}</p>
        <CommandLine command="foffice mcp" />
        <CommandLine command="claude mcp add foffice -- foffice mcp" />
      </div>
      {server?.mcp_url ? (
        <div className="space-y-1.5">
          <p className="text-xs text-muted-foreground">{t("app.connect.urlHint")}</p>
          <CommandLine command={server.mcp_url} />
        </div>
      ) : null}
      {server?.discovery_label ? (
        <p className="text-xs text-muted-foreground">
          {t("app.connect.tokenHint", { label: server.discovery_label })}
        </p>
      ) : null}
    </div>
  );
}

/** The start view with no open document: the wordmark, quick open, and how to open files and connect agents. */
export function WelcomeView({
  server,
  agents,
  recent,
  onOpenRecent,
  onQuickOpen,
}: {
  readonly server: ServerMeta | null;
  readonly agents: readonly AgentState[];
  readonly recent: readonly RecentEntry[];
  readonly onOpenRecent: (docId: string) => void;
  readonly onQuickOpen: () => void;
}) {
  const { t } = useAppI18n();
  return (
    <div className="flex h-full min-h-0 flex-1 flex-col items-center overflow-auto p-6">
      <div className="my-auto flex w-full max-w-xl flex-col items-center gap-8 py-6">
        <DocsWordmark className="h-10 w-auto sm:h-14" />

        <div className="w-full space-y-3">
          <div className="overflow-hidden rounded-xl border border-border bg-card">
            <button
              type="button"
              onClick={onQuickOpen}
              className={cx(
                "flex h-11 w-full items-center gap-3 px-4 text-left text-sm text-muted-foreground transition-colors hover:bg-accent",
                FOCUS_RING_INSET,
              )}
            >
              <SearchIcon className="size-4 shrink-0" aria-hidden="true" />
              <span className="min-w-0 flex-1 truncate">{t("app.welcome.searchButton")}</span>
              <Kbd>{modKey("O", APPLE)}</Kbd>
            </button>
            {recent.length > 0 ? (
              <ul className="border-t border-border p-1.5">
                {recent.slice(0, 5).map((entry) => (
                  <li key={entry.doc_id}>
                    <button
                      type="button"
                      onClick={() => onOpenRecent(entry.doc_id)}
                      title={`${entry.dir_label}/${entry.name}`}
                      className={cx(
                        "flex h-9 w-full items-center gap-3 rounded-lg px-2.5 text-left text-sm transition-colors hover:bg-accent",
                        FOCUS_RING_INSET,
                      )}
                    >
                      <span className="min-w-0 flex-1 truncate text-foreground">{entry.name}</span>
                      <span className="max-w-[40%] shrink-0 truncate text-xs text-muted-foreground">
                        {entry.dir_label}
                      </span>
                      <span className="w-6 shrink-0 text-right text-xs tabular-nums text-muted-foreground">
                        {formatAge(entry.last_opened_at)}
                      </span>
                    </button>
                  </li>
                ))}
              </ul>
            ) : null}
          </div>

          <Section title={t("app.welcome.openFromTerminal")}>
            <div className="space-y-2">
              <CommandLine command="foffice open report.docx" note={t("app.welcome.noteOpenFile")} />
              <CommandLine command="foffice open ~/Documents/q4" note={t("app.welcome.noteAddFolder")} />
            </div>
          </Section>

          <Section title={t("app.welcome.connectAgent")} aside={<AgentStatus agents={agents} />}>
            <ConnectRows server={server} />
          </Section>
        </div>
      </div>
    </div>
  );
}

/** The quiet start before the first snapshot: the mark and a thin progress line. */
export function BootView() {
  const { t } = useAppI18n();
  const slow = useDelayedFlag(true, 3000);
  return (
    <div className="flex flex-1 flex-col items-center justify-center gap-5 animate-fade-in">
      <DocsMark className="size-12" />
      <div
        role="progressbar"
        aria-label={t("app.boot.connecting")}
        className="h-0.5 w-40 overflow-hidden rounded-full bg-border"
      >
        <div className="h-full w-1/3 rounded-full bg-foreground/40 animate-indeterminate" />
      </div>
      <p className={cx("h-5 text-sm text-muted-foreground transition-opacity duration-300", slow ? "opacity-100" : "opacity-0")}>
        {t("app.boot.connectingEllipsis")}
      </p>
    </div>
  );
}

function ModalFrame({
  open,
  label,
  onClose,
  placement,
  className,
  initialFocusRef,
  children,
}: {
  readonly open: boolean;
  readonly label: string;
  readonly onClose: () => void;
  readonly placement: "top" | "center";
  readonly className?: string;
  readonly initialFocusRef?: RefObject<HTMLElement | null>;
  readonly children: ReactNode;
}) {
  const panelRef = useRef<HTMLDivElement | null>(null);
  useDialogFocus(open, panelRef, initialFocusRef);
  if (!open) {
    return null;
  }
  return (
    <div
      className={cx(
        "fixed inset-0 z-50 flex justify-center bg-black/40 p-4 animate-fade-in",
        placement === "top" ? "items-start pt-[15vh]" : "items-center",
      )}
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) {
          onClose();
        }
      }}
    >
      <div
        ref={panelRef}
        role="dialog"
        aria-modal="true"
        aria-label={label}
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.preventDefault();
            event.stopPropagation();
            onClose();
          }
        }}
        className={cx(
          "relative w-full overflow-hidden rounded-xl border border-border bg-popover text-popover-foreground shadow-xl animate-rise-in",
          className,
        )}
      >
        {children}
      </div>
    </div>
  );
}

/** Quick open: files of the mounted folders, recent files and typed paths, by the keyboard. */
export function QuickOpenDialog({
  open,
  folders,
  recent,
  onClose,
  onOpenDocId,
  onOpenPath,
}: {
  readonly open: boolean;
  readonly folders: Readonly<Record<string, FolderState>>;
  readonly recent: readonly RecentEntry[];
  readonly onClose: () => void;
  readonly onOpenDocId: (docId: string, focus: boolean) => void;
  readonly onOpenPath: (path: string) => Promise<void>;
}) {
  const { t } = useAppI18n();
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const listRef = useRef<HTMLUListElement | null>(null);
  const listId = useId();

  useEffect(() => {
    if (open) {
      setQuery("");
      setActive(0);
      setError(null);
    }
  }, [open]);

  const items = useMemo(
    () =>
      quickOpenItems(query, {
        folders: Object.values(folders).map((folder) => ({ name: folder.name, files: Object.values(folder.files) })),
        recent,
      }),
    [query, folders, recent],
  );
  const activeIndex = items.length === 0 ? -1 : Math.min(active, items.length - 1);
  const activeItem = activeIndex >= 0 ? items[activeIndex] : undefined;

  useEffect(() => {
    if (activeIndex >= 0) {
      listRef.current
        ?.querySelector<HTMLElement>(`[data-index="${String(activeIndex)}"]`)
        ?.scrollIntoView?.({ block: "nearest" });
    }
  }, [activeIndex]);

  const choose = async (item: QuickOpenItem | undefined, focus: boolean) => {
    if (!item) {
      return;
    }
    if (item.kind === "path") {
      setError(null);
      try {
        await onOpenPath(item.title);
        onClose();
      } catch (cause) {
        setError(cause instanceof Error ? cause.message : t("app.quickOpen.openFailed"));
      }
      return;
    }
    onOpenDocId(item.id, focus);
    onClose();
  };

  const groupTitle = (item: QuickOpenItem) =>
    item.kind === "path"
      ? t("app.quickOpen.groupOpen")
      : item.kind === "recent"
        ? t("app.quickOpen.groupRecent")
        : t("app.quickOpen.groupFolders");

  return (
    <ModalFrame
      open={open}
      label={t("app.quickOpen.title")}
      onClose={onClose}
      placement="top"
      className="max-w-xl"
      initialFocusRef={inputRef}
    >
      <div className="flex items-center gap-3 border-b border-border px-4">
        <SearchIcon className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
        <input
          ref={inputRef}
          type="text"
          role="combobox"
          aria-expanded={items.length > 0}
          aria-controls={listId}
          aria-activedescendant={activeItem ? `${listId}-${String(activeIndex)}` : undefined}
          aria-autocomplete="list"
          value={query}
          onChange={(event) => {
            setQuery(event.target.value);
            setActive(0);
            setError(null);
          }}
          onKeyDown={(event) => {
            if (event.key === "ArrowDown") {
              event.preventDefault();
              setActive(items.length === 0 ? 0 : (activeIndex + 1) % items.length);
            } else if (event.key === "ArrowUp") {
              event.preventDefault();
              setActive(items.length === 0 ? 0 : (activeIndex - 1 + items.length) % items.length);
            } else if (event.key === "Enter") {
              event.preventDefault();
              void choose(activeItem, !(event.ctrlKey || event.metaKey));
            }
          }}
          placeholder={t("app.quickOpen.placeholder")}
          spellCheck={false}
          autoComplete="off"
          className="h-12 min-w-0 flex-1 bg-transparent text-base text-foreground placeholder:text-muted-foreground focus:outline-none"
        />
        <Kbd className="max-sm:hidden">Esc</Kbd>
      </div>

      {error ? (
        <div role="alert" className="mx-2 mt-2 rounded-lg bg-fidelity-degraded-bg px-3 py-2 text-xs text-fidelity-degraded-fg">
          {error}
        </div>
      ) : null}

      <ul ref={listRef} id={listId} role="listbox" aria-label={t("app.quickOpen.filesAria")} className="max-h-80 overflow-y-auto p-1.5">
        {items.length === 0 ? (
          <li role="none" className="px-3 py-6 text-center text-sm text-muted-foreground">
            {query.trim() ? t("app.quickOpen.noMatches") : t("app.quickOpen.empty")}
          </li>
        ) : (
          items.map((item, index) => {
            const previous = items[index - 1];
            const showGroup = previous === undefined || groupTitle(previous) !== groupTitle(item);
            const selected = index === activeIndex;
            return (
              <li key={`${item.kind}:${item.id}`} role="none">
                {showGroup ? (
                  <div
                    aria-hidden="true"
                    className={cx(
                      "px-3 pb-1 text-[11px] font-medium tracking-wide text-muted-foreground uppercase",
                      index > 0 ? "pt-3" : "pt-1",
                    )}
                  >
                    {groupTitle(item)}
                  </div>
                ) : null}
                <div
                  id={`${listId}-${String(index)}`}
                  role="option"
                  aria-selected={selected}
                  data-index={index}
                  onMouseMove={() => {
                    if (!selected) {
                      setActive(index);
                    }
                  }}
                  onClick={(event) => void choose(item, !(event.ctrlKey || event.metaKey))}
                  className={cx(
                    "flex h-9 cursor-pointer items-center gap-3 rounded-lg px-3 text-sm",
                    selected ? "bg-accent text-foreground" : "text-popover-foreground",
                  )}
                >
                  {item.kind === "path" ? (
                    <span className="min-w-0 flex-1 truncate">
                      {t("app.quickOpen.openPath", { path: item.title })}
                    </span>
                  ) : (
                    <>
                      <span className="min-w-0 shrink truncate">
                        <Highlighted text={item.title} indices={item.titleMatch} />
                      </span>
                      <span className="min-w-0 flex-1 truncate text-xs text-muted-foreground">
                        {item.kind === "recent" ? lastSegment(item.sub) : item.sub}
                      </span>
                    </>
                  )}
                  <CornerDownLeftIcon
                    aria-hidden="true"
                    className={cx("size-3.5 shrink-0 text-muted-foreground", selected ? "opacity-100" : "opacity-0")}
                  />
                </div>
              </li>
            );
          })
        )}
      </ul>

      <div className="flex items-center gap-4 border-t border-border px-4 py-2 text-[11px] text-muted-foreground max-sm:hidden">
        <span>
          <Kbd>↑</Kbd> <Kbd>↓</Kbd> {t("app.quickOpen.hintMove")}
        </span>
        <span>
          <Kbd>Enter</Kbd> {t("app.quickOpen.hintOpen")}
        </span>
        <span>
          <Kbd>{modKey("Enter", APPLE)}</Kbd> {t("app.quickOpen.hintBackground")}
        </span>
      </div>
    </ModalFrame>
  );
}

/** How to connect an agent to this server. */
export function ConnectDialog({
  open,
  server,
  agents,
  onClose,
}: {
  readonly open: boolean;
  readonly server: ServerMeta | null;
  readonly agents: readonly AgentState[];
  readonly onClose: () => void;
}) {
  const { t } = useAppI18n();
  return (
    <ModalFrame open={open} label={t("app.agent.connectHeading")} onClose={onClose} placement="center" className="max-w-lg">
      <div className="grid gap-4 p-6">
        <div className="pr-8">
          <h2 className="text-lg font-medium text-foreground">{t("app.agent.connectHeading")}</h2>
          <p className="mt-1 text-sm text-muted-foreground">
            {t("app.agent.connectLead")}
          </p>
        </div>
        <AgentStatus agents={agents} />
        <ConnectRows server={server} />
        {server ? (
          <p className="text-[11px] text-muted-foreground">
            foffice {server.version} · session {server.session}
          </p>
        ) : null}
      </div>
      <button type="button" onClick={onClose} aria-label={t("common.close")} className={cx(ROUND_BUTTON_XS, "absolute right-3 top-3")}>
        <XIcon className="size-4" aria-hidden="true" />
      </button>
    </ModalFrame>
  );
}

/** The banner under the tab bar after the server stopped answering for a while. */
export function ConnectionBanner({ show, onRetry }: { readonly show: boolean; readonly onRetry: () => void }) {
  const { t } = useAppI18n();
  if (!show) {
    return null;
  }
  return (
    <div
      role="status"
      className="flex h-9 shrink-0 items-center gap-2 border-b border-border bg-muted px-4 text-sm text-muted-foreground animate-fade-in"
    >
      <UnplugIcon className="size-4 shrink-0" aria-hidden="true" />
      <span className="min-w-0 flex-1 truncate">{t("app.banner.notAnswering")}</span>
      <button type="button" onClick={onRetry} className={cx(QUIET_BUTTON, "bg-card")}>
        {t("app.banner.tryNow")}
      </button>
    </div>
  );
}

/** The card that replaces the canvas when the page lost its session with the server. */
export function LinkLostOverlay() {
  const { t } = useAppI18n();
  return (
    <div className="flex flex-1 items-center justify-center p-6">
      <div className="w-full max-w-md space-y-4 rounded-xl border border-border bg-card p-6 text-center animate-rise-in">
        <DocsMark className="mx-auto block size-12" />
        <div>
          <h2 className="text-lg text-foreground">{t("app.linkLost.title")}</h2>
          <p className="mt-1 text-sm text-muted-foreground">
            {t("app.linkLost.body")}
          </p>
        </div>
        <CommandLine command="foffice link" />
      </div>
    </div>
  );
}

/**
 * The toasts at the bottom right, newest at the bottom, at most three. They pause while the
 * pointer or the focus is on them.
 */
export function ToastViewport({
  toasts,
  onDismiss,
  onAction,
  onPauseChange,
}: {
  readonly toasts: readonly ToastItem[];
  readonly onDismiss: (id: string) => void;
  readonly onAction: (toast: ToastItem, action: ToastAction) => void;
  readonly onPauseChange: (paused: boolean) => void;
}) {
  const { t } = useAppI18n();
  const hovered = useRef(false);
  const focused = useRef(false);
  const update = () => onPauseChange(hovered.current || focused.current);

  useEffect(() => {
    if (toasts.length === 0 && (hovered.current || focused.current)) {
      hovered.current = false;
      focused.current = false;
      onPauseChange(false);
    }
  }, [toasts.length, onPauseChange]);

  if (toasts.length === 0) {
    return null;
  }
  const actionLabel = (action: ToastAction): string => {
    if (action === "undo") return t("common.undo");
    if (action === "redo") return t("common.redo");
    return t("app.toast.compare");
  };
  return (
    <section
      aria-label={t("app.toast.notifications")}
      onMouseEnter={() => {
        hovered.current = true;
        update();
      }}
      onMouseLeave={() => {
        hovered.current = false;
        update();
      }}
      onFocus={() => {
        focused.current = true;
        update();
      }}
      onBlur={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget as Node | null)) {
          focused.current = false;
          update();
        }
      }}
      className="fixed bottom-14 right-4 z-50 flex w-[min(24rem,calc(100vw-2rem))] flex-col gap-2"
    >
      {toasts.map((toast) => (
        <div
          key={toast.id}
          data-testid="toast-item"
          data-level={toast.level}
          role={toast.level === "error" ? "alert" : "status"}
          className="flex items-start gap-3 rounded-xl border border-border bg-popover py-3 pl-4 pr-2 text-sm text-popover-foreground shadow-lg animate-rise-in"
        >
          {toast.level === "warning" ? (
            <TriangleAlertIcon className="mt-0.5 size-4 shrink-0 text-fidelity-approx-fg" aria-hidden="true" />
          ) : toast.level === "error" ? (
            <CircleAlertIcon className="mt-0.5 size-4 shrink-0 text-fidelity-degraded-fg" aria-hidden="true" />
          ) : null}
          <div className="min-w-0 flex-1 py-0.5">
            <p key={toast.count} className="break-words leading-5 text-foreground animate-fade-in">
              {toast.title}
            </p>
            {toast.meta ? <p className="mt-0.5 truncate text-xs text-muted-foreground">{toast.meta}</p> : null}
          </div>
          <div className="flex shrink-0 items-center gap-1">
            {toast.docId
              ? toast.actions.map((action) => (
                  <button
                    key={action}
                    type="button"
                    onClick={() => {
                      onAction(toast, action);
                      onDismiss(toast.id);
                    }}
                    className={QUIET_BUTTON}
                  >
                    {actionLabel(action)}
                  </button>
                ))
              : null}
            <button
              type="button"
              onClick={() => onDismiss(toast.id)}
              aria-label={t("common.dismiss")}
              title={t("common.dismiss")}
              className={ROUND_BUTTON_2XS}
            >
              <XIcon className="size-3.5" aria-hidden="true" />
            </button>
          </div>
        </div>
      ))}
    </section>
  );
}
