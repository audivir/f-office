import {
  fixedValue,
  type CommandId,
  type FidelityReport,
  type FontMode,
  type OpenProgress,
} from "@f-office/docs/chrome";
import type { Theme } from "./theme.js";

/** Dialogs opened from the menu bar or fidelity popover. */
export type DialogKind = "shortcuts" | "about" | "advanced" | "report-fidelity";

/** Currently visible dialog: a menu dialog, or a problem with its title and its reason. */
export type ShownDialog =
  DialogKind | { readonly title: string; readonly problem: string };

/** Document and UI chrome state exposed by {@link useDocs}. */
export type ChromeState = {
  readonly name: string | null;
  readonly note: string | null;
  readonly selected: boolean;
  readonly outline: boolean;
  readonly zoom: string;
  /** Numeric zoom factor matching the active view (`1` = 100%). */
  readonly zoomFactor: number;
  readonly zoomSteps: readonly number[];
  readonly page: number;
  readonly pageCount: number;
  /** Whether full-document layout has finished (`false` while remaining pages stream). */
  readonly layoutComplete: boolean;
  /** Whether the open document is empty: its layout is complete and no page draws anything. */
  readonly empty: boolean;
  /** Active loading/pagination progress snapshot, or `null` when idle. */
  readonly progress: OpenProgress | null;
  /** Typed rendering fidelity report once layout completes, or `null` when unavailable. */
  readonly fidelity: FidelityReport | null;
  readonly theme: Theme;
  readonly fonts: FontMode;
  /** Whether the browser supports reading locally installed fonts. */
  readonly installedFonts: boolean;
};

/** Actions exposed by {@link useDocs} for menus, toolbars, and custom headers. */
export type ChromeCalls = {
  /** Runs a command from the shared command table. */
  readonly run: (id: CommandId) => void;
  readonly setOutline: (open: boolean) => void;
  readonly setZoom: (value: string) => void;
  /** Scrolls to a 0-based page index. */
  readonly goToPage: (page: number) => void;
  readonly setTheme: (theme: Theme) => void;
  /** Switches between open fonts and locally installed fonts. */
  readonly setFonts: (mode: FontMode) => void;
  /** Returns keyboard focus to the document pages. */
  readonly focusPages: () => void;
  /**
   * Gives the open doc a new file name, as the user does in the title, without opening it again:
   * the title, the tab, the copy kept in the browser and the names of downloads follow. A name
   * that is empty or equal to the old one changes nothing. Then calls the provider's `onRename`.
   */
  readonly rename: (name: string) => void;
};

/** Option in the zoom select and zoom menu. */
export type ZoomOption = { readonly value: string; readonly label: string };

function percent(factor: number): string {
  return `${String(Math.round(factor * 100))}%`;
}

/** Zoom menu options: fit modes, discrete steps, and any intermediate pinch zoom factor. */
export function zoomOptions(
  steps: readonly number[],
  value: string,
  labels?: { readonly fitWidth: string; readonly fitPage: string },
): ZoomOption[] {
  const options = [
    { value: "fit-width", label: labels?.fitWidth ?? "Fit width" },
    { value: "fit-page", label: labels?.fitPage ?? "Fit page" },
    ...steps.map((step) => ({ value: fixedValue(step), label: percent(step) })),
  ];
  if (value.startsWith("fixed:") && !options.some((o) => o.value === value)) {
    options.push({
      value,
      label: percent(Number(value.slice("fixed:".length))),
    });
  }
  return options;
}
