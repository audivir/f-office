import { createDocsTranslator, type DocsTranslator } from "../i18n.js";
import type { ZoomKind } from "./protocol.js";

const DEFAULT_T = createDocsTranslator();

/** The controls of the element's own bar, and its status and search bar. */
export type Controls = {
  readonly header: HTMLElement;
  readonly name: HTMLElement;
  readonly pageLabel: Text;
  readonly page: HTMLInputElement;
  readonly count: HTMLElement;
  readonly zoomOut: HTMLButtonElement;
  readonly zoom: HTMLSelectElement;
  readonly zoomIn: HTMLButtonElement;
  readonly status: HTMLElement;
  readonly search: SearchControls;
};

/** The controls of the search bar, which Ctrl+F opens over the top right of the pages. */
export type SearchControls = {
  readonly bar: HTMLElement;
  readonly query: HTMLInputElement;
  readonly found: HTMLElement;
  readonly previous: HTMLButtonElement;
  readonly next: HTMLButtonElement;
  readonly close: HTMLButtonElement;
};

function make<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: Partial<
    Record<"className" | "textContent" | "title" | "type", string>
  > = {},
): HTMLElementTagNameMap[K] {
  return Object.assign(document.createElement(tag), props);
}

function button(text: string, label: string): HTMLButtonElement {
  const control = make("button", {
    textContent: text,
    title: label,
    type: "button",
  });
  control.setAttribute("aria-label", label);
  return control;
}

/** The element's own bar, which `chrome="none"` hides: the file name, the page of the count,
 * and the zoom; and the status and the search bar, which stand over the pages. */
export function toolbar(t: DocsTranslator = DEFAULT_T): Controls {
  const name = make("span", { className: "name" });
  const page = make("input", { type: "number" });
  page.min = "1";
  const pageLabel = document.createTextNode(t("common.page"));
  const count = make("span");
  const pager = make("span", { className: "pager" });
  pager.append(pageLabel, page, "/", count);
  const zoomOut = button("−", t("common.zoom.out"));
  const zoom = make("select");
  const zoomIn = button("+", t("common.zoom.in"));
  const zooms = make("span", { className: "zoom" });
  zooms.append(zoomOut, zoom, zoomIn);
  const status = make("span", { className: "status" });
  status.setAttribute("role", "status");
  const search = searchBar(t);
  const header = make("header");
  header.append(name, pager, zooms);
  const controls: Controls = {
    header,
    name,
    pageLabel,
    page,
    count,
    zoomOut,
    zoom,
    zoomIn,
    status,
    search,
  };
  updateToolbarLabels(controls, t);
  return controls;
}

/** Updates all user-facing labels and ARIA attributes of the built-in toolbar and search bar. */
export function updateToolbarLabels(
  controls: Controls,
  t: DocsTranslator,
): void {
  const pageWord = t("common.page");
  controls.pageLabel.data = pageWord;
  controls.page.setAttribute("aria-label", pageWord);
  const zoomOutLabel = t("common.zoom.out");
  controls.zoomOut.title = zoomOutLabel;
  controls.zoomOut.setAttribute("aria-label", zoomOutLabel);
  controls.zoom.setAttribute("aria-label", t("common.zoom"));
  const zoomInLabel = t("common.zoom.in");
  controls.zoomIn.title = zoomInLabel;
  controls.zoomIn.setAttribute("aria-label", zoomInLabel);
  for (const opt of controls.zoom.options) {
    if (opt.value === "fit-width") {
      opt.text = t("common.zoom.fitWidth");
    } else if (opt.value === "fit-page") {
      opt.text = t("common.zoom.fitPage");
    }
  }
  const findLabel = t("common.findInDocument");
  controls.search.query.setAttribute("aria-label", findLabel);
  controls.search.query.placeholder = findLabel;
  const prevLabel = t("common.previousMatch");
  controls.search.previous.title = prevLabel;
  controls.search.previous.setAttribute("aria-label", prevLabel);
  const nextLabel = t("common.nextMatch");
  controls.search.next.title = nextLabel;
  controls.search.next.setAttribute("aria-label", nextLabel);
  const closeLabel = t("viewer.search.close");
  controls.search.close.title = closeLabel;
  controls.search.close.setAttribute("aria-label", closeLabel);
}

/** The search bar, hidden until Ctrl+F: the query, the count of matches, the steps and the
 * close button. */
function searchBar(t: DocsTranslator): SearchControls {
  const query = make("input", { type: "search" });
  const findLabel = t("common.findInDocument");
  query.setAttribute("aria-label", findLabel);
  query.placeholder = findLabel;
  const found = make("span", { className: "found" });
  found.setAttribute("aria-live", "polite");
  const previous = button("↑", t("common.previousMatch"));
  const next = button("↓", t("common.nextMatch"));
  const close = button("×", t("viewer.search.close"));
  const bar = make("span", { className: "search" });
  bar.setAttribute("role", "search");
  bar.hidden = true;
  bar.append(query, found, previous, next, close);
  return { bar, query, found, previous, next, close };
}

/** The count of matches that the search bar shows: the current match of all, none for an
 * empty query. */
export function foundText(
  query: string,
  count: number,
  current: number | null,
  t: DocsTranslator = DEFAULT_T,
): string {
  if (query === "") {
    return "";
  }
  if (count === 0) {
    return t("common.noResults");
  }
  return t("common.matchOfTotal", {
    current: (current ?? 0) + 1,
    total: count,
  });
}

function option(text: string, value: string): HTMLOptionElement {
  return Object.assign(document.createElement("option"), { text, value });
}

/** The value of the zoom option of a fixed factor. */
export function fixedValue(factor: number): string {
  return `fixed:${String(factor)}`;
}

/** Fills the zoom choice with the two fits and the steps of the viewer core. */
export function fillZoom(
  select: HTMLSelectElement,
  steps: readonly number[],
  t: DocsTranslator = DEFAULT_T,
): void {
  const options = [
    option(t("common.zoom.fitWidth"), "fit-width"),
    option(t("common.zoom.fitPage"), "fit-page"),
    ...steps.map((step) =>
      option(`${String(Math.round(step * 100))}%`, fixedValue(step)),
    ),
  ];
  select.replaceChildren(...options);
}

/** Reads a zoom option as the kind and the factor of a zoom. */
export function readZoom(value: string): { zoom: ZoomKind; factor: number } {
  if (value === "fit-width" || value === "fit-page") {
    return { zoom: value, factor: 1 };
  }
  return { zoom: "fixed", factor: Number(value.slice("fixed:".length)) };
}

/**
 * Shows the zoom in the choice: the fit when one is chosen, else the step of the factor, or
 * a choice of its own for a factor between the steps.
 */
export function showZoom(
  select: HTMLSelectElement,
  kind: ZoomKind,
  factor: number,
): void {
  const value = kind === "fixed" ? fixedValue(factor) : kind;
  if (![...select.options].some((option) => option.value === value)) {
    select.querySelector("option[data-between]")?.remove();
    const between = option(`${String(Math.round(factor * 100))}%`, value);
    between.dataset["between"] = "";
    select.append(between);
  }
  select.value = value;
}

/** The calls that the bar's controls make. */
export type BarCalls = {
  goToPage: (index: number) => void;
  setZoom: (zoom: ZoomKind, factor: number) => void;
  zoomStep: (inward: boolean) => void;
};

/** Makes the controls of the bar call `calls`. */
export function listenToBar(controls: Controls, calls: BarCalls): void {
  controls.page.addEventListener("change", () => {
    calls.goToPage(Number(controls.page.value) - 1);
  });
  controls.zoom.addEventListener("change", () => {
    const { zoom, factor } = readZoom(controls.zoom.value);
    calls.setZoom(zoom, factor);
  });
  controls.zoomIn.addEventListener("click", () => {
    calls.zoomStep(true);
  });
  controls.zoomOut.addEventListener("click", () => {
    calls.zoomStep(false);
  });
}
