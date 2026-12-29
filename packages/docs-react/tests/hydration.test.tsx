import { act } from "react";
import { hydrateRoot, type Root } from "react-dom/client";
import { renderToString } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import { FOfficeDocsElement } from "@f-office/docs";
import { DocsApp } from "../src/docs-app.js";
import { must } from "./fake.js";
import { leavePage, SilentWorker } from "./page-mount.js";

const THEME_KEY = "f-office-viewer:theme";

let root: Root | null = null;

afterEach(() => {
  act(() => {
    root?.unmount();
  });
  root = null;
  document.body.replaceChildren();
  leavePage();
});

/**
 * Renders `<DocsApp />` to HTML before the browser holds anything, as a server does, then sets
 * the browser's state with `before`, and hydrates the HTML. Returns the hydrated page and the
 * errors that React recovered from, such as a mismatch of the HTML.
 */
async function hydrated(before: () => void) {
  FOfficeDocsElement.createWorker = () => new SilentWorker();
  vi.spyOn(FOfficeDocsElement.prototype, "open").mockResolvedValue(1);
  const html = renderToString(<DocsApp keeper={null} />);
  before();
  const container = document.createElement("div");
  container.innerHTML = html;
  document.body.append(container);
  const errors: unknown[] = [];
  await act(async () => {
    root = hydrateRoot(container, <DocsApp keeper={null} />, {
      onRecoverableError: (error) => {
        errors.push(error);
      },
    });
    await Promise.resolve();
  });
  const docsRoot = must(
    container.querySelector<HTMLElement>(".f-office-docs-root"),
  );
  return { container, docsRoot, errors };
}

describe("hydration of a server render", () => {
  it("matches the HTML, then takes the kept theme and the address", async () => {
    const pageTheme: (string | undefined)[] = [];
    const watch = new MutationObserver(() => {
      pageTheme.push(document.documentElement.dataset["theme"]);
    });
    const { container, docsRoot, errors } = await hydrated(() => {
      window.localStorage.setItem(THEME_KEY, "dark");
      // The page's own script sets this before the first paint.
      document.documentElement.dataset["theme"] = "dark";
      watch.observe(document.documentElement, { attributes: true });
      window.history.replaceState(null, "", "/?target=word-mac");
    });
    await act(async () => {
      await Promise.resolve();
    });
    watch.disconnect();

    expect(errors).toEqual([]);
    expect(docsRoot.dataset["fOfficeTheme"]).toBe("dark");
    expect(document.documentElement.dataset["theme"]).toBe("dark");
    // The page's theme never went away while React took over.
    expect(pageTheme).not.toContain(undefined);
    expect(
      container.querySelector('button[aria-label="Theme: Dark"]'),
    ).not.toBeNull();
    const viewer = must(
      container.querySelector<FOfficeDocsElement>("f-office-docs"),
    );
    expect(viewer.target).toBe("word-mac");
  });

  it("keeps the system theme without an attribute, so the page's style decides", async () => {
    const { docsRoot, errors } = await hydrated(() => {
      window.localStorage.setItem(THEME_KEY, "system");
    });
    expect(errors).toEqual([]);
    expect(docsRoot.hasAttribute("data-f-office-theme")).toBe(false);
    expect(document.documentElement.hasAttribute("data-theme")).toBe(false);
  });
});
