import { useState, type SyntheticEvent } from "react";
import { commandIsCmd, shortcutRows, TARGETS } from "@f-office/docs/chrome";
import { DocsWordmark } from "./brand.js";
import { useDocs, useDocsInternal } from "./docs-provider.js";
import { useDocsI18n } from "./i18n.js";
import {
  submitFidelityCheck,
  type FidelityAccessMode,
  type ReportFidelityContext,
  type ReportFidelityResult,
  type ResolvedReportFidelity,
} from "./report-fidelity.js";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
} from "./ui/dialog.js";

export { DocsWordmark } from "./brand.js";

function Shortcuts() {
  const { t } = useDocsI18n();
  const mac = commandIsCmd(navigator.userAgent);
  return (
    <>
      <DialogTitle>{t("common.keyboardShortcuts")}</DialogTitle>
      <DialogDescription>{t("viewer.shortcuts.description")}</DialogDescription>
      <table className="text-sm">
        <tbody>
          {shortcutRows(mac, t).map(([keys, action]) => (
            <tr key={keys} className="border-t border-border">
              <td className="py-1.5 pr-4 font-mono text-xs">{keys}</td>
              <td className="py-1.5">{action}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </>
  );
}

function About() {
  const { t } = useDocsI18n();
  return (
    <>
      <DialogTitle className="sr-only">{t("common.aboutFOffice")}</DialogTitle>
      <DocsWordmark className="h-8 w-auto self-start" />
      <DialogDescription>{t("viewer.about.description")}</DialogDescription>
    </>
  );
}

function Problem({ title, why }: { title: string; why: string }) {
  return (
    <>
      <DialogTitle>{title}</DialogTitle>
      <DialogDescription>{why}</DialogDescription>
    </>
  );
}

function Advanced({
  target,
  setTarget,
}: {
  target: string;
  setTarget: (id: string) => void;
}) {
  const { t } = useDocsI18n();
  return (
    <>
      <DialogTitle>{t("viewer.advanced.title")}</DialogTitle>
      <DialogDescription>{t("viewer.advanced.description")}</DialogDescription>
      <label className="flex items-center gap-3 text-sm">
        {t("viewer.advanced.target")}
        <select
          className="h-9 rounded-md border border-border bg-transparent px-2"
          value={target}
          onChange={(event) => {
            setTarget(event.target.value);
          }}
        >
          {TARGETS.map((option) => (
            <option key={option.id} value={option.id}>
              {option.label}
            </option>
          ))}
        </select>
      </label>
    </>
  );
}

function ReportFidelity({
  config,
  closeDialog,
}: {
  config: ResolvedReportFidelity;
  closeDialog: () => void;
}) {
  const { t } = useDocsI18n();
  const { state, target } = useDocs();
  const { file } = useDocsInternal();
  const defaultPage = state.pageCount > 0 ? String(state.page + 1) : "";
  const [affectedPages, setAffectedPages] = useState(defaultPage);
  const [note, setNote] = useState("");
  const [accessMode, setAccessMode] = useState<FidelityAccessMode>(
    config.defaultAccessMode,
  );
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<ReportFidelityResult | null>(null);

  // A doc whose download still runs has no bytes to report yet.
  const bytes = file?.bytes ?? null;
  if (file === null || bytes === null) {
    return null;
  }

  const handleSubmit = (event: SyntheticEvent) => {
    event.preventDefault();
    if (submitting) {
      return;
    }
    setSubmitting(true);
    setError(null);
    const context: ReportFidelityContext = {
      name: file.name,
      bytes: new Uint8Array(bytes),
      pageCount: state.pageCount,
      currentPage: state.page + 1,
      affectedPages,
      note,
      accessMode,
      fidelity: state.fidelity,
      target,
      fonts: state.fonts,
    };

    const run = async () => {
      if (config.onReport) {
        await config.onReport(context);
        closeDialog();
        return;
      }
      const created = await submitFidelityCheck(config, context);
      setResult(created);
      window.open(created.manageUrl, "_blank", "noopener,noreferrer");
    };

    void run().then(
      () => {
        setSubmitting(false);
      },
      (err: unknown) => {
        setSubmitting(false);
        setError(err instanceof Error ? err.message : String(err));
      },
    );
  };

  if (result !== null) {
    return (
      <>
        <DialogTitle>{t("viewer.report.startedTitle")}</DialogTitle>
        <DialogDescription>
          {t("viewer.report.startedDescription", { name: file.name })}
        </DialogDescription>
        <div className="flex flex-wrap items-center justify-end gap-2 pt-2">
          <a
            href={result.manageUrl}
            target="_blank"
            rel="noopener noreferrer"
            className="inline-flex h-9 items-center rounded-md bg-primary px-3 text-sm font-medium text-primary-foreground transition-opacity hover:opacity-90"
          >
            {t("viewer.report.openCheck")}
          </a>
          <button
            type="button"
            onClick={closeDialog}
            className="inline-flex h-9 items-center rounded-md border border-border px-3 text-sm font-medium transition-colors hover:bg-accent"
          >
            {t("common.done")}
          </button>
        </div>
      </>
    );
  }

  return (
    <form onSubmit={handleSubmit} className="flex flex-col gap-3">
      <DialogTitle>{t("viewer.report.title")}</DialogTitle>
      <DialogDescription>
        {t("viewer.report.description", { name: file.name })}
      </DialogDescription>

      <label className="flex flex-col gap-1 text-sm">
        <span className="text-xs font-medium text-muted-foreground">
          {t("viewer.report.affectedPages")}
        </span>
        <input
          type="text"
          value={affectedPages}
          onChange={(event) => {
            setAffectedPages(event.target.value);
          }}
          placeholder={t("viewer.report.affectedPlaceholder")}
          maxLength={128}
          className="h-9 rounded-md border border-border bg-transparent px-2.5 text-sm"
        />
      </label>

      <label className="flex flex-col gap-1 text-sm">
        <span className="text-xs font-medium text-muted-foreground">
          {t("viewer.report.noteLabel")}
        </span>
        <textarea
          rows={3}
          value={note}
          onChange={(event) => {
            setNote(event.target.value);
          }}
          placeholder={t("viewer.report.notePlaceholder")}
          maxLength={4000}
          className="rounded-md border border-border bg-transparent p-2.5 text-sm"
        />
      </label>

      <fieldset className="flex flex-col gap-1.5 text-sm">
        <legend className="text-xs font-medium text-muted-foreground">
          {t("viewer.report.visibility")}
        </legend>
        <label className="flex items-center gap-2 text-xs">
          <input
            type="radio"
            name="fidelity-access-mode"
            value="private"
            checked={accessMode === "private"}
            onChange={() => {
              setAccessMode("private");
            }}
          />
          <span>{t("viewer.report.privateOption")}</span>
        </label>
        <label className="flex items-center gap-2 text-xs">
          <input
            type="radio"
            name="fidelity-access-mode"
            value="public_link"
            checked={accessMode === "public_link"}
            onChange={() => {
              setAccessMode("public_link");
            }}
          />
          <span>{t("viewer.report.publicLinkOption")}</span>
        </label>
      </fieldset>

      {error !== null && (
        <p role="alert" className="text-xs text-destructive">
          {error}
        </p>
      )}

      <div className="flex items-center justify-end gap-2 pt-1">
        <button
          type="button"
          onClick={closeDialog}
          disabled={submitting}
          className="inline-flex h-9 items-center rounded-md border border-border px-3 text-sm font-medium transition-colors hover:bg-accent disabled:opacity-50"
        >
          {t("common.cancel")}
        </button>
        <button
          type="submit"
          disabled={submitting}
          className="inline-flex h-9 items-center rounded-md bg-primary px-3 text-sm font-medium text-primary-foreground transition-opacity hover:opacity-90 disabled:opacity-50"
        >
          {submitting
            ? t("viewer.report.uploading")
            : t("viewer.compareWithWord")}
        </button>
      </div>
    </form>
  );
}

/** Dialogs opened from {@link DocsMenuBar}, {@link DocsFidelityPill}, or file-open errors, bound to {@link useDocs}. */
export function DocsDialogs() {
  const { dialog, closeDialog, calls, target, setTarget } = useDocs();
  const { reportFidelity } = useDocsInternal();
  return (
    <Dialog
      open={dialog !== null}
      onOpenChange={(open) => {
        if (!open) {
          closeDialog();
        }
      }}
    >
      <DialogContent
        onCloseAutoFocus={(event) => {
          event.preventDefault();
          calls.focusPages();
        }}
      >
        {dialog === "shortcuts" && <Shortcuts />}
        {dialog === "about" && <About />}
        {dialog === "advanced" && (
          <Advanced target={target} setTarget={setTarget} />
        )}
        {dialog === "report-fidelity" && reportFidelity !== null && (
          <ReportFidelity config={reportFidelity} closeDialog={closeDialog} />
        )}
        {typeof dialog === "object" && dialog !== null && (
          <Problem title={dialog.title} why={dialog.problem} />
        )}
      </DialogContent>
    </Dialog>
  );
}
