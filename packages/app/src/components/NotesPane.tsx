import { MessageSquareIcon, Trash2Icon, XIcon } from "lucide-react";
import { useAppI18n } from "../i18n.js";
import type { Annotation } from "../store/types.js";
import { formatAddresses, formatAge } from "../utils/disambiguate.js";
import { ADDRESS_CHIP, cx, FOCUS_RING, GHOST_BUTTON, ROUND_BUTTON_XS } from "./ui.js";

interface NotesPaneProps {
  readonly open: boolean;
  /** Docked beside the canvas, or over it (a bottom sheet under 640 px). */
  readonly docked: boolean;
  readonly annotations: Readonly<Record<string, Annotation>>;
  readonly onClose: () => void;
  readonly onDelete: (annId: string) => void;
  readonly onJumpToAddress: (address: string) => void;
}

/** The notes for agents on the open document, newest first, as Word's comments pane. */
export function NotesPane({ open, docked, annotations, onClose, onDelete, onJumpToAddress }: NotesPaneProps) {
  const { t } = useAppI18n();
  if (!open) {
    return null;
  }

  const list = Object.values(annotations).sort((a, b) => b.created_at.localeCompare(a.created_at));

  return (
    <aside
      aria-label={t("app.notes.title")}
      className={cx(
        "z-20 flex w-80 shrink-0 flex-col border-l border-border bg-background",
        !docked && "absolute inset-y-0 right-0 shadow-xl animate-fade-in",
        "max-sm:absolute max-sm:inset-x-0 max-sm:bottom-0 max-sm:top-auto max-sm:h-[60vh] max-sm:w-full max-sm:rounded-t-xl max-sm:border-l-0 max-sm:border-t max-sm:shadow-xl",
      )}
    >
      <div className="flex h-12 shrink-0 items-center justify-between gap-2 pl-4 pr-2">
        <div className="flex min-w-0 items-center gap-2">
          <h2 className="truncate text-sm font-semibold text-foreground">{t("app.notes.title")}</h2>
          {list.length > 0 ? (
            <span className="rounded-full bg-muted px-1.5 text-[11px] font-medium leading-4 tabular-nums text-muted-foreground">
              {list.length}
            </span>
          ) : null}
        </div>
        <button
          type="button"
          onClick={onClose}
          aria-label={t("app.notes.closeAria")}
          title={t("app.notes.closeTitle")}
          className={ROUND_BUTTON_XS}
        >
          <XIcon className="size-4" aria-hidden="true" />
        </button>
      </div>

      <p className="shrink-0 border-b border-border px-4 pb-3 text-xs leading-relaxed text-muted-foreground">
        {t("app.notes.ephemeral")}
      </p>

      <div className="min-h-0 flex-1 overflow-y-auto p-3">
        {list.length === 0 ? (
          <div className="flex flex-col items-center gap-3 px-4 py-10 text-center">
            <span className="grid size-10 place-items-center rounded-full bg-muted text-muted-foreground">
              <MessageSquareIcon className="size-5" aria-hidden="true" />
            </span>
            <p className="text-xs leading-relaxed text-muted-foreground">
              {t("app.notes.addShortcut")}
            </p>
          </div>
        ) : (
          <ul className="space-y-2">
            {list.map((annotation) => {
              const first = annotation.addresses[0];
              return (
                <li
                  key={annotation.id}
                  className="rounded-lg border border-border bg-card p-3 text-sm transition-colors animate-fade-in"
                >
                  <div className="mb-1.5 flex items-center justify-between gap-2">
                    <span className={ADDRESS_CHIP}>
                      {formatAddresses(annotation.addresses) || t("app.notes.document")}
                    </span>
                    <span className="text-[11px] tabular-nums text-muted-foreground">
                      {formatAge(annotation.created_at)}
                    </span>
                  </div>
                  <p className="whitespace-pre-wrap break-words leading-relaxed text-foreground">{annotation.note}</p>
                  <div className="-mb-1 -mr-1 mt-2 flex items-center justify-end gap-0.5">
                    {first ? (
                      <button type="button" onClick={() => onJumpToAddress(first)} className={GHOST_BUTTON}>
                        {t("app.notes.show")}
                      </button>
                    ) : null}
                    <button
                      type="button"
                      onClick={() => onDelete(annotation.id)}
                      aria-label={t("app.notes.delete")}
                      title={t("app.notes.delete")}
                      className={cx(
                        "grid size-6 shrink-0 place-items-center rounded-full text-muted-foreground transition-colors duration-150 hover:bg-accent hover:text-destructive",
                        FOCUS_RING,
                      )}
                    >
                      <Trash2Icon className="size-3.5" aria-hidden="true" />
                    </button>
                  </div>
                </li>
              );
            })}
          </ul>
        )}
      </div>
    </aside>
  );
}
