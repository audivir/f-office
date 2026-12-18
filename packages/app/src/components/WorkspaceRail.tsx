import {
  ChevronRightIcon,
  CircleAlertIcon,
  ExternalLinkIcon,
  FolderPlusIcon,
  PanelLeftCloseIcon,
  PanelLeftOpenIcon,
  PlugIcon,
  PlusIcon,
  SearchIcon,
  Trash2Icon,
  XIcon,
} from "lucide-react";
import {
  useEffect,
  useMemo,
  useRef,
  useState,
  type FocusEvent,
  type FormEvent,
  type KeyboardEvent,
  type MouseEvent,
  type ReactNode,
  type Ref,
  type RefObject,
} from "react";
import { useAppI18n } from "../i18n.js";
import type {
  AgentState,
  ConnectionStatus,
  DocState,
  FolderState,
  RecentEntry,
  ServerMeta,
} from "../store/types.js";
import { disambiguateLabels, formatAge } from "../utils/disambiguate.js";
import { opensElsewhere } from "../utils/doc-route.js";
import { docTooltip, isApplePlatform, lastSegment, modKey, portLabel } from "../utils/format.js";
import {
  clampRailWidth,
  moveInOrder,
  RAIL_DEFAULT_WIDTH,
  RAIL_MAX_WIDTH,
  RAIL_MIN_WIDTH,
  railWidthForKey,
  rovingIndex,
} from "../utils/layout.js";
import { subsequenceIndices } from "../utils/match.js";
import {
  buildFileTree,
  folderRowId,
  isRowExpanded,
  treeKeyAction,
  visibleRows,
  type RailRoot,
  type TreeNode,
} from "../utils/tree.js";
import {
  cx,
  FOCUS_RING,
  FOCUS_RING_INSET,
  Highlighted,
  ROUND_BUTTON_2XS,
  ROUND_BUTTON_XS,
  roundButton,
  SECTION_HEAD,
} from "./ui.js";

const APPLE = typeof navigator !== "undefined" && isApplePlatform(navigator.userAgent);
const RAIL_KEY_HINT = modKey("\\", APPLE);
/** The drag data type of a row of the Open list, next to the link that the browser adds. */
const OPEN_DRAG_TYPE = "application/x-f-office-open-doc";

interface WorkspaceRailProps {
  readonly open: boolean;
  /** Docked beside the canvas (1024 px and wider), or a drawer over it. */
  readonly docked: boolean;
  readonly width: number;
  readonly onWidthChange: (width: number) => void;
  /** Hides the rail. */
  readonly onClose: () => void;
  /** The rail's own hide button, which takes the focus when the rail opens from its reveal button. */
  readonly collapseRef?: Ref<HTMLButtonElement>;
  readonly folders: Readonly<Record<string, FolderState>>;
  readonly recent: readonly RecentEntry[];
  readonly docs: Readonly<Record<string, DocState>>;
  /** The open documents of the workspace, in their order. */
  readonly openOrder: readonly string[];
  /** The document that this browser tab shows. */
  readonly currentDocId: string | null;
  readonly agents: readonly AgentState[];
  readonly server: ServerMeta | null;
  readonly connection: ConnectionStatus;
  /** The link of a document, which a middle click or Cmd/Ctrl+click opens in a new browser tab. */
  readonly hrefFor: (docId: string) => string;
  /** Shows a document in this browser tab. */
  readonly onShowDoc: (docId: string) => void;
  readonly onCloseDoc: (docId: string) => void;
  readonly onReorderOpen: (order: readonly string[]) => void;
  readonly onQuickOpen: () => void;
  readonly onMountFolder: (path: string) => Promise<void>;
  readonly onUnmountFolder: (folderId: string) => void;
  readonly onRemoveRecent: (docId: string) => void;
  readonly onOpenConnect: () => void;
}

/**
 * The workspace rail: a filter with the rail's hide button, the open documents, the mounted
 * folders as a WAI-ARIA tree of their DOCX files, the recently closed files and the server line.
 * Every document row is a link, so that a middle click or Cmd/Ctrl+click opens it in a new browser
 * tab. Docked it resizes from 216 to 400 px by its right edge; under 1024 px it is a drawer over
 * the canvas.
 */
export function WorkspaceRail(props: WorkspaceRailProps) {
  const { t } = useAppI18n();
  const { open, docked, width, onWidthChange, onClose } = props;
  const [resizing, setResizing] = useState(false);

  if (!docked) {
    return (
      <>
        <div
          aria-hidden="true"
          onClick={onClose}
          className={cx(
            "absolute inset-0 z-30 bg-black/30 transition-opacity duration-200",
            open ? "opacity-100" : "pointer-events-none opacity-0",
          )}
        />
        <aside
          id="workspace-rail"
          aria-label={t("app.rail.workspace")}
          inert={!open}
          className={cx(
            "absolute inset-y-0 left-0 z-30 flex w-[min(300px,85%)] flex-col bg-background transition-[translate,box-shadow] duration-200 ease-out",
            open ? "translate-x-0 shadow-[0_8px_24px_rgb(0_0_0/0.25)]" : "-translate-x-full shadow-none",
          )}
        >
          <RailContent {...props} />
        </aside>
      </>
    );
  }

  return (
    <aside
      id="workspace-rail"
      aria-label={t("app.rail.workspace")}
      inert={!open}
      style={{ width: open ? width : 0 }}
      className={cx(
        "relative flex shrink-0 flex-col overflow-hidden bg-background",
        !resizing && "transition-[width] duration-200 ease-out",
      )}
    >
      <div style={{ width }} className="flex h-full min-h-0 flex-col">
        <RailContent {...props} />
      </div>
      {open ? (
        <ResizeHandle width={width} onWidthChange={onWidthChange} onResizingChange={setResizing} />
      ) : null}
    </aside>
  );
}

/**
 * The quiet round button at the left edge of the document area, under the header, that shows the
 * hidden rail. The logo keeps the header's far left.
 */
export function RailRevealButton({
  onOpen,
  ref,
}: {
  readonly onOpen: () => void;
  readonly ref?: Ref<HTMLButtonElement>;
}) {
  const { t } = useAppI18n();
  return (
    <button
      ref={ref}
      type="button"
      data-testid="rail-reveal"
      onClick={onOpen}
      aria-controls="workspace-rail"
      aria-expanded={false}
      aria-label={t("app.rail.show")}
      title={t("app.rail.showWithKey", { key: RAIL_KEY_HINT })}
      className={cx(
        "absolute left-3 top-3 z-20 grid size-10 place-items-center rounded-full border border-border bg-card text-muted-foreground shadow-[0_1px_2px_rgb(0_0_0/0.06)] transition-colors duration-150 animate-fade-in hover:bg-accent hover:text-foreground",
        FOCUS_RING,
      )}
    >
      <PanelLeftOpenIcon className="size-5" aria-hidden="true" />
    </button>
  );
}

/** The 4 px handle on the rail's right edge: drag, arrow keys, and a double click for 264 px. */
function ResizeHandle({
  width,
  onWidthChange,
  onResizingChange,
}: {
  readonly width: number;
  readonly onWidthChange: (width: number) => void;
  readonly onResizingChange: (resizing: boolean) => void;
}) {
  const { t } = useAppI18n();
  const drag = useRef<{ startX: number; startWidth: number } | null>(null);

  const end = () => {
    drag.current = null;
    onResizingChange(false);
    document.body.style.removeProperty("cursor");
    document.body.style.removeProperty("user-select");
  };

  return (
    <div
      role="separator"
      aria-orientation="vertical"
      aria-label={t("app.rail.resizeAria")}
      aria-valuemin={RAIL_MIN_WIDTH}
      aria-valuemax={RAIL_MAX_WIDTH}
      aria-valuenow={width}
      tabIndex={0}
      title={t("app.rail.resizeTitle")}
      onPointerDown={(event) => {
        if (event.button !== 0) {
          return;
        }
        event.preventDefault();
        event.currentTarget.setPointerCapture(event.pointerId);
        drag.current = { startX: event.clientX, startWidth: width };
        onResizingChange(true);
        document.body.style.cursor = "col-resize";
        document.body.style.userSelect = "none";
      }}
      onPointerMove={(event) => {
        if (drag.current) {
          onWidthChange(clampRailWidth(drag.current.startWidth + event.clientX - drag.current.startX));
        }
      }}
      onPointerUp={end}
      onPointerCancel={end}
      onDoubleClick={() => onWidthChange(RAIL_DEFAULT_WIDTH)}
      onKeyDown={(event) => {
        const next = railWidthForKey(event.key, event.shiftKey, width);
        if (next !== null) {
          event.preventDefault();
          onWidthChange(next);
        } else if (event.key === "Enter") {
          event.preventDefault();
          onWidthChange(RAIL_DEFAULT_WIDTH);
        }
      }}
      className="group absolute inset-y-0 right-0 z-10 w-1.5 cursor-col-resize touch-none outline-none"
    >
      <span
        aria-hidden="true"
        className="absolute inset-y-0 right-0 w-px bg-transparent transition-colors duration-150 group-hover:bg-border group-focus-visible:w-0.5 group-focus-visible:bg-ring group-active:bg-muted-foreground"
      />
    </div>
  );
}

function SectionHead({ title, children }: { readonly title: string; readonly children?: ReactNode }) {
  return (
    <div className="group/head flex h-7 items-center justify-between gap-2 px-2">
      <h2 className={SECTION_HEAD}>{title}</h2>
      {children ? (
        <div className="flex items-center opacity-0 transition-opacity duration-150 focus-within:opacity-100 group-hover/head:opacity-100">
          {children}
        </div>
      ) : null}
    </div>
  );
}

/** Whether an agent reads or edits a document now. */
function agentWorksOn(agents: readonly AgentState[], docId: string): boolean {
  return agents.some((agent) => agent.doc_id === docId && (agent.state === "editing" || agent.state === "reading"));
}

/** The one sign of a document row: the error, an agent at work, or a change not seen yet. */
function DocSign({
  docId,
  error,
  busy,
  unread,
}: {
  readonly docId: string;
  readonly error: boolean;
  readonly busy: boolean;
  readonly unread: boolean;
}) {
  const { t } = useAppI18n();
  if (error) {
    return <CircleAlertIcon role="img" aria-label={t("app.rail.cannotShow")} className="size-3.5 shrink-0 text-fidelity-degraded-fg" />;
  }
  if (busy) {
    return (
      <span role="img" aria-label={t("app.rail.agentWorking")} className="size-1.5 shrink-0 rounded-full bg-primary animate-breathe" />
    );
  }
  if (unread) {
    return (
      <span
        role="img"
        data-testid={`unread-dot-${docId}`}
        aria-label={t("app.rail.updated")}
        className="size-1.5 shrink-0 rounded-full bg-primary"
      />
    );
  }
  return null;
}

/**
 * The open documents: the shown one marked, each with its sign, and on hover or focus the buttons
 * that open it in a new browser tab and close it. Rows drag to a new order; Up and Down move the
 * focus and Delete closes the focused document.
 */
function OpenDocs({
  order,
  docs,
  currentDocId,
  agents,
  needle,
  listRef,
  hrefFor,
  onShowDoc,
  onCloseDoc,
  onReorder,
  onQuickOpen,
}: {
  readonly order: readonly string[];
  readonly docs: Readonly<Record<string, DocState>>;
  readonly currentDocId: string | null;
  readonly agents: readonly AgentState[];
  readonly needle: string;
  readonly listRef: RefObject<HTMLUListElement | null>;
  readonly hrefFor: (docId: string) => string;
  readonly onShowDoc: (docId: string) => void;
  readonly onCloseDoc: (docId: string) => void;
  readonly onReorder: (order: readonly string[]) => void;
  readonly onQuickOpen: () => void;
}) {
  const { t } = useAppI18n();
  const [dragId, setDragId] = useState<string | null>(null);
  const [drop, setDrop] = useState<{ id: string; after: boolean } | null>(null);
  const linkRefs = useRef<Map<string, HTMLAnchorElement>>(new Map());

  const openDocs = order.map((id) => docs[id]).filter((doc): doc is DocState => doc !== undefined);
  const hints = disambiguateLabels(
    openDocs.map((doc) => ({ id: doc.doc_id, name: doc.name, dir_label: doc.dir_label })),
  );
  const filtering = needle.length > 0;
  const rows = openDocs
    .map((doc) => ({ doc, match: filtering ? subsequenceIndices(needle, doc.name) : [] }))
    .filter((row): row is { doc: DocState; match: number[] } => row.match !== null);

  if (rows.length === 0) {
    return null;
  }

  const ids = rows.map((row) => row.doc.doc_id);
  const clearDrag = () => {
    setDragId(null);
    setDrop(null);
  };

  return (
    <section aria-label={t("app.rail.openDocs")} className="mb-3">
      <SectionHead title={t("app.quickOpen.groupOpen")}>
        <button
          type="button"
          onClick={onQuickOpen}
          title={t("app.rail.openFileWithKey", { key: modKey("O", APPLE) })}
          aria-label={t("app.rail.openFile")}
          className={ROUND_BUTTON_2XS}
        >
          <PlusIcon className="size-3.5" aria-hidden="true" />
        </button>
      </SectionHead>
      <ul ref={listRef} data-testid="open-docs">
        {rows.map(({ doc, match }, index) => {
          const id = doc.doc_id;
          const current = id === currentDocId;
          const hint = hints[id] ?? "";
          const dropSide =
            drop !== null && drop.id === id && dragId !== null && dragId !== id ? (drop.after ? "after" : "before") : null;
          return (
            <li
              key={id}
              data-testid={`open-doc-${id}`}
              onDragStart={(event) => {
                event.dataTransfer.setData(OPEN_DRAG_TYPE, id);
                event.dataTransfer.effectAllowed = "copyMove";
                setDragId(id);
              }}
              onDragOver={(event) => {
                if (dragId === null || dragId === id) {
                  return;
                }
                event.preventDefault();
                event.dataTransfer.dropEffect = "move";
                const rect = event.currentTarget.getBoundingClientRect();
                const after = event.clientY > rect.top + rect.height / 2;
                setDrop((prev) => (prev && prev.id === id && prev.after === after ? prev : { id, after }));
              }}
              onDrop={(event) => {
                if (dragId === null) {
                  return;
                }
                event.preventDefault();
                event.stopPropagation();
                if (drop !== null) {
                  const next = moveInOrder(order, dragId, drop.id, drop.after);
                  if (next.some((value, i) => value !== order[i])) {
                    onReorder(next);
                  }
                }
                clearDrag();
              }}
              onDragEnd={clearDrag}
              className={cx("group/open relative", dragId === id && "opacity-50")}
            >
              {dropSide !== null ? (
                <span
                  aria-hidden="true"
                  className={cx(
                    "pointer-events-none absolute inset-x-3 h-0.5 rounded-full bg-muted-foreground",
                    dropSide === "after" ? "-bottom-px" : "-top-px",
                  )}
                />
              ) : null}
              <a
                href={hrefFor(id)}
                ref={(element) => {
                  if (element) {
                    linkRefs.current.set(id, element);
                  } else {
                    linkRefs.current.delete(id);
                  }
                }}
                aria-current={current ? "page" : undefined}
                title={docTooltip(doc)}
                onClick={(event: MouseEvent<HTMLAnchorElement>) => {
                  if (opensElsewhere(event)) {
                    return;
                  }
                  event.preventDefault();
                  onShowDoc(id);
                }}
                onKeyDown={(event) => {
                  if (event.key === "Delete") {
                    event.preventDefault();
                    const neighbour = ids[index + 1] ?? ids[index - 1];
                    onCloseDoc(id);
                    if (neighbour) {
                      linkRefs.current.get(neighbour)?.focus();
                    }
                    return;
                  }
                  const next = rovingIndex(event.key, index, ids.length, "vertical");
                  const nextId = next === null ? undefined : ids[next];
                  if (nextId !== undefined) {
                    event.preventDefault();
                    linkRefs.current.get(nextId)?.focus();
                  }
                }}
                className={cx(
                  "flex h-8 items-center gap-1 rounded-full pl-3 pr-2.5 text-sm transition-colors group-focus-within/open:pr-16 group-hover/open:pr-16 pointer-coarse:h-10 pointer-coarse:pr-16",
                  current ? "bg-accent font-medium text-foreground" : "text-foreground/90 hover:bg-accent",
                  FOCUS_RING_INSET,
                )}
              >
                <span className="grid size-4 shrink-0 place-items-center">
                  <DocSign
                    docId={id}
                    error={doc.status === "error"}
                    busy={agentWorksOn(agents, id)}
                    unread={doc.unread_update && !current}
                  />
                </span>
                <span
                  className={cx(
                    "min-w-0 truncate",
                    doc.status === "missing" && "italic text-muted-foreground",
                    doc.status === "loading" && "text-muted-foreground",
                  )}
                >
                  <Highlighted text={doc.name} indices={match} />
                </span>
                {hint ? (
                  <span className="min-w-0 max-w-24 shrink truncate text-xs font-normal text-muted-foreground">{hint}</span>
                ) : null}
              </a>
              <div className="absolute right-1.5 top-1/2 flex -translate-y-1/2 items-center gap-0.5 opacity-0 transition-opacity duration-150 focus-within:opacity-100 group-hover/open:opacity-100 pointer-coarse:opacity-100">
                <a
                  href={hrefFor(id)}
                  target="_blank"
                  rel="noopener"
                  aria-label={t("app.rail.openInNewTabAria", { name: doc.name })}
                  title={t("app.rail.openInNewTab")}
                  className={ROUND_BUTTON_2XS}
                >
                  <ExternalLinkIcon className="size-3.5" aria-hidden="true" />
                </a>
                <button
                  type="button"
                  onClick={() => onCloseDoc(id)}
                  aria-label={t("app.rail.closeDoc", { name: doc.name })}
                  title={current ? t("app.rail.closeShortcut") : t("common.close")}
                  className={ROUND_BUTTON_2XS}
                >
                  <XIcon className="size-3.5" aria-hidden="true" />
                </button>
              </div>
            </li>
          );
        })}
      </ul>
    </section>
  );
}

function RailContent({
  onClose,
  collapseRef,
  folders,
  recent,
  docs,
  openOrder,
  currentDocId,
  agents,
  server,
  connection,
  hrefFor,
  onShowDoc,
  onCloseDoc,
  onReorderOpen,
  onQuickOpen,
  onMountFolder,
  onUnmountFolder,
  onRemoveRecent,
  onOpenConnect,
}: WorkspaceRailProps) {
  const { t } = useAppI18n();
  const [filter, setFilter] = useState("");
  const [expanded, setExpanded] = useState<Readonly<Record<string, boolean>>>({});
  const [focusId, setFocusId] = useState<string | null>(null);
  const [addingFolder, setAddingFolder] = useState(false);
  const [folderInput, setFolderInput] = useState("");
  const [folderError, setFolderError] = useState<string | null>(null);
  const rowRefs = useRef<Map<string, HTMLLIElement>>(new Map());
  const openListRef = useRef<HTMLUListElement | null>(null);
  const seenFiles = useRef<Set<string> | null>(null);

  const needle = filter.trim();
  const filtering = needle.length > 0;

  const folderList = useMemo(
    () => Object.values(folders).sort((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true })),
    [folders],
  );

  const roots: (RailRoot & { readonly folder: FolderState })[] = useMemo(
    () =>
      folderList
        .map((folder) => ({
          id: folderRowId(folder.folder_id),
          label: folder.name,
          folder,
          children: buildFileTree(folder.folder_id, Object.values(folder.files), needle),
        }))
        .filter((root) => !filtering || root.children.length > 0),
    [folderList, needle, filtering],
  );

  const isOpen = (id: string, level: number) => isRowExpanded(expanded, id, level, filtering);
  const rows = visibleRows(roots, isOpen);
  const rovingId = focusId !== null && rows.some((row) => row.id === focusId) ? focusId : (rows[0]?.id ?? null);

  // Files that appear after the first render fade in once with the agent tint.
  useEffect(() => {
    const ids = new Set<string>();
    for (const folder of Object.values(folders)) {
      for (const file of Object.values(folder.files)) {
        ids.add(file.doc_id);
      }
    }
    seenFiles.current = ids;
  }, [folders]);

  // Open documents have their own section, so Recent lists the files that were closed.
  const openIds = new Set(openOrder);
  const recentRows = recent
    .filter((entry) => !openIds.has(entry.doc_id))
    .map((entry) => ({ entry, match: filtering ? subsequenceIndices(needle, entry.name) : [] }))
    .filter((row): row is { entry: RecentEntry; match: number[] } => row.match !== null)
    .slice(0, 10);

  const focusRow = (id: string) => {
    setFocusId(id);
    rowRefs.current.get(id)?.focus();
  };

  const toggle = (id: string, expand: boolean) => {
    setExpanded((prev) => ({ ...prev, [id]: expand }));
  };

  /** A plain click shows the document here; the browser keeps clicks that open a new tab or window. */
  const showOnPlainClick = (docId: string, before?: () => void) => (event: MouseEvent<HTMLAnchorElement>) => {
    if (opensElsewhere(event)) {
      return;
    }
    event.preventDefault();
    before?.();
    onShowDoc(docId);
  };

  const onTreeKey = (event: KeyboardEvent<HTMLUListElement>) => {
    // Keys of a control inside a row, such as a folder's Remove button, stay with that control.
    const fromRow = event.target instanceof HTMLElement && event.target.getAttribute("role") === "treeitem";
    if (!fromRow) {
      return;
    }
    if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
      const row = rows.find((candidate) => candidate.id === rovingId);
      if (row?.docId) {
        event.preventDefault();
        window.open(hrefFor(row.docId), "_blank", "noopener");
      }
      return;
    }
    if (event.ctrlKey || event.metaKey || event.altKey) {
      return;
    }
    const action = treeKeyAction(rows, rovingId, event.key);
    if (action === null) {
      return;
    }
    event.preventDefault();
    if (action.type === "focus") {
      focusRow(action.id);
    } else if (action.type === "toggle") {
      toggle(action.id, action.expand);
    } else if (action.type === "expandMany") {
      setExpanded((prev) => {
        const next = { ...prev };
        for (const id of action.ids) {
          next[id] = true;
        }
        return next;
      });
    } else {
      const row = rows.find((candidate) => candidate.id === action.id);
      if (row?.docId) {
        onShowDoc(row.docId);
      }
    }
  };

  const handleMountSubmit = async (event: FormEvent) => {
    event.preventDefault();
    const trimmed = folderInput.trim();
    if (!trimmed) {
      return;
    }
    setFolderError(null);
    try {
      await onMountFolder(trimmed);
      setFolderInput("");
      setAddingFolder(false);
    } catch (error) {
      setFolderError(error instanceof Error ? error.message : t("app.rail.addFolderError"));
    }
  };

  const rowProps = (id: string, level: number, setSize: number, posInSet: number) => ({
    role: "treeitem" as const,
    "aria-level": level,
    "aria-setsize": setSize,
    "aria-posinset": posInSet,
    tabIndex: id === rovingId ? 0 : -1,
    ref: (element: HTMLLIElement | null) => {
      if (element) {
        rowRefs.current.set(id, element);
      } else {
        rowRefs.current.delete(id);
      }
    },
    onFocus: (event: FocusEvent<HTMLLIElement>) => {
      if (event.target === event.currentTarget) {
        setFocusId(id);
      }
    },
    className: "f-office-tree-item",
  });

  const renderNodes = (nodes: readonly TreeNode[], level: number): ReactNode =>
    nodes.map((node, index) => {
      const indent = { paddingLeft: `${String(8 + (level - 1) * 16)}px` };
      if (node.kind === "dir") {
        const dirOpen = isOpen(node.id, level);
        return (
          <li key={node.id} {...rowProps(node.id, level, nodes.length, index + 1)} aria-expanded={dirOpen}>
            <div
              style={indent}
              onClick={() => {
                setFocusId(node.id);
                toggle(node.id, !dirOpen);
              }}
              className="f-office-tree-row flex h-8 cursor-pointer select-none items-center gap-1 rounded-full pr-2 text-sm text-foreground transition-colors hover:bg-accent"
            >
              <ChevronRightIcon
                aria-hidden="true"
                className={cx(
                  "size-4 shrink-0 text-muted-foreground transition-transform duration-150",
                  dirOpen && "rotate-90",
                )}
              />
              <span className="min-w-0 truncate">{node.name}</span>
            </div>
            {dirOpen ? <ul role="group">{renderNodes(node.children, level + 1)}</ul> : null}
          </li>
        );
      }
      const current = node.docId === currentDocId;
      const doc = docs[node.docId];
      const arrived = seenFiles.current !== null && !seenFiles.current.has(node.docId);
      return (
        <li
          key={node.id}
          {...rowProps(node.id, level, nodes.length, index + 1)}
          aria-current={current ? "page" : undefined}
          aria-selected={current}
        >
          {/* The row's link keeps the tree's roving focus on the row, and gives the browser its new-tab clicks. */}
          <a
            href={hrefFor(node.docId)}
            tabIndex={-1}
            style={indent}
            title={node.relPath}
            onClick={showOnPlainClick(node.docId, () => focusRow(node.id))}
            className={cx(
              "f-office-tree-row flex h-8 cursor-pointer select-none items-center gap-1 rounded-full pr-2.5 text-sm outline-none transition-colors pointer-coarse:h-10",
              current ? "bg-accent font-medium text-foreground" : "text-foreground/90 hover:bg-accent",
              arrived && "animate-arrive",
            )}
          >
            <span aria-hidden="true" className="size-4 shrink-0" />
            <span className={cx("min-w-0 flex-1 truncate", filtering && "text-muted-foreground")}>
              <Highlighted text={node.name} indices={node.nameMatch} />
            </span>
            <DocSign
              docId={node.docId}
              error={doc?.status === "error"}
              busy={agentWorksOn(agents, node.docId)}
              unread={Boolean(doc?.unread_update) && !current}
            />
          </a>
        </li>
      );
    });

  const port = portLabel(server?.base_url);
  const session = server && server.session !== "default" ? server.session : null;
  const connectionWords: Readonly<Record<ConnectionStatus, string>> = {
    booting: t("app.connection.booting"),
    connected: t("app.connection.connected"),
    reconnecting: t("app.connection.reconnecting"),
    "auth-lost": t("app.connection.authLost"),
  };

  return (
    <>
      <div className="flex items-center gap-1 pb-2 pl-3 pr-2 pt-2">
        <div className="relative min-w-0 flex-1">
          <SearchIcon
            aria-hidden="true"
            className="pointer-events-none absolute left-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground"
          />
          <input
            type="text"
            value={filter}
            onChange={(event) => setFilter(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Escape" && filter) {
                event.preventDefault();
                event.stopPropagation();
                setFilter("");
              } else if (event.key === "ArrowDown") {
                const firstOpen = openListRef.current?.querySelector<HTMLAnchorElement>("a[aria-current], a");
                if (firstOpen) {
                  event.preventDefault();
                  firstOpen.focus();
                } else if (rows[0]) {
                  event.preventDefault();
                  focusRow(rows[0].id);
                }
              }
            }}
            placeholder={t("app.rail.filterPlaceholder")}
            aria-label={t("app.rail.filterPlaceholder")}
            spellCheck={false}
            autoComplete="off"
            className="h-9 w-full rounded-full border border-border bg-card pl-9 pr-8 text-sm text-foreground transition-colors placeholder:text-muted-foreground focus:outline-2 focus:-outline-offset-1 focus:outline-ring"
          />
          {filter ? (
            <button
              type="button"
              onClick={() => setFilter("")}
              aria-label={t("app.rail.clearFilter")}
              className={cx(ROUND_BUTTON_2XS, "absolute right-1.5 top-1/2 -translate-y-1/2")}
            >
              <XIcon className="size-3.5" aria-hidden="true" />
            </button>
          ) : null}
        </div>
        <button
          ref={collapseRef}
          type="button"
          data-testid="rail-collapse"
          onClick={onClose}
          aria-controls="workspace-rail"
          aria-expanded={true}
          aria-label={t("app.rail.hide")}
          title={t("app.rail.hideWithKey", { key: RAIL_KEY_HINT })}
          className={roundButton("size-8")}
        >
          <PanelLeftCloseIcon className="size-4" aria-hidden="true" />
        </button>
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto px-3 pb-4">
        <OpenDocs
          order={openOrder}
          docs={docs}
          currentDocId={currentDocId}
          agents={agents}
          needle={needle}
          listRef={openListRef}
          hrefFor={hrefFor}
          onShowDoc={onShowDoc}
          onCloseDoc={onCloseDoc}
          onReorder={onReorderOpen}
          onQuickOpen={onQuickOpen}
        />

        <section aria-label={t("app.rail.folders")} className="mb-3">
          <SectionHead title={t("app.rail.folders")}>
            <button
              type="button"
              onClick={() => {
                setAddingFolder((value) => !value);
                setFolderError(null);
              }}
              aria-expanded={addingFolder}
              title={t("app.rail.addFolder")}
              aria-label={t("app.rail.addFolderAria")}
              className={ROUND_BUTTON_2XS}
            >
              <FolderPlusIcon className="size-3.5" aria-hidden="true" />
            </button>
          </SectionHead>

          {addingFolder ? (
            <form onSubmit={(event) => void handleMountSubmit(event)} className="mb-2 space-y-1.5 px-1 animate-fade-in">
              <input
                type="text"
                autoFocus
                value={folderInput}
                onChange={(event) => setFolderInput(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === "Escape") {
                    event.preventDefault();
                    event.stopPropagation();
                    setAddingFolder(false);
                  }
                }}
                placeholder="~/Documents/reports"
                aria-label={t("app.rail.folderPathAria")}
                spellCheck={false}
                autoComplete="off"
                className="h-8 w-full rounded-lg border border-border bg-card px-2.5 font-mono text-xs text-foreground placeholder:text-muted-foreground focus:outline-2 focus:-outline-offset-1 focus:outline-ring"
              />
              {folderError ? (
                <p role="alert" className="px-1 text-[11px] text-destructive">
                  {folderError}
                </p>
              ) : (
                <p className="px-1 text-[11px] text-muted-foreground">{t("app.rail.addFolderHint")}</p>
              )}
            </form>
          ) : null}

          {folderList.length === 0 ? (
            <p className="px-2 py-1 text-xs italic text-muted-foreground">
              {t("app.rail.noFolders")}
            </p>
          ) : roots.length === 0 ? (
            <p className="px-2 py-1 text-xs italic text-muted-foreground">
              {t("app.rail.noMatches", { query: needle })}
            </p>
          ) : (
            <ul role="tree" aria-label={t("app.rail.folders")} onKeyDown={onTreeKey}>
              {roots.map((root, index) => {
                const folder = root.folder;
                const rootOpen = isOpen(root.id, 1);
                const fileCount = Object.keys(folder.files).length;
                return (
                  <li key={root.id} {...rowProps(root.id, 1, roots.length, index + 1)} aria-expanded={rootOpen}>
                    <div
                      onClick={() => {
                        setFocusId(root.id);
                        toggle(root.id, !rootOpen);
                      }}
                      title={folder.path_label}
                      className="f-office-tree-row group/row flex h-8 cursor-pointer select-none items-center gap-1 rounded-full pl-2 pr-1 text-sm font-medium text-foreground transition-colors hover:bg-accent pointer-coarse:h-10"
                    >
                      <ChevronRightIcon
                        aria-hidden="true"
                        className={cx(
                          "size-4 shrink-0 text-muted-foreground transition-transform duration-150",
                          rootOpen && "rotate-90",
                        )}
                      />
                      <span
                        className={cx("min-w-0 flex-1 truncate", folder.status === "missing" && "text-muted-foreground")}
                      >
                        {folder.name}
                      </span>
                      <button
                        type="button"
                        tabIndex={-1}
                        onClick={(event) => {
                          event.stopPropagation();
                          onUnmountFolder(folder.folder_id);
                        }}
                        title={t("app.rail.removeFolder")}
                        aria-label={t("app.rail.removeFolderAria", { name: folder.name })}
                        className={cx(
                          ROUND_BUTTON_2XS,
                          "opacity-0 group-hover/row:opacity-100 focus-visible:opacity-100",
                        )}
                      >
                        <Trash2Icon className="size-3.5" aria-hidden="true" />
                      </button>
                    </div>
                    {rootOpen ? (
                      <ul role="group">
                        {folder.status === "scanning" ? (
                          <RailNote>{t("app.rail.scanning")}</RailNote>
                        ) : folder.status === "missing" ? (
                          <RailNote>
                            {t("app.rail.folderMissing")}{" "}
                            <button
                              type="button"
                              onClick={() => onUnmountFolder(folder.folder_id)}
                              className={cx("not-italic text-foreground underline-offset-2 hover:underline", FOCUS_RING)}
                            >
                              {t("app.rail.remove")}
                            </button>
                          </RailNote>
                        ) : fileCount === 0 ? (
                          <RailNote>{t("app.rail.noDocxFiles")}</RailNote>
                        ) : (
                          renderNodes(root.children, 2)
                        )}
                        {folder.truncated ? <RailNote>{t("app.rail.truncated")}</RailNote> : null}
                      </ul>
                    ) : null}
                  </li>
                );
              })}
            </ul>
          )}
        </section>

        {recentRows.length > 0 ? (
          <section aria-label={t("app.rail.recent")}>
            <SectionHead title={t("app.rail.recent")} />
            <ul>
              {recentRows.map(({ entry, match }) => (
                <li key={entry.doc_id} className="group/recent relative">
                  <a
                    href={hrefFor(entry.doc_id)}
                    onClick={showOnPlainClick(entry.doc_id)}
                    title={`${entry.dir_label}/${entry.name}`}
                    className={cx(
                      "flex h-8 w-full items-center gap-2 rounded-full pl-8 pr-2.5 text-left text-sm text-foreground/90 transition-colors hover:bg-accent pointer-coarse:h-10",
                      FOCUS_RING_INSET,
                    )}
                  >
                    <span className="min-w-0 flex-1 truncate">
                      <Highlighted text={entry.name} indices={match} />
                    </span>
                    <span className="max-w-20 shrink-0 truncate text-xs font-normal text-muted-foreground group-hover/recent:invisible">
                      {lastSegment(entry.dir_label)}
                    </span>
                    <span className="w-6 shrink-0 text-right text-xs font-normal tabular-nums text-muted-foreground group-hover/recent:invisible">
                      {formatAge(entry.last_opened_at)}
                    </span>
                  </a>
                  <button
                    type="button"
                    onClick={() => onRemoveRecent(entry.doc_id)}
                    aria-label={t("app.rail.removeRecentAria", { name: entry.name })}
                    title={t("app.rail.removeRecent")}
                    className={cx(
                      ROUND_BUTTON_2XS,
                      "absolute right-1.5 top-1/2 -translate-y-1/2 opacity-0 focus-visible:opacity-100 group-hover/recent:opacity-100",
                    )}
                  >
                    <XIcon className="size-3.5" aria-hidden="true" />
                  </button>
                </li>
              ))}
            </ul>
          </section>
        ) : null}
      </div>

      <div className="flex h-10 shrink-0 items-center gap-2 border-t border-border pl-4 pr-2 text-xs text-muted-foreground">
        <span
          aria-hidden="true"
          className={cx(
            "size-2 shrink-0 rounded-full",
            connection === "connected" && "bg-fidelity-exact-fg",
            connection === "reconnecting" && "bg-fidelity-approx-fg animate-breathe",
            connection === "booting" && "bg-muted-foreground animate-breathe",
            connection === "auth-lost" && "bg-fidelity-degraded-fg",
          )}
        />
        <span className="sr-only">{connectionWords[connection]}</span>
        <span className="min-w-0 flex-1 truncate" title={server?.base_url}>
          foffice{port ? ` · ${port}` : ""}
          {session ? ` · ${session}` : ""}
        </span>
        <button
          type="button"
          onClick={onOpenConnect}
          title={t("app.agent.connectHeading")}
          aria-label={t("app.agent.connectHeading")}
          className={ROUND_BUTTON_XS}
        >
          <PlugIcon className="size-3.5" aria-hidden="true" />
        </button>
      </div>
    </>
  );
}

function RailNote({ children }: { readonly children: ReactNode }) {
  return (
    <li role="none" className="py-1 pl-9 pr-2 text-xs italic text-muted-foreground">
      {children}
    </li>
  );
}
