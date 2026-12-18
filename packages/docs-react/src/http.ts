/**
 * Wasm-free React UI exports from `@f-office/docs-react` for HTTP-backed shells
 * (such as `@f-office/app` embedded in `foffice serve`).
 *
 * Imports zero `@f-office/docs/element`, `@f-office/docs/worker`, or `@f-office/core`
 * modules so consumer bundles stay strictly zero-Wasm.
 */
export {
  DOCS_REACT_ENGLISH_MESSAGES,
  DocsI18nProvider,
  useDocsI18n,
  type DocsI18nProviderProps,
  type DocsI18nValue,
  type DocsReactMessageKey,
  type MessageKey,
  type Messages,
  type MessageValues,
  type PartialMessages,
  type Translate,
} from "./i18n.js";
export { DocsMark, DocsWordmark } from "./brand.js";
export {
  numericZoomOptions,
  PageControls,
  ThemeButton,
  type NumericZoomOption,
  type PageControlsProps,
  type ThemeButtonProps,
} from "./controls.js";
export {
  centeredScrollTop,
  edgeHintArrow,
  edgeHintFor,
  edgeHintLabel,
  edgeHintText,
  type EdgeHint,
  type EditSpan,
} from "./edge-hint.js";
export { FidelityPill, type FidelityPillProps } from "./fidelity-pill.js";
export {
  CrispPageImage,
  formatAddresses,
  HttpDocumentCanvas,
  type HttpCanvasDocument,
  type HttpCanvasSelection,
  type HttpDocumentCanvasProps,
} from "./http-canvas.js";
export {
  PageHud,
  ZoomHud,
  type PageHudProps,
  type ZoomHudProps,
} from "./page-zoom-hud.js";
export {
  extractSelectionFromDom,
  lineCopySeparator,
  measureLineScaleX,
  textLayerFontSizePx,
  type NativeSelectionSummary,
} from "./text-layer.js";
export {
  applyTheme,
  DEFAULT_THEME_STORAGE_KEY,
  loadTheme,
  nextTheme,
  saveTheme,
  THEME_NAMES,
  THEMES,
  type StorageLike,
  type Theme,
} from "./theme.js";
export { useDocsTheme, type UseDocsThemeOptions } from "./use-docs-theme.js";
export {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
} from "./ui/dialog.js";
export {
  Popover,
  PopoverClose,
  PopoverContent,
  PopoverTrigger,
} from "./ui/popover.js";
export { PortalThemeContext, usePortalTheme } from "./ui/portal-theme.js";
export { cn } from "./ui/utils.js";
export {
  applyZoomAnchor,
  captureViewportCenterAnchor,
  captureZoomAnchor,
  clampZoom,
  DPI_DEBOUNCE_MS,
  targetRenderDpi,
  useAnchoredZoom,
  useDebouncedDpi,
  wheelZoomScale,
  ZOOM_MAX,
  ZOOM_MIN,
  type UseAnchoredZoomOptions,
  type ZoomAnchor,
} from "./zoom-anchor.js";
