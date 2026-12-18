import { render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { FOfficeDocsElement, type FidelityReport } from "@f-office/docs";
import arMessages from "@f-office/locales/ar";
import jaMessages from "@f-office/locales/ja";
import zhMessages from "@f-office/locales/zh-Hans";
import {
  DocsI18nProvider,
  DocsProvider,
  DocsStart,
  FOfficeDocs,
  FidelityPill,
  MarkupModeSwitcher,
  PageControls,
  ReviewSidebar,
  ThemeButton,
  useDocsI18n,
} from "../src/index.js";
import { leavePage, SilentWorker } from "./page-mount.js";

const EXACT_FIDELITY: FidelityReport = {
  level: "exact",
  fonts: [
    {
      asked: "Calibri",
      used: "Carlito",
      version: null,
      matchKind: "metric-stand-in",
    },
  ],
  missingGlyphs: [],
  omissions: [],
};

afterEach(leavePage);

function DirProbe() {
  const { locale, dir, t } = useDocsI18n();
  return (
    <div data-testid="probe" data-locale={locale} data-dir={dir}>
      {t("common.file")} / {t("common.edit")}
    </div>
  );
}

describe("@f-office/docs-react i18n", () => {
  it("defaults to English LTR without a provider", () => {
    render(
      <>
        <DirProbe />
        <PageControls
          currentPage={2}
          pageCount={10}
          zoomValue="1"
          zoomOptions={[{ value: "1", label: "100%" }]}
          onZoomChange={() => {}}
        />
        <ThemeButton theme="light" onThemeChange={() => {}} />
      </>,
    );
    const probe = screen.getByTestId("probe");
    expect(probe.getAttribute("data-locale")).toBe("en");
    expect(probe.getAttribute("data-dir")).toBe("ltr");
    expect(probe.textContent).toBe("File / Edit");
    expect(screen.getByText("Page 2 of 10")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Theme: Light" })).toBeTruthy();
  });

  it("localizes components in Japanese and falls back cleanly for partial overrides", () => {
    render(
      <DocsI18nProvider locale="ja" messages={jaMessages}>
        <PageControls
          currentPage={3}
          pageCount={12}
          zoomValue="1"
          zoomOptions={[{ value: "1", label: "100%" }]}
          onZoomChange={() => {}}
        />
        <ThemeButton theme="dark" onThemeChange={() => {}} />
        <MarkupModeSwitcher value="all-markup" onChange={() => {}} />
        <FidelityPill report={EXACT_FIDELITY} />
        <ReviewSidebar
          revisions={[]}
          comments={[]}
          markupMode="simple-markup"
        />
      </DocsI18nProvider>,
    );

    expect(screen.getByText("3 / 12 ページ")).toBeTruthy();
    expect(screen.getByRole("button", { name: "テーマ: ダーク" })).toBeTruthy();
    expect(screen.getByText("すべての変更履歴/コメント")).toBeTruthy();
    expect(
      screen.getByRole("button", {
        name: "ドキュメント再現度: すべてのフォントが一致",
      }),
    ).toBeTruthy();
    expect(screen.getByText("校閲")).toBeTruthy();
    expect(
      screen.getByText("このドキュメントに変更履歴やコメントはありません。"),
    ).toBeTruthy();
  });

  it("supports partial overrides with English fallback", () => {
    render(
      <DocsI18nProvider
        locale="zh-Hans"
        messages={{ "common.file": zhMessages["common.file"] }}
      >
        <DirProbe />
      </DocsI18nProvider>,
    );
    const probe = screen.getByTestId("probe");
    expect(probe.getAttribute("data-locale")).toBe("zh-Hans");
    expect(probe.textContent).toBe("文件 / Edit");
  });

  it("sets dir=rtl and localizes DocsProvider + DocsStart for Arabic", () => {
    const { container } = render(
      <DocsProvider keeper={null} locale="ar" messages={arMessages}>
        <DocsStart />
      </DocsProvider>,
    );
    const root = container.querySelector(".f-office-docs-root");
    expect(root?.getAttribute("dir")).toBe("rtl");
    expect(screen.getByText("مستند فارغ")).toBeTruthy();
    expect(screen.getByText("افتح ملف DOCX أو أفلته هنا")).toBeTruthy();
  });

  it("forwards locale and messages from FOfficeDocs to <f-office-docs>", () => {
    FOfficeDocsElement.createWorker = () => new SilentWorker();
    const { container } = render(
      <FOfficeDocs locale="zh-Hans" messages={zhMessages} />,
    );
    const el = container.querySelector<
      HTMLElement & { locale?: string; messages?: unknown }
    >("f-office-docs");
    expect(el).toBeTruthy();
    expect(el?.getAttribute("locale")).toBe("zh-Hans");
    expect(el?.messages).toBe(zhMessages);
  });
});
