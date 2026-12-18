import { createDocsTranslator, type DocsTranslator } from "../i18n.js";
import { commandOfKey, type CommandId } from "./commands.js";
import type { Clock } from "./gesture.js";
import { Handles } from "./handles.js";
import { LinkShell } from "./links.js";
import { fromKeyboard, keyMenuPoint } from "./menu-keys.js";
import { linkOfElement } from "./page-links.js";
import { hitOf, listenToPointer } from "./pointer.js";
import type {
  Anchor,
  Frame,
  FromWorker,
  Link,
  MenuRequest,
  PointerInput,
  ToWorker,
} from "./protocol.js";
import { ReadingLayer } from "./reading.js";
import { foundText, type SearchControls } from "./toolbar.js";

/** How far an arrow key scrolls the pages, in CSS pixels. */
const ARROW_STEP = 40;
/** The share of the viewport's height that a page key scrolls. */
const PAGE_SHARE = 0.875;

/** The kinds of the worker's messages for the text of the shell. */
const TEXT_KINDS = ["selected", "over-text", "reading"] as const;

/** A message of the worker for the text of the shell: the selected text, whether the pointer
 * is over a line of text, or the reading text of a page. */
export type TextMessage = Extract<
  FromWorker,
  { kind: (typeof TEXT_KINDS)[number] }
>;

/** What the text of the shell tells its viewer: the messages for the worker, a right-click on
 * a page or the keyboard's menu key, which returns whether a context menu of the viewer's opened
 * for it, and whether text is selected, each time that changes. */
export type TextCalls = {
  send: (message: ToWorker) => void;
  menu: (request: MenuRequest) => boolean;
  select: (selected: boolean) => void;
};

/** Whether `message` is for the text of the shell. */
export function isText(message: FromWorker): message is TextMessage {
  return (TEXT_KINDS as readonly string[]).includes(message.kind);
}

/** `text` with the line breaks of the platform: CR LF on Windows, LF elsewhere. */
export function platformBreaks(text: string, windows: boolean): string {
  return windows ? text.replaceAll("\n", "\r\n") : text;
}

/** Whether the selection is a touch's after the press `input`, which was one while `touch`:
 * a touch on a page makes it one, a mouse or a pen on a page ends it, and a handle keeps it. */
export function touchAfter(input: PointerInput, touch: boolean): boolean {
  if (input.kind !== "down" || input.hit !== "page") {
    return touch;
  }
  return input.pointer === "touch";
}

/**
 * How far a key scrolls the pages sideways and down while the selection mirror has the focus,
 * in CSS pixels of a viewport `height` high and a scroll area `area` high; null for a key that
 * does not scroll.
 */
export function scrollOfKey(
  key: string,
  shift: boolean,
  height: number,
  area: number,
): Anchor | null {
  const page = height * PAGE_SHARE;
  const steps: Partial<Record<string, Anchor>> = {
    ArrowDown: [0, ARROW_STEP],
    ArrowUp: [0, -ARROW_STEP],
    ArrowRight: [ARROW_STEP, 0],
    ArrowLeft: [-ARROW_STEP, 0],
    PageDown: [0, page],
    PageUp: [0, -page],
    " ": [0, shift ? -page : page],
    Home: [0, -area],
    End: [0, area],
  };
  return steps[key] ?? null;
}

/**
 * The text of the viewer's shell: the pointer's selection, the selection mirror, the text cursor,
 * the hyperlinks, the right-clicks that ask for a context menu, the keys of the text, the search
 * bar and the reading layer. The selection mirror is a hidden text area that holds the selected
 * text, selected and focused, so that a screen reader reads it and the browser offers Copy; the
 * shell writes the copy itself while the focus is anywhere in the viewer. A touch's selection
 * has handles and a Copy button instead, and leaves the focus where it is.
 */
export class TextShell {
  /** The selection mirror. */
  readonly mirror = document.createElement("textarea");
  /** The hyperlinks of the pages. */
  readonly links: LinkShell;
  readonly #root: ShadowRoot;
  readonly #scroller: HTMLElement;
  readonly #search: SearchControls;
  readonly #send: (message: ToWorker) => void;
  readonly #reading: ReadingLayer;
  readonly #handles: Handles;
  readonly #area: HTMLElement;
  readonly #calls: TextCalls;
  /** The carets of the selection in the last frame. */
  #ends: Frame["selectionEnds"] = [null, null];
  #text = "";
  #touch = false;
  #listening: AbortController | null = null;
  /** The text that a copy writes in place of the selection, while one runs. */
  #copied: string | null = null;
  #t: DocsTranslator = createDocsTranslator();

  /** Updates the translator used for search result counters. */
  setTranslator(t: DocsTranslator): void {
    this.#t = t;
  }

  /** A shell of the text in `root`, whose pages scroll in `scroller` and stand in `area`. */
  constructor(
    root: ShadowRoot,
    [scroller, area]: readonly [HTMLElement, HTMLElement],
    search: SearchControls,
    calls: TextCalls,
    clock: Clock,
  ) {
    const { send, menu } = calls;
    this.#root = root;
    this.#scroller = scroller;
    this.#area = area;
    this.#calls = calls;
    this.#search = search;
    this.#send = send;
    this.#reading = new ReadingLayer(
      area,
      (page) => {
        send({ kind: "read", page });
      },
      (link) => {
        this.followLink(link);
      },
    );
    this.#handles = new Handles(area, () => {
      this.#copyTouch();
    });
    this.links = new LinkShell(scroller, send);
    const mirror = this.mirror;
    mirror.className = "mirror";
    mirror.readOnly = true;
    mirror.tabIndex = -1;
    mirror.setAttribute("aria-label", "Selected text");
    listenToPointer(
      scroller,
      {
        input: (input) => {
          this.#touch = touchAfter(input, this.#touch);
          send({ kind: "pointer", input });
        },
        hover: (at) => {
          send({ kind: "hover", at });
        },
        follow: (keys) => this.links.press(keys),
      },
      clock,
    );
    scroller.addEventListener("pointermove", (event) => {
      this.links.hold(event);
    });
    // The mirror stands beside the scroller: the menu key sends its event there while text
    // is selected.
    for (const target of [scroller, mirror]) {
      target.addEventListener("contextmenu", (event) => {
        this.#menu(event, menu);
      });
    }
    this.#listenToSearch();
  }

  /** Copies the selection on Ctrl+C, the context menu's Copy and the browser's Edit menu
   * whenever the focus is in the viewer, also on a toolbar button, and follows the key that
   * follows a link, until `disconnect`. */
  connect(): void {
    this.#listening = new AbortController();
    const { signal } = this.#listening;
    document.addEventListener(
      "copy",
      (event) => {
        this.#copy(event);
      },
      { signal },
    );
    const hold = (event: KeyboardEvent) => {
      this.links.hold(event);
    };
    window.addEventListener("keydown", hold, { signal });
    window.addEventListener("keyup", hold, { signal });
    window.addEventListener(
      "blur",
      () => {
        this.links.hold(false);
      },
      { signal },
    );
  }

  /** Stops the listeners of `connect`. */
  disconnect(): void {
    this.#listening?.abort();
    this.#listening = null;
  }

  /** Takes the selected text: the mirror holds it, selected and focused unless a touch
   * selected it, or gives the focus back to the pages when nothing is selected. It tells the
   * viewer when text becomes selected or no longer is. */
  selected(text: string): void {
    if ((text === "") !== (this.#text === "")) {
      this.#calls.select(text !== "");
    }
    this.#text = text;
    this.mirror.value = text;
    if (text !== "" && !this.#touch) {
      this.mirror.focus({ preventScroll: true });
      this.mirror.select();
    } else if (text === "" && this.#root.activeElement === this.mirror) {
      this.#scroller.focus({ preventScroll: true });
    }
  }

  /** Whether text is selected. */
  get hasSelection(): boolean {
    return this.#text !== "";
  }

  /** Selects the whole story of the last press. */
  selectAll(): void {
    this.#send({ kind: "select-all" });
  }

  /**
   * Writes `text`, or the selection when it is null, to the clipboard. The clipboard API exists
   * only in a secure context; elsewhere, as on a plain http address of a private network, the
   * mirror is selected and the browser copies it, and the copy listener of `connect` writes the
   * text. A command of a menu calls it after the menu has closed, when no menu holds the focus.
   */
  copyText(text: string | null): void {
    const windows = navigator.userAgent.includes("Windows");
    const written = platformBreaks(text ?? this.#text, windows);
    if (window.isSecureContext) {
      void navigator.clipboard.writeText(written);
      return;
    }
    this.#copied = written;
    this.mirror.focus({ preventScroll: true });
    this.mirror.select();
    // The only copy that a page without a secure context can make; it runs within the click.
    // eslint-disable-next-line @typescript-eslint/no-deprecated
    document.execCommand("copy");
    this.#copied = null;
  }

  /** Gives the focus to the selection mirror while text is selected, or else to the pages. */
  focus(): void {
    (this.#text === "" ? this.#scroller : this.mirror).focus({
      preventScroll: true,
    });
  }

  /** Shows the text cursor while the pointer is over a line of text. */
  overText(over: boolean): void {
    this.#scroller.classList.toggle("over-text", over);
  }

  /** Shows the count of the frame's matches in the search bar, the reading text of the
   * frame's pages and the handles of a touch's selection. */
  shown(frame: Frame): void {
    this.#ends = frame.selectionEnds;
    this.#reading.shown(frame);
    this.#handles.show(frame, this.#touch);
    this.#search.found.textContent = foundText(
      this.#search.query.value,
      frame.matches.length,
      frame.currentMatch,
      this.#t,
    );
  }

  /** Forgets the selection and the reading text and closes the search bar, for a new
   * document. */
  reset(): void {
    const hadSelection = this.#text !== "";
    this.#reading.clear();
    this.links.reset();
    this.#text = "";
    this.#touch = false;
    this.mirror.value = "";
    this.#search.bar.hidden = true;
    this.#search.found.textContent = "";
    if (hadSelection) {
      this.#calls.select(false);
    }
  }

  /** Opens the search bar with its query selected, and searches for it again. */
  openSearch(): void {
    const { bar, query } = this.#search;
    bar.hidden = false;
    query.focus();
    query.select();
    this.#send({ kind: "find", query: query.value });
  }

  /** Closes the search bar and clears its matches. */
  closeSearch(): void {
    this.#search.bar.hidden = true;
    this.#send({ kind: "find", query: "" });
    this.#scroller.focus({ preventScroll: true });
  }

  /**
   * Takes the keys of the text, and returns whether it took `event`: Ctrl+F opens the search
   * bar, Ctrl+A selects the story of the last press, Escape clears the selection, Enter and
   * Escape in the search bar step and close it, and the keys that scroll scroll the pages from
   * the selection mirror. Ctrl is Cmd on a Mac.
   */
  key(event: KeyboardEvent): boolean {
    const active = this.#root.activeElement;
    const typing = active instanceof HTMLInputElement;
    if (event.ctrlKey || event.metaKey) {
      return this.#commandKey(commandOfKey(event), typing);
    }
    if (active === this.#search.query) {
      return this.#searchKey(event);
    }
    if (event.key === "Escape" && !typing) {
      return this.#act({ kind: "clear-selection" });
    }
    return (
      (active === this.mirror && this.scrollByKey(event.key, event.shiftKey)) ||
      this.#tabIntoLinks(event, active)
    );
  }

  /** Takes the selected text, the cursor's kind or a page's reading text from the worker. */
  receive(message: TextMessage): void {
    if (message.kind === "selected") {
      this.selected(message.text);
    } else if (message.kind === "over-text") {
      this.overText(message.over);
      this.links.take(message.link);
    } else {
      this.#reading.take(message.page, message.paragraphs, message.links);
    }
  }

  /** Ctrl+F, and Ctrl+A unless an input has the focus. */
  #commandKey(command: CommandId | null, typing: boolean): boolean {
    if (command === "find") {
      this.openSearch();
      return true;
    }
    return (
      command === "select-all" && !typing && this.#act({ kind: "select-all" })
    );
  }

  /** Opens the page menu from the keyboard, below the focused hyperlink of a page with that
   * link's commands, or else below the end of the selection, unless the search field has the
   * focus, whose own menu the browser gives; returns whether it opened. */
  menuAtCaret(): boolean {
    const active = this.#root.activeElement;
    if (active instanceof HTMLInputElement) {
      return false;
    }
    const link = linkOfElement(active);
    if (active && link) {
      const { left, bottom } = active.getBoundingClientRect();
      const request = { x: left, y: bottom, link, selected: this.hasSelection };
      return this.#calls.menu(request);
    }
    const { x, y } = keyMenuPoint(
      this.#ends,
      this.#area.getBoundingClientRect(),
      this.#scroller.getBoundingClientRect(),
    );
    return this.#calls.menu({ x, y, link: null, selected: this.hasSelection });
  }

  /** Follows `link`: to its bookmark, or to its web or mail address in a new tab. After a link
   * to a bookmark, the focus goes to the pages, so that the keys go on from its line. */
  followLink(link: Link): void {
    this.links.follow(link);
    if (link.target.kind === "bookmark") {
      this.focus();
    }
  }

  /** Tab from the pages: to the first link of the pages that ends below the top of the view;
   * returns whether it went to one. */
  #tabIntoLinks(event: KeyboardEvent, active: Element | null): boolean {
    const fromPages = active === this.#scroller || active === this.mirror;
    if (event.key !== "Tab" || event.shiftKey || !fromPages) {
      return false;
    }
    const top = this.#scroller.getBoundingClientRect().top;
    const link = this.#reading.linkBelow(top);
    link?.focus();
    return link !== null;
  }

  #searchKey(event: KeyboardEvent): boolean {
    if (event.key === "Enter") {
      return this.#act({ kind: "find-step", forward: !event.shiftKey });
    }
    if (event.key === "Escape") {
      this.closeSearch();
      return true;
    }
    return false;
  }

  /** Scrolls the pages as the key `key` does, with Shift as `shift` says, and returns whether
   * the key scrolls ({@link scrollOfKey}). */
  scrollByKey(key: string, shift: boolean): boolean {
    const scroller = this.#scroller;
    const by = scrollOfKey(
      key,
      shift,
      scroller.clientHeight,
      scroller.scrollHeight,
    );
    if (by === null) {
      return false;
    }
    scroller.scrollBy(...by);
    return true;
  }

  /** Writes the selection, or the text of `copyText`, for a copy while the focus is in the
   * viewer, unless an input with its own text has it or there is nothing to write. */
  #copy(event: ClipboardEvent): void {
    const active = this.#root.activeElement;
    const windows = navigator.userAgent.includes("Windows");
    const text = this.#copied ?? platformBreaks(this.#text, windows);
    if (!active || active instanceof HTMLInputElement || text === "") {
      return;
    }
    event.clipboardData?.setData("text/plain", text);
    event.preventDefault();
  }

  /** Writes a touch's selection to the clipboard, as `copyText` does, and clears it as a phone
   * does after Copy. */
  #copyTouch(): void {
    this.copyText(null);
    this.#send({ kind: "clear-selection" });
  }

  /** Asks for a context menu for a right-click on a page, unless the pointer's listener kept
   * the menu of a touch closed, and keeps the browser's menu closed when one opened. */
  #menu(event: MouseEvent, menu: TextCalls["menu"]): void {
    if (event.defaultPrevented) {
      return;
    }
    if (fromKeyboard(event, this.mirror)) {
      if (this.menuAtCaret()) {
        event.preventDefault();
      }
      return;
    }
    const box = this.#scroller.getBoundingClientRect();
    const at: Anchor = [event.clientX - box.left, event.clientY - box.top];
    if (hitOf(this.#scroller, event.target, at) !== "page") {
      return;
    }
    const request = {
      x: event.clientX,
      y: event.clientY,
      link: this.links.hovered,
      selected: this.hasSelection,
    };
    if (menu(request)) {
      event.preventDefault();
    }
  }

  /** Sends `message`, and takes the key that asked for it. */
  #act(message: ToWorker): true {
    this.#send(message);
    return true;
  }

  #listenToSearch(): void {
    const { query, previous, next, close } = this.#search;
    query.addEventListener("input", () => {
      this.#send({ kind: "find", query: query.value });
    });
    previous.addEventListener("click", () => {
      this.#send({ kind: "find-step", forward: false });
    });
    next.addEventListener("click", () => {
      this.#send({ kind: "find-step", forward: true });
    });
    close.addEventListener("click", () => {
      this.closeSearch();
    });
  }
}
