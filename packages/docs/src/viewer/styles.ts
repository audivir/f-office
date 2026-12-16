/**
 * The styles of the viewer element, in its shadow root. Every color is a custom property with a
 * light and a dark value, which the page's `color-scheme` picks, and an embedding page can set
 * them: a very light canvas, white pages with a thin border, an outline panel of soft pills, and
 * a search box over the top right of the pages. The paper stays white in the dark theme, as the
 * pages are drawn on it; only the chrome around it turns dark.
 */
/** Mounts the viewer shadow DOM structure (`header`, `body`, `scroller`, `area`, `print`). */
export function mountShadow(
  host: HTMLElement,
  scroller: HTMLElement,
): { root: ShadowRoot; area: HTMLElement; body: HTMLElement } {
  const root = host.attachShadow({ mode: "open" });
  const style = document.createElement("style");
  style.textContent = STYLES;
  const area = document.createElement("div");
  area.className = "area";
  scroller.className = "scroller";
  scroller.tabIndex = 0;
  scroller.append(area);
  const body = document.createElement("div");
  body.className = "body";
  root.append(style, body);
  return { root, area, body };
}

const VIEWER_FONT =
  'var(--f-office-viewer-font, "Arimo CF", system-ui, -apple-system, "Segoe UI", sans-serif)';

export const STYLES = `
:host {
  --f-office-viewer-back: light-dark(#f7f8fc, #141416);
  --f-office-viewer-bar: light-dark(#f7f8fc, #141416);
  --f-office-viewer-raised: light-dark(#ffffff, #232327);
  --f-office-viewer-ink: light-dark(#1d1d1f, #ecebe8);
  --f-office-viewer-muted: light-dark(#5a5d68, #b3b2ab);
  --f-office-viewer-line: light-dark(#dcdfe8, #36363c);
  --f-office-viewer-hover: light-dark(rgb(29 29 31 / 0.06), rgb(236 235 232 / 0.08));
  --f-office-viewer-accent: light-dark(#4137c8, #d697ff);
  --f-office-viewer-pill: light-dark(#ebe7fe, #33295a);
  --f-office-viewer-pill-ink: light-dark(#2d2591, #ecdfff);
  --f-office-viewer-paper: #ffffff;
  --f-office-viewer-handle: #4137c8;
  --f-office-viewer-page-line: light-dark(#d9dce5, #3c3c42);
  --f-office-viewer-selection: #a8c7fa;
  --f-office-viewer-match: #fde293;
  --f-office-viewer-current-match: #f9ab00;
  display: flex;
  flex-direction: column;
  min-height: 0;
  container-type: inline-size;
  color: var(--f-office-viewer-ink);
  background: var(--f-office-viewer-back);
  font: 14px/1.4 ${VIEWER_FONT};
}
header {
  display: flex;
  align-items: center;
  gap: 8px;
  height: 48px;
  padding: 0 12px;
  background: var(--f-office-viewer-bar);
}
:host([chrome="none"]) header { display: none; }
:host([chrome="none"]:not([outline-button])) .outline-open,
:host([outline-button="false"]) .outline-open { display: none; }
.name {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 16px;
}
.pager, .zoom { display: flex; align-items: center; gap: 4px; color: var(--f-office-viewer-muted); }
.pager input { width: 3.5em; text-align: right; }
button, select, input {
  height: 32px;
  padding: 0 10px;
  font: inherit;
  color: var(--f-office-viewer-ink);
  background: transparent;
  border: 1px solid var(--f-office-viewer-line);
  border-radius: 8px;
}
button { cursor: pointer; }
button:hover { background: var(--f-office-viewer-hover); }
/* The pages draw no ring when they have the focus, as Word's document area draws none: the
   selection shows where the focus is. A ring there would frame the whole document area. */
button:focus-visible, select:focus-visible, input:focus-visible {
  outline: 2px solid var(--f-office-viewer-accent);
  outline-offset: 1px;
}
.scroller:focus-visible { outline: none; }
svg {
  width: 20px;
  height: 20px;
  fill: none;
  stroke: currentColor;
  stroke-width: 2;
  stroke-linecap: round;
  stroke-linejoin: round;
}
.body { position: relative; flex: 1; display: flex; min-height: 0; }
aside {
  width: 264px;
  flex: none;
  overflow: auto;
  padding: 8px 12px 16px;
  background: var(--f-office-viewer-bar);
}
aside[hidden], .outline-open[hidden] { display: none; }
.outline-top { display: flex; flex-direction: column; align-items: flex-start; gap: 12px; padding: 4px 0 8px; }
.outline-top h2 { margin: 0 8px; font-size: 14px; font-weight: 500; }
.outline-close, .outline-open {
  display: grid;
  place-items: center;
  width: 40px;
  height: 40px;
  padding: 0;
  border: 0;
  border-radius: 50%;
}
.outline-open {
  position: absolute;
  top: 12px;
  left: 12px;
  z-index: 3;
  background: var(--f-office-viewer-raised);
  box-shadow: 0 1px 3px rgb(0 0 0 / 0.2);
}
nav button {
  display: block;
  width: 100%;
  height: auto;
  min-height: 36px;
  margin: 2px 0;
  padding: 8px 12px 8px calc(12px + var(--level, 0) * 16px);
  overflow: hidden;
  text-align: left;
  text-overflow: ellipsis;
  white-space: nowrap;
  border: 0;
  border-radius: 999px;
}
nav button[aria-current="true"] {
  font-weight: 500;
  color: var(--f-office-viewer-pill-ink);
  background: var(--f-office-viewer-pill);
}
.outline-empty { margin: 4px 12px; font-size: 12px; font-style: italic; color: var(--f-office-viewer-muted); }
@container (max-width: 639px) {
  aside {
    position: absolute;
    inset: 0 auto 0 0;
    z-index: 4;
    width: min(300px, 85%);
    box-shadow: 0 8px 24px rgb(0 0 0 / 0.25);
  }
}
.scroller {
  flex: 1;
  overflow: auto;
  background: var(--f-office-viewer-back);
  touch-action: pan-x pan-y;
  -webkit-touch-callout: none;
  user-select: none;
}
.area { position: relative; overflow: clip; }
.layer { position: absolute; inset: 0; }
.page {
  position: absolute;
  background: var(--f-office-viewer-paper);
  box-shadow: 0 0 0 1px var(--f-office-viewer-page-line);
}
.page canvas { display: block; width: 100%; height: 100%; }
.scroller.over-text { cursor: text; }
.scroller.over-link { cursor: pointer; }
.handles { position: absolute; inset: 0; z-index: 2; pointer-events: none; }
.handles[hidden], .handle[hidden], .copy[hidden] { display: none; }
.handle {
  position: absolute;
  width: 2px;
  margin-left: -1px;
  background: var(--f-office-viewer-handle);
  pointer-events: auto;
  touch-action: none;
}
.knob {
  position: absolute;
  left: -8px;
  width: 18px;
  height: 18px;
  border-radius: 50%;
  background: var(--f-office-viewer-handle);
}
.knob::before { content: ""; position: absolute; }
.handle.start .knob { bottom: 100%; }
.handle.start .knob::before { inset: -12px -12px 0; }
.handle.end .knob { top: 100%; }
.handle.end .knob::before { inset: 0 -12px -12px; }
.handle.across { height: 2px; margin: -1px 0 0; }
.handle.across .knob { top: -8px; bottom: auto; left: auto; }
.handle.across.start .knob { right: 100%; }
.handle.across.start .knob::before { inset: -12px 0 -12px -12px; }
.handle.across.end .knob { left: 100%; }
.handle.across.end .knob::before { inset: -12px -12px -12px 0; }
.copy {
  position: absolute;
  height: 36px;
  padding: 0 16px;
  pointer-events: auto;
  background: var(--f-office-viewer-raised);
  border: 1px solid var(--f-office-viewer-line);
  border-radius: 18px;
  box-shadow: 0 2px 8px rgb(0 0 0 / 0.15);
}
.reading { position: absolute; inset: 0; pointer-events: none; }
.print { display: none; }
@media print {
  :host { display: block; height: auto; overflow: visible; background: #fff; }
  header, .body { display: none !important; }
  .print { display: block; }
  .sheet { display: block; max-width: 100%; max-height: 100vh; object-fit: contain; object-position: top left; margin: 0; break-after: page; }
  .sheet:last-child { break-after: auto; }
  p.sheet { padding: 1in; font: 12pt ${VIEWER_FONT}; color: #000; }
}
.reading section { position: absolute; }
.reading .text { position: absolute; inset: 0; overflow: hidden; clip-path: inset(50%); white-space: pre-wrap; }
.reading .link { position: absolute; z-index: 2; outline: none; }
.reading .link span { position: absolute; border-radius: 2px; }
.reading .link:focus-visible span { outline: 2px solid var(--f-office-viewer-accent); outline-offset: 1px; }
.marks { position: absolute; inset: 0; z-index: 1; pointer-events: none; mix-blend-mode: multiply; }
.mark { position: absolute; }
.empty-document { position: absolute; z-index: 1; box-sizing: border-box; padding: calc(72 * var(--f-office-pt, 1px)); pointer-events: none; color: #80868b; font: calc(11 * var(--f-office-pt, 1px)) / 1.5 ${VIEWER_FONT}; }
.empty-document[hidden] { display: none; }
.mark.selection { background: var(--f-office-viewer-selection); }
.mark.match { background: var(--f-office-viewer-match); }
.mark.match.current { background: var(--f-office-viewer-current-match); }
.search {
  position: absolute;
  top: 12px;
  right: 16px;
  z-index: 3;
  display: flex;
  align-items: center;
  gap: 4px;
  padding: 6px;
  background: var(--f-office-viewer-raised);
  border: 1px solid var(--f-office-viewer-line);
  border-radius: 12px;
  box-shadow: 0 2px 8px rgb(0 0 0 / 0.15);
}
.search[hidden] { display: none; }
.search input { width: min(14em, 40cqw); }
.found { min-width: 5em; color: var(--f-office-viewer-muted); white-space: nowrap; }
.status {
  position: absolute;
  top: 12px;
  left: 50%;
  z-index: 3;
  max-width: 80%;
  padding: 4px 12px;
  transform: translateX(-50%);
  color: var(--f-office-viewer-muted);
  background: var(--f-office-viewer-raised);
  border-radius: 999px;
  box-shadow: 0 1px 3px rgb(0 0 0 / 0.2);
}
.status:empty { display: none; }
.mirror {
  position: absolute;
  top: 0;
  left: 0;
  width: 1px;
  height: 1px;
  padding: 0;
  border: 0;
  opacity: 0;
  resize: none;
  overflow: hidden;
  pointer-events: none;
}
`;
