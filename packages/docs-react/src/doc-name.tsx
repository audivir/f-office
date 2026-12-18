import { useCallback, useEffect, useRef, useState } from "react";
import { useDocs } from "./docs-provider.js";
import { useDocsI18n } from "./i18n.js";
import { cn } from "./ui/utils.js";

/** Options of the rename on `<DocsProvider>` and `<DocsApp />`. */
export type RenameOptions = {
  /**
   * Called after the user gives the open doc a new file name, for a host that keeps the doc
   * somewhere, such as on a server. When the promise that it returns fails, the doc takes its old
   * name back, unless the name changed again meanwhile, and the reason shows in a dialog.
   */
  readonly onRename?: (name: string) => void | Promise<void>;
};

/**
 * Whether the user can rename the open doc in the title and through File > Rename: `true` (the
 * default), `false` for a doc that the user may only read, or options with `onRename`.
 */
export type RenameProp = boolean | RenameOptions;

/** The extension of the files that the viewer opens. */
const DOCX = ".docx";

/** The name that the title shows: the file name without its ".docx", as Word shows it. */
export function shownName(name: string): string {
  return name.length > DOCX.length && name.toLowerCase().endsWith(DOCX)
    ? name.slice(0, -DOCX.length)
    : name;
}

/**
 * The file name for what the user typed over the shown name of the file `current`: without the
 * spaces at its ends and with the extension of `current` put back, or `null` for an empty name,
 * which keeps the old one.
 */
export function typedName(typed: string, current: string): string | null {
  const name = typed.trim();
  if (!name) {
    return null;
  }
  const extension = current.slice(shownName(current).length);
  return name.toLowerCase().endsWith(extension.toLowerCase())
    ? name
    : `${name}${extension}`;
}

/** The title's text: the size and line of the doc's name. */
const NAME_TEXT = "text-lg leading-6";

/**
 * The text field of a rename, with the whole name selected, which grows with what the user types.
 * Enter keeps what the user typed and Escape the old name; a press elsewhere, which takes the
 * focus away, keeps what the user typed. `onDone` hears what to keep, or `null` for the old name,
 * and whether a key ended the rename.
 */
function NameField({
  name,
  label,
  onDone,
}: {
  name: string;
  label: string;
  onDone: (typed: string | null, byKey: boolean) => void;
}) {
  const [draft, setDraft] = useState(() => shownName(name));
  const done = useRef(false);
  useEffect(() => {
    done.current = false;
    return () => {
      done.current = true;
    };
  }, []);
  const focus = useCallback((input: HTMLInputElement | null) => {
    input?.focus();
    input?.select();
  }, []);
  const finish = (typed: string | null, byKey: boolean) => {
    if (done.current) {
      return;
    }
    done.current = true;
    onDone(typed, byKey);
  };
  // The hidden copy of the text gives the field its width, in every browser; the field's own width
  // of one character (size 1) adds nothing to it, where the default of 20 characters would.
  return (
    <span className="inline-grid min-w-0 max-w-full grid-cols-[minmax(0,auto)]">
      <span
        aria-hidden="true"
        className="invisible col-start-1 row-start-1 overflow-hidden px-1.5 py-0.5 whitespace-pre"
      >
        {draft || " "}
      </span>
      <input
        ref={focus}
        aria-label={label}
        value={draft}
        size={1}
        spellCheck={false}
        className="col-start-1 row-start-1 w-full min-w-0 rounded-md bg-transparent px-1.5 py-0.5 text-inherit outline-2 -outline-offset-2 outline-ring [font:inherit]"
        onChange={(event) => {
          setDraft(event.target.value);
        }}
        onKeyDown={(event) => {
          if (event.nativeEvent.isComposing) {
            return;
          }
          if (event.key === "Enter") {
            event.preventDefault();
            finish(event.currentTarget.value, true);
          } else if (event.key === "Escape") {
            // Escape leaves the rename alone; it closes nothing else on the page.
            event.preventDefault();
            event.stopPropagation();
            finish(null, true);
          }
        }}
        onBlur={(event) => {
          finish(event.currentTarget.value, false);
        }}
      />
    </span>
  );
}

/**
 * The open doc's name as the title shows it, without ".docx", as Word and Google Docs show it.
 * Where the rename is on, a thin box shows around the name under the pointer, and a click, or Enter
 * or Space on the focused name, turns it into a text field, as File > Rename does. Shows nothing
 * while no doc is open.
 */
export function DocsName({ className }: { className?: string }) {
  const { t } = useDocsI18n();
  const { state, calls, renameEnabled, renaming, setRenaming } = useDocs();
  const { name } = state;
  if (name === null) {
    return null;
  }
  const renameLabel = t("common.rename");
  if (!renameEnabled) {
    return (
      <h1 className={cn("truncate", NAME_TEXT, className)}>
        {shownName(name)}
      </h1>
    );
  }
  return (
    <h1 className={cn("-mx-1.5 -my-0.5 flex min-w-0", NAME_TEXT, className)}>
      {renaming ? (
        <NameField
          name={name}
          label={renameLabel}
          onDone={(typed, byKey) => {
            setRenaming(false);
            const next = typed === null ? null : typedName(typed, name);
            if (next !== null) {
              calls.rename(next);
            }
            // Enter and Escape go back to the document, as in Word and Google Docs; a click
            // elsewhere leaves the focus where the click put it.
            if (byKey) {
              calls.focusPages();
            }
          }}
        />
      ) : (
        <button
          type="button"
          title={renameLabel}
          className="min-w-0 cursor-text truncate rounded-md px-1.5 py-0.5 text-left hover:ring-1 hover:ring-border hover:ring-inset focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring"
          onClick={() => {
            setRenaming(true);
          }}
        >
          {shownName(name)}
        </button>
      )}
    </h1>
  );
}
