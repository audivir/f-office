import { FilePlusIcon, FileUpIcon } from "lucide-react";
import { DocsWordmark } from "./dialogs.js";
import { useDocs } from "./docs-provider.js";
import { useDocsI18n } from "./i18n.js";

/**
 * Empty start view shown when no document is open: Blank document, which runs the command New
 * as File > New does, and a drop zone with the file picker.
 */
export function DocsStart() {
  const { calls } = useDocs();
  const { t } = useDocsI18n();
  return (
    <div className="flex h-full flex-col items-center justify-center gap-10 overflow-auto p-6">
      <DocsWordmark className="h-10 w-auto sm:h-14" />
      <div className="flex w-full max-w-xl flex-col gap-4">
        <button
          type="button"
          className="flex items-center justify-center gap-3 rounded-2xl border border-border px-6 py-4 text-lg font-medium hover:border-primary focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
          onClick={() => {
            calls.run("new");
          }}
        >
          <FilePlusIcon className="size-6 text-primary" aria-hidden="true" />
          {t("viewer.start.blankDocument")}
        </button>
        <button
          type="button"
          className="flex w-full flex-col items-center gap-3 rounded-2xl border-2 border-dashed border-border bg-[var(--f-office-drop)] px-6 py-14 text-center hover:border-primary focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
          onClick={() => {
            calls.run("open");
          }}
        >
          <FileUpIcon className="size-10 text-primary" aria-hidden="true" />
          <span className="text-lg font-medium">
            {t("viewer.start.openOrDrop")}
          </span>
          <span className="text-sm text-muted-foreground">
            {t("viewer.start.staysInBrowser")}
          </span>
        </button>
      </div>
    </div>
  );
}
