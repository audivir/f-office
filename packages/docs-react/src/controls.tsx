import { CheckIcon, MonitorIcon, MoonIcon, SunIcon } from "lucide-react";
import { useState } from "react";
import { useDocsI18n, type DocsReactMessageKey } from "./i18n.js";
import type { Theme } from "./theme.js";
import { Popover, PopoverContent, PopoverTrigger } from "./ui/popover.js";
import { cn } from "./ui/utils.js";

const THEME_OPTIONS: readonly {
  readonly value: Theme;
  readonly labelKey: DocsReactMessageKey;
  readonly Icon: typeof SunIcon;
}[] = [
  { value: "light", labelKey: "common.theme.light", Icon: SunIcon },
  { value: "dark", labelKey: "common.theme.dark", Icon: MoonIcon },
  { value: "system", labelKey: "common.theme.system", Icon: MonitorIcon },
];

const THEME_KEY_MAP: Record<Theme, DocsReactMessageKey> = {
  light: "common.theme.light",
  dark: "common.theme.dark",
  system: "common.theme.system",
};

export interface NumericZoomOption {
  readonly value: string;
  readonly label: string;
}

export interface PageControlsProps {
  /** 1-based current page number. */
  readonly currentPage: number;
  readonly pageCount: number;
  readonly layoutComplete?: boolean;
  /** Selected value for the zoom `<select>`. */
  readonly zoomValue: string;
  readonly zoomOptions: readonly NumericZoomOption[];
  readonly onZoomChange: (value: string) => void;
  readonly className?: string;
}

/** Pure compact page indicator and zoom dropdown shared across Wasm and HTTP surfaces. */
export function PageControls({
  currentPage,
  pageCount,
  layoutComplete = true,
  zoomValue,
  zoomOptions,
  onZoomChange,
  className,
}: PageControlsProps) {
  const { t } = useDocsI18n();
  return (
    <div
      className={cn(
        "hidden shrink-0 items-center gap-3 text-sm text-muted-foreground md:flex",
        className,
      )}
    >
      <span className="tabular-nums">
        {t(
          layoutComplete ? "common.pageOfTotal" : "common.pageOfTotalStreaming",
          { current: currentPage, total: pageCount },
        )}
      </span>
      <select
        aria-label={t("common.zoom")}
        className="h-8 rounded-md border border-border bg-transparent px-2 text-foreground focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
        value={zoomValue}
        onChange={(event) => {
          onZoomChange(event.target.value);
        }}
      >
        {zoomOptions.map((option) => (
          <option key={option.value} value={option.value}>
            {option.label}
          </option>
        ))}
      </select>
    </div>
  );
}

/** Builds numeric zoom options (e.g. `50%`..`200%`) plus any custom current factor. */
export function numericZoomOptions(
  steps: readonly number[],
  currentZoom: number,
): NumericZoomOption[] {
  const values = steps.includes(currentZoom)
    ? [...steps]
    : [...steps, currentZoom].sort((a, b) => a - b);
  return values.map((step) => ({
    value: String(step),
    label: `${String(Math.round(step * 100))}%`,
  }));
}

export interface ThemeButtonProps {
  readonly theme: Theme;
  readonly onThemeChange: (next: Theme) => void;
  readonly className?: string;
}

/**
 * Theme switcher showing the active appearance (Sun in light mode, Moon in dark mode — never a
 * monitor icon) with a compact 3-way popover for Light, Dark, and System.
 *
 * The page's style chooses the icon from the theme of the F-Office Docs root around the button,
 * so that a page rendered on a server shows the right icon before its script runs.
 */
export function ThemeButton({
  theme,
  onThemeChange,
  className,
}: ThemeButtonProps) {
  const { t } = useDocsI18n();
  const [open, setOpen] = useState(false);
  const label = t("common.theme.label", { theme: t(THEME_KEY_MAP[theme]) });

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <button
          type="button"
          className={cn(
            "grid size-10 shrink-0 place-items-center rounded-full text-muted-foreground transition-colors hover:bg-accent hover:text-foreground focus-visible:outline-2 focus-visible:outline-ring",
            open && "bg-accent text-foreground",
            className,
          )}
          aria-label={label}
          aria-haspopup="menu"
          title={label}
        >
          <SunIcon className="f-office-light-only size-5" aria-hidden="true" />
          <MoonIcon className="f-office-dark-only size-5" aria-hidden="true" />
        </button>
      </PopoverTrigger>
      <PopoverContent align="end" sideOffset={8} className="w-36 p-1">
        <div
          role="menu"
          aria-label={t("common.theme")}
          className="flex flex-col gap-0.5"
        >
          {THEME_OPTIONS.map(({ value, labelKey, Icon }) => {
            const active = theme === value;
            return (
              <button
                key={value}
                type="button"
                role="menuitemradio"
                aria-checked={active}
                onClick={() => {
                  onThemeChange(value);
                  setOpen(false);
                }}
                className={cn(
                  "flex h-8 w-full items-center gap-2 rounded-md px-2.5 text-left text-sm transition-colors hover:bg-accent focus-visible:bg-accent focus-visible:outline-none",
                  active
                    ? "font-medium text-popover-foreground"
                    : "text-muted-foreground hover:text-popover-foreground",
                )}
              >
                <Icon className="size-4 shrink-0" aria-hidden="true" />
                <span className="flex-1">{t(labelKey)}</span>
                {active ? (
                  <CheckIcon className="size-3.5 shrink-0" aria-hidden="true" />
                ) : null}
              </button>
            );
          })}
        </div>
      </PopoverContent>
    </Popover>
  );
}
