// @vitest-environment happy-dom
import { DocsI18nProvider } from "@f-office/docs-react/http";
import arMessages from "@f-office/locales/ar";
import jaMessages from "@f-office/locales/ja";
import zhMessages from "@f-office/locales/zh-Hans";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { NotesPane } from "../src/components/NotesPane.js";
import { BootView, ConnectionBanner, LinkLostOverlay, WelcomeView } from "../src/components/WelcomeAndDialogs.js";
import { useAppI18n } from "../src/i18n.js";

afterEach(() => {
  cleanup();
});

function Probe() {
  const { locale, dir, t } = useAppI18n();
  return (
    <div data-testid="app-probe" data-locale={locale} data-dir={dir}>
      {t("app.notes.title")} / {t("app.banner.tryNow")}
    </div>
  );
}

describe("@f-office/app i18n", () => {
  it("defaults to English LTR without a provider", () => {
    render(
      <>
        <Probe />
        <WelcomeView
          server={null}
          agents={[]}
          recent={[]}
          onOpenRecent={() => {}}
          onQuickOpen={() => {}}
        />
        <NotesPane
          open={true}
          docked={true}
          annotations={{}}
          onClose={() => {}}
          onDelete={() => {}}
          onJumpToAddress={() => {}}
        />
      </>,
    );

    const probe = screen.getByTestId("app-probe");
    expect(probe.getAttribute("data-locale")).toBe("en");
    expect(probe.getAttribute("data-dir")).toBe("ltr");
    expect(probe.textContent).toBe("Notes for agents / Try now");
    expect(screen.getByText("Open from a terminal")).toBeTruthy();
    expect(screen.getByText("Search your folders and recent files")).toBeTruthy();
  });

  it("localizes views in Japanese", () => {
    render(
      <DocsI18nProvider locale="ja" messages={jaMessages}>
        <WelcomeView
          server={null}
          agents={[]}
          recent={[]}
          onOpenRecent={() => {}}
          onQuickOpen={() => {}}
        />
        <BootView />
        <ConnectionBanner show={true} onRetry={() => {}} />
      </DocsI18nProvider>,
    );

    expect(screen.getByText(jaMessages["app.welcome.openFromTerminal"])).toBeTruthy();
    expect(screen.getByText(jaMessages["app.welcome.searchButton"])).toBeTruthy();
    expect(screen.getByText(jaMessages["app.boot.connectingEllipsis"])).toBeTruthy();
    expect(screen.getByRole("button", { name: jaMessages["app.banner.tryNow"] })).toBeTruthy();
  });

  it("sets RTL direction and localizes Arabic views", () => {
    render(
      <DocsI18nProvider locale="ar" messages={arMessages}>
        <Probe />
        <LinkLostOverlay />
      </DocsI18nProvider>,
    );

    const probe = screen.getByTestId("app-probe");
    expect(probe.getAttribute("data-locale")).toBe("ar");
    expect(probe.getAttribute("data-dir")).toBe("rtl");
    expect(screen.getByText(arMessages["app.linkLost.title"])).toBeTruthy();
  });

  it("falls back to English for missing keys in partial catalogs", () => {
    render(
      <DocsI18nProvider
        locale="zh-Hans"
        messages={{ "app.notes.title": zhMessages["app.notes.title"] }}
      >
        <Probe />
      </DocsI18nProvider>,
    );
    const probe = screen.getByTestId("app-probe");
    expect(probe.getAttribute("data-locale")).toBe("zh-Hans");
    expect(probe.textContent).toBe(`${zhMessages["app.notes.title"]} / Try now`);
  });
});
