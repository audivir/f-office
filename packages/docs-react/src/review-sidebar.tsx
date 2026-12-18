import {
  CheckCircle2Icon,
  CheckIcon,
  MessageSquareIcon,
  ReplyIcon,
  RotateCcwIcon,
  Trash2Icon,
  XIcon,
} from "lucide-react";
import { useMemo, useState } from "react";
import type {
  CommentInfo,
  MarkupMode,
  Revision,
  RevisionKind,
} from "@f-office/docs";
import { useDocsI18n, type DocsReactMessageKey } from "./i18n.js";
import { MarkupModeSwitcher } from "./markup-mode-switcher.js";
import {
  collectReviewAuthors,
  groupReviewItems,
  type CommentThread,
  type ReviewKindFilter,
} from "./review-actions.js";
import { cn } from "./ui/utils.js";

export interface ReviewSidebarProps {
  readonly revisions: readonly Revision[];
  readonly comments: readonly CommentInfo[];
  readonly markupMode: MarkupMode;
  readonly onMarkupModeChange?: (mode: MarkupMode) => void;
  readonly activeItemId?: string | null;
  readonly onSelectRevision?: (revision: Revision) => void;
  readonly onSelectComment?: (comment: CommentInfo) => void;
  readonly onAcceptRevision?: (id: string) => void;
  readonly onRejectRevision?: (id: string) => void;
  readonly onAcceptAll?: () => void;
  readonly onRejectAll?: () => void;
  readonly onReplyComment?: (parentId: string, text: string) => void;
  readonly onToggleResolveComment?: (id: string, resolved: boolean) => void;
  readonly onDeleteComment?: (id: string) => void;
  readonly busy?: boolean;
  readonly onClose?: () => void;
  readonly className?: string;
}

const KIND_TABS: readonly {
  readonly value: ReviewKindFilter;
  readonly labelKey: DocsReactMessageKey;
}[] = [
  { value: "all", labelKey: "common.all" },
  { value: "revisions", labelKey: "viewer.review.changes" },
  { value: "comments", labelKey: "viewer.review.comments" },
];

const REVISION_KIND_KEYS: Record<RevisionKind, DocsReactMessageKey> = {
  insert: "viewer.review.kind.insert",
  delete: "viewer.review.kind.delete",
  "move-from": "viewer.review.kind.moveFrom",
  "move-to": "viewer.review.kind.moveTo",
  "paragraph-delete": "viewer.review.kind.paragraphDelete",
  "paragraph-insert": "viewer.review.kind.paragraphInsert",
  "row-insert": "viewer.review.kind.rowInsert",
  "row-delete": "viewer.review.kind.rowDelete",
  "format-change": "viewer.review.kind.formatChange",
  other: "viewer.review.kind.other",
};

function revisionBadgeTone(kind: Revision["kind"]): string {
  if (
    kind === "delete" ||
    kind === "paragraph-delete" ||
    kind === "row-delete"
  ) {
    return "bg-destructive/15 text-destructive";
  }
  if (
    kind === "insert" ||
    kind === "paragraph-insert" ||
    kind === "row-insert"
  ) {
    return "bg-primary/15 text-primary";
  }
  return "bg-muted text-muted-foreground";
}

function RevisionCard({
  revision,
  active,
  busy,
  onSelect,
  onAccept,
  onReject,
}: {
  readonly revision: Revision;
  readonly active: boolean;
  readonly busy: boolean;
  readonly onSelect?: (revision: Revision) => void;
  readonly onAccept?: (id: string) => void;
  readonly onReject?: (id: string) => void;
}) {
  const { t, formatDate } = useDocsI18n();
  const date = formatDate(revision.date);
  return (
    <article
      data-review-item={`revision:${revision.id}`}
      className={cn(
        "rounded-lg border border-border bg-card p-2.5 text-card-foreground transition-colors",
        active && "border-primary ring-1 ring-primary",
      )}
    >
      <button
        type="button"
        onClick={() => {
          onSelect?.(revision);
        }}
        className="w-full text-left focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
      >
        <div className="flex items-center justify-between gap-2">
          <span className="truncate text-xs font-medium text-foreground">
            {revision.author || t("viewer.review.unknownAuthor")}
          </span>
          <span
            className={cn(
              "shrink-0 rounded px-1.5 py-0.5 text-[11px] font-medium",
              revisionBadgeTone(revision.kind),
            )}
          >
            {t(REVISION_KIND_KEYS[revision.kind])}
          </span>
        </div>
        {date ? (
          <div className="mt-0.5 text-[11px] text-muted-foreground">{date}</div>
        ) : null}
        {revision.text ? (
          <p
            className={cn(
              "mt-1.5 line-clamp-3 text-xs leading-relaxed text-foreground",
              revision.kind === "delete" && "line-through opacity-80",
            )}
          >
            {revision.text}
          </p>
        ) : null}
      </button>
      {onAccept || onReject ? (
        <div className="mt-2 flex items-center gap-1.5">
          {onAccept ? (
            <button
              type="button"
              disabled={busy}
              aria-label={t("viewer.review.acceptChangeAria", {
                id: revision.id,
              })}
              onClick={() => {
                onAccept(revision.id);
              }}
              className="inline-flex h-7 items-center gap-1 rounded-md border border-border px-2 text-xs font-medium text-foreground hover:bg-accent focus-visible:outline-2 focus-visible:outline-ring disabled:opacity-50"
            >
              <CheckIcon className="size-3.5" aria-hidden="true" />
              {t("viewer.review.accept")}
            </button>
          ) : null}
          {onReject ? (
            <button
              type="button"
              disabled={busy}
              aria-label={t("viewer.review.rejectChangeAria", {
                id: revision.id,
              })}
              onClick={() => {
                onReject(revision.id);
              }}
              className="inline-flex h-7 items-center gap-1 rounded-md border border-border px-2 text-xs font-medium text-muted-foreground hover:bg-accent hover:text-foreground focus-visible:outline-2 focus-visible:outline-ring disabled:opacity-50"
            >
              <XIcon className="size-3.5" aria-hidden="true" />
              {t("viewer.review.reject")}
            </button>
          ) : null}
        </div>
      ) : null}
    </article>
  );
}

function CommentThreadCard({
  thread,
  active,
  busy,
  onSelect,
  onReply,
  onToggleResolve,
  onDelete,
}: {
  readonly thread: CommentThread;
  readonly active: boolean;
  readonly busy: boolean;
  readonly onSelect?: (comment: CommentInfo) => void;
  readonly onReply?: (parentId: string, text: string) => void;
  readonly onToggleResolve?: (id: string, resolved: boolean) => void;
  readonly onDelete?: (id: string) => void;
}) {
  const { t, formatDate } = useDocsI18n();
  const [replyOpen, setReplyOpen] = useState(false);
  const [replyText, setReplyText] = useState("");
  const { root, replies } = thread;
  const date = formatDate(root.date);

  const submitReply = () => {
    const trimmed = replyText.trim();
    if (!trimmed || !onReply) return;
    onReply(root.id, trimmed);
    setReplyText("");
    setReplyOpen(false);
  };

  return (
    <article
      data-review-item={`comment:${root.id}`}
      className={cn(
        "rounded-lg border border-border bg-card p-2.5 text-card-foreground transition-colors",
        active && "border-primary ring-1 ring-primary",
        root.resolved && "opacity-75",
      )}
    >
      <button
        type="button"
        onClick={() => {
          onSelect?.(root);
        }}
        className="w-full text-left focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
      >
        <div className="flex items-center justify-between gap-2">
          <span className="inline-flex min-w-0 items-center gap-1 text-xs font-medium text-foreground">
            <MessageSquareIcon
              className="size-3.5 shrink-0 text-muted-foreground"
              aria-hidden="true"
            />
            <span className="truncate">
              {root.author || t("viewer.review.unknownAuthor")}
            </span>
          </span>
          {root.resolved ? (
            <span className="shrink-0 rounded bg-muted px-1.5 py-0.5 text-[11px] font-medium text-muted-foreground">
              {t("viewer.review.resolved")}
            </span>
          ) : null}
        </div>
        {date ? (
          <div className="mt-0.5 text-[11px] text-muted-foreground">{date}</div>
        ) : null}
        {root.anchorText ? (
          <blockquote className="mt-1.5 border-l-2 border-border pl-2 text-[11px] italic text-muted-foreground">
            {root.anchorText}
          </blockquote>
        ) : null}
        <p className="mt-1.5 whitespace-pre-wrap text-xs leading-relaxed text-foreground">
          {root.text}
        </p>
      </button>

      {replies.length > 0 ? (
        <div className="mt-2 space-y-2 border-l-2 border-border pl-2.5">
          {replies.map((reply) => {
            const replyDate = formatDate(reply.date);
            return (
              <div key={reply.id} className="text-xs">
                <div className="flex items-center justify-between gap-2">
                  <span className="font-medium text-foreground">
                    {reply.author || t("viewer.review.unknownAuthor")}
                  </span>
                  {onDelete ? (
                    <button
                      type="button"
                      disabled={busy}
                      aria-label={t("viewer.review.deleteReplyAria", {
                        id: reply.id,
                      })}
                      onClick={() => {
                        onDelete(reply.id);
                      }}
                      className="rounded p-0.5 text-muted-foreground hover:bg-accent hover:text-foreground focus-visible:outline-2 focus-visible:outline-ring disabled:opacity-50"
                    >
                      <Trash2Icon className="size-3" aria-hidden="true" />
                    </button>
                  ) : null}
                </div>
                {replyDate ? (
                  <div className="text-[11px] text-muted-foreground">
                    {replyDate}
                  </div>
                ) : null}
                <p className="mt-0.5 whitespace-pre-wrap text-foreground">
                  {reply.text}
                </p>
              </div>
            );
          })}
        </div>
      ) : null}

      {onReply || onToggleResolve || onDelete ? (
        <div className="mt-2 flex flex-wrap items-center gap-1.5">
          {onReply ? (
            <button
              type="button"
              disabled={busy}
              aria-label={t("viewer.review.replyAria", { id: root.id })}
              onClick={() => {
                setReplyOpen((wasOpen) => !wasOpen);
              }}
              className="inline-flex h-7 items-center gap-1 rounded-md border border-border px-2 text-xs font-medium text-foreground hover:bg-accent focus-visible:outline-2 focus-visible:outline-ring disabled:opacity-50"
            >
              <ReplyIcon className="size-3.5" aria-hidden="true" />
              {t("viewer.review.reply")}
            </button>
          ) : null}
          {onToggleResolve ? (
            <button
              type="button"
              disabled={busy}
              aria-label={
                root.resolved
                  ? t("viewer.review.reopenCommentAria", { id: root.id })
                  : t("viewer.review.resolveCommentAria", { id: root.id })
              }
              onClick={() => {
                onToggleResolve(root.id, !root.resolved);
              }}
              className="inline-flex h-7 items-center gap-1 rounded-md border border-border px-2 text-xs font-medium text-muted-foreground hover:bg-accent hover:text-foreground focus-visible:outline-2 focus-visible:outline-ring disabled:opacity-50"
            >
              {root.resolved ? (
                <>
                  <RotateCcwIcon className="size-3.5" aria-hidden="true" />
                  {t("viewer.review.reopen")}
                </>
              ) : (
                <>
                  <CheckCircle2Icon className="size-3.5" aria-hidden="true" />
                  {t("viewer.review.resolve")}
                </>
              )}
            </button>
          ) : null}
          {onDelete ? (
            <button
              type="button"
              disabled={busy}
              aria-label={t("viewer.review.deleteCommentAria", { id: root.id })}
              onClick={() => {
                onDelete(root.id);
              }}
              className="inline-flex h-7 items-center gap-1 rounded-md border border-border px-2 text-xs font-medium text-muted-foreground hover:bg-accent hover:text-destructive focus-visible:outline-2 focus-visible:outline-ring disabled:opacity-50"
            >
              <Trash2Icon className="size-3.5" aria-hidden="true" />
              {t("common.delete")}
            </button>
          ) : null}
        </div>
      ) : null}

      {replyOpen && onReply ? (
        <form
          className="mt-2 space-y-1.5"
          onSubmit={(event) => {
            event.preventDefault();
            submitReply();
          }}
        >
          <textarea
            aria-label={t("viewer.review.replyTextAria", { id: root.id })}
            rows={2}
            value={replyText}
            onChange={(event) => {
              setReplyText(event.target.value);
            }}
            onKeyDown={(event) => {
              if (event.key === "Escape") {
                setReplyOpen(false);
                setReplyText("");
              } else if (event.key === "Enter" && !event.shiftKey) {
                event.preventDefault();
                submitReply();
              }
            }}
            placeholder={t("viewer.review.replyPlaceholder")}
            className="w-full rounded-md border border-border bg-background px-2 py-1.5 text-xs text-foreground placeholder:text-muted-foreground focus-visible:outline-2 focus-visible:outline-ring"
          />
          <div className="flex justify-end gap-1.5">
            <button
              type="button"
              onClick={() => {
                setReplyOpen(false);
                setReplyText("");
              }}
              className="h-7 rounded-md px-2 text-xs text-muted-foreground hover:bg-accent hover:text-foreground"
            >
              {t("common.cancel")}
            </button>
            <button
              type="submit"
              disabled={busy || replyText.trim().length === 0}
              className="h-7 rounded-md bg-primary px-2.5 text-xs font-medium text-primary-foreground hover:opacity-90 disabled:opacity-50"
            >
              {t("common.send")}
            </button>
          </div>
        </form>
      ) : null}
    </article>
  );
}

/**
 * Opt-in review sidebar listing tracked revisions and threaded comments grouped by page,
 * with author/kind/resolved filtering, click-to-jump selection, and Accept/Reject/Reply/Resolve/Delete controls.
 */
export function ReviewSidebar({
  revisions,
  comments,
  markupMode,
  onMarkupModeChange,
  activeItemId = null,
  onSelectRevision,
  onSelectComment,
  onAcceptRevision,
  onRejectRevision,
  onAcceptAll,
  onRejectAll,
  onReplyComment,
  onToggleResolveComment,
  onDeleteComment,
  busy = false,
  onClose,
  className,
}: ReviewSidebarProps) {
  const { t } = useDocsI18n();
  const [kind, setKind] = useState<ReviewKindFilter>("all");
  const [author, setAuthor] = useState("");
  const [showResolved, setShowResolved] = useState(true);

  const authors = useMemo(
    () => collectReviewAuthors(revisions, comments),
    [revisions, comments],
  );
  const selectedAuthor = authors.includes(author) ? author : "";

  const groups = useMemo(
    () =>
      groupReviewItems(revisions, comments, {
        kind,
        author: selectedAuthor,
        showResolved,
      }),
    [revisions, comments, kind, selectedAuthor, showResolved],
  );

  const hasAnyItems = revisions.length > 0 || comments.length > 0;
  const hasFiltersActive =
    kind !== "all" || selectedAuthor !== "" || !showResolved;

  return (
    <aside
      aria-label={t("viewer.review.panelAria")}
      className={cn(
        "flex h-full w-80 shrink-0 flex-col border-l border-border bg-background text-foreground",
        className,
      )}
    >
      <div className="flex items-center justify-between gap-2 border-b border-border px-3 py-2.5">
        <div className="min-w-0">
          <h2 className="text-sm font-semibold leading-5">
            {t("viewer.review.title")}
          </h2>
          <p className="text-xs text-muted-foreground">
            {t("viewer.review.counts", {
              revisions: revisions.length,
              comments: comments.length,
            })}
          </p>
        </div>
        {onClose ? (
          <button
            type="button"
            aria-label={t("viewer.review.closePanel")}
            onClick={onClose}
            className="grid size-8 shrink-0 place-items-center rounded-md text-muted-foreground hover:bg-accent hover:text-foreground focus-visible:outline-2 focus-visible:outline-ring"
          >
            <XIcon className="size-4" aria-hidden="true" />
          </button>
        ) : null}
      </div>

      {onMarkupModeChange ||
      (revisions.length > 0 && (onAcceptAll || onRejectAll)) ? (
        <div className="flex flex-wrap items-center gap-1.5 border-b border-border px-3 py-2">
          {onMarkupModeChange ? (
            <MarkupModeSwitcher
              value={markupMode}
              onChange={onMarkupModeChange}
              disabled={busy}
            />
          ) : null}
          {revisions.length > 0 && onAcceptAll ? (
            <button
              type="button"
              disabled={busy}
              onClick={onAcceptAll}
              className="h-8 rounded-md border border-border px-2 text-xs font-medium text-foreground hover:bg-accent focus-visible:outline-2 focus-visible:outline-ring disabled:opacity-50"
            >
              {t("viewer.review.acceptAll")}
            </button>
          ) : null}
          {revisions.length > 0 && onRejectAll ? (
            <button
              type="button"
              disabled={busy}
              onClick={onRejectAll}
              className="h-8 rounded-md border border-border px-2 text-xs font-medium text-muted-foreground hover:bg-accent hover:text-foreground focus-visible:outline-2 focus-visible:outline-ring disabled:opacity-50"
            >
              {t("viewer.review.rejectAll")}
            </button>
          ) : null}
        </div>
      ) : null}

      <div className="space-y-2 border-b border-border px-3 py-2">
        <div
          role="tablist"
          aria-label={t("viewer.review.filterItems")}
          className="grid grid-cols-3 gap-1 rounded-md bg-muted p-0.5"
        >
          {KIND_TABS.map((tab) => {
            const selected = kind === tab.value;
            return (
              <button
                key={tab.value}
                type="button"
                role="tab"
                aria-selected={selected}
                onClick={() => {
                  setKind(tab.value);
                }}
                className={cn(
                  "h-7 rounded text-xs font-medium transition-colors focus-visible:outline-2 focus-visible:outline-ring",
                  selected
                    ? "bg-background text-foreground shadow-xs"
                    : "text-muted-foreground hover:text-foreground",
                )}
              >
                {t(tab.labelKey)}
              </button>
            );
          })}
        </div>

        <div className="flex items-center justify-between gap-2">
          <select
            aria-label={t("viewer.review.filterAuthor")}
            value={selectedAuthor}
            onChange={(event) => {
              setAuthor(event.target.value);
            }}
            className="h-7 min-w-0 flex-1 rounded-md border border-border bg-transparent px-2 text-xs text-foreground focus-visible:outline-2 focus-visible:outline-ring"
          >
            <option value="">{t("viewer.review.allAuthors")}</option>
            {authors.map((name) => (
              <option key={name} value={name}>
                {name}
              </option>
            ))}
          </select>

          <label className="inline-flex shrink-0 items-center gap-1.5 text-xs text-muted-foreground">
            <input
              type="checkbox"
              checked={showResolved}
              onChange={(event) => {
                setShowResolved(event.target.checked);
              }}
              className="size-3.5 rounded border-border"
            />
            {t("viewer.review.resolved")}
          </label>
        </div>
      </div>

      <div className="min-h-0 flex-1 space-y-4 overflow-y-auto px-3 py-3">
        {groups.length === 0 ? (
          <div className="py-8 text-center text-xs text-muted-foreground">
            <p>
              {hasAnyItems
                ? t("viewer.review.emptyFiltered")
                : t("viewer.review.empty")}
            </p>
            {hasFiltersActive ? (
              <button
                type="button"
                onClick={() => {
                  setKind("all");
                  setAuthor("");
                  setShowResolved(true);
                }}
                className="mt-2 rounded-md border border-border px-2.5 py-1 text-xs font-medium text-foreground hover:bg-accent"
              >
                {t("viewer.review.resetFilters")}
              </button>
            ) : null}
          </div>
        ) : (
          groups.map((group) => (
            <section
              key={
                group.page === null ? "document" : `page-${String(group.page)}`
              }
              aria-label={
                group.page === null
                  ? t("viewer.review.documentGroup")
                  : t("common.pageNumber", { page: group.page + 1 })
              }
              className="space-y-2"
            >
              <h3 className="text-[11px] font-semibold tracking-wide text-muted-foreground uppercase">
                {group.page === null
                  ? t("viewer.review.documentGroup")
                  : t("common.pageNumber", { page: group.page + 1 })}
              </h3>
              {group.revisions.map((revision) => (
                <RevisionCard
                  key={`rev-${revision.id}`}
                  revision={revision}
                  active={activeItemId === `revision:${revision.id}`}
                  busy={busy}
                  {...(onSelectRevision ? { onSelect: onSelectRevision } : {})}
                  {...(onAcceptRevision ? { onAccept: onAcceptRevision } : {})}
                  {...(onRejectRevision ? { onReject: onRejectRevision } : {})}
                />
              ))}
              {group.threads.map((thread) => (
                <CommentThreadCard
                  key={`comment-${thread.root.id}`}
                  thread={thread}
                  active={activeItemId === `comment:${thread.root.id}`}
                  busy={busy}
                  {...(onSelectComment ? { onSelect: onSelectComment } : {})}
                  {...(onReplyComment ? { onReply: onReplyComment } : {})}
                  {...(onToggleResolveComment
                    ? { onToggleResolve: onToggleResolveComment }
                    : {})}
                  {...(onDeleteComment ? { onDelete: onDeleteComment } : {})}
                />
              ))}
            </section>
          ))
        )}
      </div>
    </aside>
  );
}
