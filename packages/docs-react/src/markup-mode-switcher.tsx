import { CheckIcon, ChevronDownIcon, EyeIcon } from "lucide-react";
import { useState } from "react";
import type { MarkupMode } from "@f-office/docs";
import { useDocsI18n, type DocsReactMessageKey } from "./i18n.js";
import { Popover, PopoverContent, PopoverTrigger } from "./ui/popover.js";
import { cn } from "./ui/utils.js";

const MARKUP_KEYS: readonly {
  readonly value: MarkupMode;
  readonly labelKey: DocsReactMessageKey;
  readonly descKey: DocsReactMessageKey;
}[] = [
  {
    value: "no-markup",
    labelKey: "viewer.markup.no",
    descKey: "viewer.markup.noDesc",
  },
  {
    value: "simple-markup",
    labelKey: "viewer.markup.simple",
    descKey: "viewer.markup.simpleDesc",
  },
  {
    value: "all-markup",
    labelKey: "viewer.markup.all",
    descKey: "viewer.markup.allDesc",
  },
  {
    value: "original",
    labelKey: "viewer.markup.original",
    descKey: "viewer.markup.originalDesc",
  },
];

const MARKUP_LABEL_KEY: Record<MarkupMode, DocsReactMessageKey> = {
  "no-markup": "viewer.markup.no",
  "simple-markup": "viewer.markup.simple",
  "all-markup": "viewer.markup.all",
  original: "viewer.markup.original",
};

export interface MarkupModeSwitcherProps {
  readonly value: MarkupMode;
  readonly onChange: (mode: MarkupMode) => void;
  readonly disabled?: boolean;
  readonly className?: string;
}

/**
 * Toolbar dropdown switching between Word's four markup views:
 * `No Markup`, `Simple Markup`, `All Markup`, and `Original`.
 */
export function MarkupModeSwitcher({
  value,
  onChange,
  disabled = false,
  className,
}: MarkupModeSwitcherProps) {
  const { t } = useDocsI18n();
  const [open, setOpen] = useState(false);
  const currentLabel = t(MARKUP_LABEL_KEY[value]);

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <button
          type="button"
          disabled={disabled}
          aria-label={t("viewer.markup.aria", { label: currentLabel })}
          aria-haspopup="menu"
          className={cn(
            "inline-flex h-8 shrink-0 items-center gap-1.5 rounded-md border border-border bg-transparent px-2.5 text-sm text-foreground transition-colors hover:bg-accent focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring disabled:pointer-events-none disabled:opacity-50",
            open && "bg-accent",
            className,
          )}
        >
          <EyeIcon
            className="size-4 shrink-0 text-muted-foreground"
            aria-hidden="true"
          />
          <span>{currentLabel}</span>
          <ChevronDownIcon
            className="size-3.5 shrink-0 text-muted-foreground"
            aria-hidden="true"
          />
        </button>
      </PopoverTrigger>
      <PopoverContent align="end" sideOffset={8} className="w-64 p-1">
        <div
          role="menu"
          aria-label={t("viewer.markup.label")}
          className="flex flex-col gap-0.5"
        >
          {MARKUP_KEYS.map((option) => {
            const active = value === option.value;
            return (
              <button
                key={option.value}
                type="button"
                role="menuitemradio"
                aria-checked={active}
                onClick={() => {
                  onChange(option.value);
                  setOpen(false);
                }}
                className={cn(
                  "flex w-full items-start gap-2 rounded-md px-2.5 py-1.5 text-left transition-colors hover:bg-accent focus-visible:bg-accent focus-visible:outline-none",
                  active
                    ? "text-popover-foreground"
                    : "text-muted-foreground hover:text-popover-foreground",
                )}
              >
                <div className="min-w-0 flex-1">
                  <div
                    className={cn("text-sm leading-5", active && "font-medium")}
                  >
                    {t(option.labelKey)}
                  </div>
                  <div className="text-xs leading-4 text-muted-foreground">
                    {t(option.descKey)}
                  </div>
                </div>
                {active ? (
                  <CheckIcon
                    className="mt-0.5 size-4 shrink-0 text-primary"
                    aria-hidden="true"
                  />
                ) : null}
              </button>
            );
          })}
        </div>
      </PopoverContent>
    </Popover>
  );
}
