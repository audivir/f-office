import {
  useCallback,
  useEffect,
  useEffectEvent,
  useRef,
  type CSSProperties,
  type Ref,
} from "react";
import {
  defineFOfficeDocsElement,
  type DocsChrome,
  type DocsEvents,
  type DocsSource,
  type FidelityReport,
  type FOfficeDocsElement,
  type FontSource,
  type HighlightItem,
  type MarkupMode,
  type OpenProgress,
  type ZoomSetting,
} from "@f-office/docs";
import type { MenuRequest, View, ViewerFiles } from "@f-office/docs/chrome";
import { useDocsI18n, type PartialMessages } from "./i18n.js";

export type FOfficeDocsProps = {
  /** Ref to the underlying `<f-office-docs>` Custom Element (React 19 plain ref prop). */
  ref?: Ref<FOfficeDocsElement | null>;
  /** Document bytes, `ArrayBuffer`, or `File`/`Blob` to open. */
  source?: DocsSource | null;
  /** Display name for `source` (defaults to `source.name` for `File` or `"document.docx"`). */
  name?: string;
  /** Initial or controlled zoom setting (`"fit-width"`, `"fit-page"`, or numeric factor). */
  zoom?: ZoomSetting;
  /** Word layout target ID (`"word-win"`, `"word-web"`, `"word-mac"`). */
  target?: string | null;
  /** Built-in shadow DOM bar mode (`"none"` by default for headless embedding). */
  chrome?: DocsChrome;
  /** Show the built-in floating outline toggle button (`false` by default when `chrome="none"`, `true` when `chrome="full"`). */
  outlineButton?: boolean;
  /** Read-only mode (`true` by default). */
  readOnly?: boolean;
  /** Outline panel open state. */
  outlineOpen?: boolean;
  /** Custom font source (defaults to verified Compatifont CDN inside `<f-office-docs>`). */
  fontSource?: FontSource | null;
  /** Optional lazy per-page highlights (search hits, comments, notes). */
  highlights?: readonly HighlightItem[];
  /** Optional Word markup rendering mode (`"no-markup"` by default). */
  markupMode?: MarkupMode;
  /** Optional BCP-47 UI locale for built-in viewer chrome (defaults to enclosing `<DocsI18nProvider>` or `"en"`). */
  locale?: string;
  /** Optional partial message catalog overrides (falls back to built-in English defaults). */
  messages?: PartialMessages;
  /** Optional custom URLs for self-hosted WASM/glue/dictionaries. */
  moduleUrls?: Partial<ViewerFiles>;
  className?: string;
  style?: CSSProperties;
  onOpen?: (detail: DocsEvents["open"]) => void;
  onPagesChange?: (detail: DocsEvents["pageschange"]) => void;
  onProgress?: (progress: OpenProgress) => void;
  onFidelityChange?: (fidelity: FidelityReport | null) => void;
  onViewChange?: (view: View) => void;
  onPageChange?: (detail: DocsEvents["pagechange"]) => void;
  onOutlineChange?: (detail: DocsEvents["outlinechange"]) => void;
  onSelectionChange?: (detail: DocsEvents["selectionchange"]) => void;
  /** Called on page right-click / context menu; prevents default automatically when provided. */
  onMenu?: (request: MenuRequest) => void;
  onError?: (detail: DocsEvents["error"]) => void;
};

function assignRef(
  ref: Ref<FOfficeDocsElement | null> | undefined,
  value: FOfficeDocsElement | null,
): (() => void) | undefined {
  if (!ref) return undefined;
  if (typeof ref === "function") {
    return ref(value) ?? undefined;
  }
  ref.current = value;
  return undefined;
}

/**
 * Unopinionated React 19 wrapper around the `<f-office-docs>` Web Component.
 * Assumes zero UI chrome, menus, or styling framework.
 */
export function FOfficeDocs({
  ref,
  source,
  name,
  zoom,
  target,
  chrome = "none",
  outlineButton,
  readOnly = true,
  outlineOpen,
  fontSource,
  highlights,
  markupMode,
  locale,
  messages,
  moduleUrls,
  className,
  style,
  onOpen,
  onPagesChange,
  onProgress,
  onFidelityChange,
  onViewChange,
  onPageChange,
  onOutlineChange,
  onSelectionChange,
  onMenu,
  onError,
}: FOfficeDocsProps) {
  defineFOfficeDocsElement();
  const i18n = useDocsI18n();
  const effectiveLocale = locale ?? i18n.locale;
  const effectiveMessages = messages ?? i18n.messages;
  const elementRef = useRef<FOfficeDocsElement | null>(null);

  const handleOpen = useEffectEvent((event: Event) => {
    onOpen?.((event as CustomEvent<DocsEvents["open"]>).detail);
  });
  const handlePagesChange = useEffectEvent((event: Event) => {
    onPagesChange?.((event as CustomEvent<DocsEvents["pageschange"]>).detail);
  });
  const handleProgress = useEffectEvent((event: Event) => {
    onProgress?.((event as CustomEvent<DocsEvents["progress"]>).detail);
  });
  const handleFidelityChange = useEffectEvent((event: Event) => {
    onFidelityChange?.(
      (event as CustomEvent<DocsEvents["fidelitychange"]>).detail,
    );
  });
  const handleViewChange = useEffectEvent((event: Event) => {
    onViewChange?.((event as CustomEvent<DocsEvents["viewchange"]>).detail);
  });
  const handlePageChange = useEffectEvent((event: Event) => {
    onPageChange?.((event as CustomEvent<DocsEvents["pagechange"]>).detail);
  });
  const handleOutlineChange = useEffectEvent((event: Event) => {
    onOutlineChange?.(
      (event as CustomEvent<DocsEvents["outlinechange"]>).detail,
    );
  });
  const handleSelectionChange = useEffectEvent((event: Event) => {
    onSelectionChange?.(
      (event as CustomEvent<DocsEvents["selectionchange"]>).detail,
    );
  });
  const handleMenu = useEffectEvent((event: Event) => {
    if (!onMenu) return;
    event.preventDefault();
    onMenu((event as CustomEvent<DocsEvents["menu"]>).detail);
  });
  const handleError = useEffectEvent((event: Event) => {
    onError?.((event as CustomEvent<DocsEvents["error"]>).detail);
  });
  const applyPostOpen = useEffectEvent((el: FOfficeDocsElement) => {
    if (outlineOpen !== undefined) {
      el.outlineOpen = outlineOpen;
    }
    if (highlights !== undefined) {
      el.setDocsHighlights(highlights);
    }
    if (markupMode !== undefined) {
      void el.setMarkupMode(markupMode).catch(() => undefined);
    }
  });

  // React 19 callback ref with cleanup forwarding to caller's ref (zero extra state render).
  const attachRef = useCallback(
    (node: FOfficeDocsElement | null) => {
      elementRef.current = node;
      const refCleanup = assignRef(ref, node);
      return () => {
        elementRef.current = null;
        if (typeof refCleanup === "function") {
          refCleanup();
        } else {
          assignRef(ref, null);
        }
      };
    },
    [ref],
  );

  useEffect(() => {
    const el = elementRef.current;
    if (!el) return;
    el.addEventListener("open", handleOpen);
    el.addEventListener("pageschange", handlePagesChange);
    el.addEventListener("progress", handleProgress);
    el.addEventListener("fidelitychange", handleFidelityChange);
    el.addEventListener("viewchange", handleViewChange);
    el.addEventListener("pagechange", handlePageChange);
    el.addEventListener("outlinechange", handleOutlineChange);
    el.addEventListener("selectionchange", handleSelectionChange);
    el.addEventListener("menu", handleMenu);
    el.addEventListener("error", handleError);
    return () => {
      el.removeEventListener("open", handleOpen);
      el.removeEventListener("pageschange", handlePagesChange);
      el.removeEventListener("progress", handleProgress);
      el.removeEventListener("fidelitychange", handleFidelityChange);
      el.removeEventListener("viewchange", handleViewChange);
      el.removeEventListener("pagechange", handlePageChange);
      el.removeEventListener("outlinechange", handleOutlineChange);
      el.removeEventListener("selectionchange", handleSelectionChange);
      el.removeEventListener("menu", handleMenu);
      el.removeEventListener("error", handleError);
    };
  }, []);

  useEffect(() => {
    const el = elementRef.current;
    if (!el) return;
    el.readOnly = readOnly;
  }, [readOnly]);

  useEffect(() => {
    const el = elementRef.current;
    if (!el) return;
    el.locale = effectiveLocale;
    el.messages = effectiveMessages ?? null;
  }, [effectiveLocale, effectiveMessages]);

  useEffect(() => {
    const el = elementRef.current;
    if (!el || fontSource === undefined) return;
    el.fontSource = fontSource;
  }, [fontSource]);

  useEffect(() => {
    const el = elementRef.current;
    if (!el || outlineOpen === undefined) return;
    el.outlineOpen = outlineOpen;
  }, [outlineOpen]);

  useEffect(() => {
    const el = elementRef.current;
    if (!el || target === undefined) return;
    el.target = target;
  }, [target]);

  useEffect(() => {
    const el = elementRef.current;
    if (!el || highlights === undefined) return;
    el.setDocsHighlights(highlights);
  }, [highlights]);

  useEffect(() => {
    const el = elementRef.current;
    if (!el || markupMode === undefined) return;
    void el.setMarkupMode(markupMode).catch(() => undefined);
  }, [markupMode]);

  useEffect(() => {
    const el = elementRef.current;
    if (!el) return;
    if (!source) {
      void el.close().catch(() => undefined);
      return;
    }
    let cancelled = false;
    void el
      .openSource(source, name)
      .then(() => {
        if (!cancelled) {
          applyPostOpen(el);
        }
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [source, name]);

  return (
    <f-office-docs
      ref={attachRef}
      chrome={chrome}
      locale={effectiveLocale}
      read-only={readOnly ? "true" : "false"}
      {...(zoom !== undefined ? { zoom: String(zoom) } : {})}
      {...(outlineButton !== undefined
        ? { "outline-button": outlineButton ? "true" : "false" }
        : {})}
      {...(target ? { target } : {})}
      {...(moduleUrls?.module ? { module: moduleUrls.module } : {})}
      {...(moduleUrls?.wasm ? { wasm: moduleUrls.wasm } : {})}
      {...(moduleUrls?.dictionaries
        ? { dictionaries: moduleUrls.dictionaries }
        : {})}
      className={className}
      style={{ display: "block", width: "100%", height: "100%", ...style }}
    />
  );
}
