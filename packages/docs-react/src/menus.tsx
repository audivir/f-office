import { useRef, type ReactNode } from "react";
import {
  ariaKeys,
  available,
  commandIsCmd,
  commandLabel,
  keyTexts,
  noInstalledFonts,
  type CommandId,
  type FontMode,
} from "@f-office/docs/chrome";
import { zoomOptions, type ChromeCalls, type ChromeState } from "./chrome.js";
import { useDocs } from "./docs-provider.js";
import { useDocsI18n, type DocsReactMessageKey } from "./i18n.js";
import { THEMES, type Theme } from "./theme.js";
import {
  Menubar,
  MenubarCheckboxItem,
  MenubarContent,
  MenubarItem,
  MenubarLabel,
  MenubarMenu,
  MenubarRadioGroup,
  MenubarRadioItem,
  MenubarSeparator,
  MenubarSub,
  MenubarSubContent,
  MenubarSubTrigger,
  MenubarTrigger,
} from "./ui/menubar.js";
import { MenuShortcut } from "./ui/menu-shortcut.js";

type MenuProps = { state: ChromeState; calls: ChromeCalls };

type Choice = {
  readonly choose: (command: () => void) => void;
  readonly take: () => (() => void) | null;
};

function Item({
  id,
  state,
  calls,
  choice,
}: MenuProps & { id: CommandId; choice: Choice }) {
  const { t } = useDocsI18n();
  const mac = commandIsCmd(navigator.userAgent);
  const key = keyTexts(id, mac)[0];
  const disabled = !available(id, state.name !== null, state.selected);
  return (
    <MenubarItem
      disabled={disabled}
      aria-keyshortcuts={ariaKeys(id, mac)}
      onSelect={() => {
        choice.choose(() => {
          calls.run(id);
        });
      }}
    >
      {commandLabel(id, t)}
      {key !== undefined && <MenuShortcut>{key}</MenuShortcut>}
    </MenubarItem>
  );
}

function Menu({
  title,
  calls,
  choice,
  children,
}: {
  title: string;
  calls: ChromeCalls;
  choice: Choice;
  children: ReactNode;
}) {
  return (
    <MenubarMenu>
      <MenubarTrigger>{title}</MenubarTrigger>
      <MenubarContent
        onCloseAutoFocus={(event) => {
          const command = choice.take();
          if (command) {
            event.preventDefault();
            calls.focusPages();
            command();
          }
        }}
      >
        {children}
      </MenubarContent>
    </MenubarMenu>
  );
}

function ExportMenu(props: MenuProps & { choice: Choice }) {
  const { t } = useDocsI18n();
  return (
    <MenubarSub>
      <MenubarSubTrigger disabled={props.state.name === null}>
        {t("common.export")}
      </MenubarSubTrigger>
      <MenubarSubContent>
        <Item id="export-pdf" {...props} />
        <Item id="export-docx" {...props} />
        <Item id="export-text" {...props} />
        <Item id="export-markdown" {...props} />
      </MenubarSubContent>
    </MenubarSub>
  );
}

function FileMenu({
  renameEnabled,
  ...props
}: MenuProps & { choice: Choice; renameEnabled: boolean }) {
  const { t } = useDocsI18n();
  const { state } = props;
  return (
    <Menu title={t("common.file")} calls={props.calls} choice={props.choice}>
      <Item id="new" {...props} />
      <Item id="open" {...props} />
      {renameEnabled && <Item id="rename" {...props} />}
      <Item id="download" {...props} />
      <ExportMenu {...props} />
      <Item id="print" {...props} />
      <Item id="close" {...props} />
      {state.note && (
        <>
          <MenubarSeparator />
          <MenubarLabel className="max-w-64">{state.note}</MenubarLabel>
        </>
      )}
    </Menu>
  );
}

function EditMenu(props: MenuProps & { choice: Choice }) {
  const { t } = useDocsI18n();
  return (
    <Menu title={t("common.edit")} calls={props.calls} choice={props.choice}>
      <Item id="copy" {...props} />
      <Item id="select-all" {...props} />
      <MenubarSeparator />
      <Item id="find" {...props} />
    </Menu>
  );
}

function ZoomMenu(props: MenuProps & { choice: Choice }) {
  const { t } = useDocsI18n();
  const { state, calls } = props;
  return (
    <MenubarSub>
      <MenubarSubTrigger disabled={state.name === null}>
        {t("common.zoom")}
      </MenubarSubTrigger>
      <MenubarSubContent>
        <Item id="zoom-in" {...props} />
        <Item id="zoom-out" {...props} />
        <Item id="actual-size" {...props} />
        <MenubarSeparator />
        <MenubarRadioGroup
          value={state.zoom}
          onValueChange={(value) => {
            props.choice.choose(() => {
              calls.setZoom(value);
            });
          }}
        >
          {zoomOptions(state.zoomSteps, state.zoom, {
            fitWidth: t("common.zoom.fitWidth"),
            fitPage: t("common.zoom.fitPage"),
          }).map((option) => (
            <MenubarRadioItem key={option.value} value={option.value}>
              {option.label}
            </MenubarRadioItem>
          ))}
        </MenubarRadioGroup>
      </MenubarSubContent>
    </MenubarSub>
  );
}

const THEME_KEYS: Record<Theme, DocsReactMessageKey> = {
  light: "common.theme.light",
  dark: "common.theme.dark",
  system: "common.theme.system",
};

function FontsMenu({
  state,
  calls,
  choice,
  onShowFidelity,
}: MenuProps & { choice: Choice; onShowFidelity: () => void }) {
  const { t } = useDocsI18n();
  return (
    <MenubarSub>
      <MenubarSubTrigger>{t("viewer.fonts.menu")}</MenubarSubTrigger>
      <MenubarSubContent>
        <MenubarRadioGroup
          value={state.fonts}
          onValueChange={(value) => {
            choice.choose(() => {
              calls.setFonts(value as FontMode);
            });
          }}
        >
          <MenubarRadioItem value="open">
            {t("viewer.fonts.open")}
          </MenubarRadioItem>
          <MenubarRadioItem value="installed" disabled={!state.installedFonts}>
            {t("viewer.fonts.installed")}
          </MenubarRadioItem>
        </MenubarRadioGroup>
        <MenubarSeparator />
        <MenubarItem
          disabled={state.fidelity === null}
          onSelect={() => {
            choice.choose(onShowFidelity);
          }}
        >
          {t("viewer.fonts.documentFonts")}
        </MenubarItem>
        {!state.installedFonts && (
          <>
            <MenubarSeparator />
            <MenubarLabel className="max-w-64 font-normal text-muted-foreground">
              {noInstalledFonts()}
            </MenubarLabel>
          </>
        )}
      </MenubarSubContent>
    </MenubarSub>
  );
}

function ViewMenu(
  props: MenuProps & { choice: Choice; onShowFidelity: () => void },
) {
  const { t } = useDocsI18n();
  const { state, calls } = props;
  return (
    <Menu title={t("common.view")} calls={calls} choice={props.choice}>
      <MenubarCheckboxItem
        disabled={state.name === null}
        checked={state.outline}
        onCheckedChange={(open) => {
          props.choice.choose(() => {
            calls.setOutline(open);
          });
        }}
      >
        {t("viewer.outline.title")}
      </MenubarCheckboxItem>
      <MenubarSeparator />
      <ZoomMenu {...props} />
      <FontsMenu {...props} />
      <MenubarSub>
        <MenubarSubTrigger>{t("common.theme")}</MenubarSubTrigger>
        <MenubarSubContent>
          <MenubarRadioGroup
            value={state.theme}
            onValueChange={(value) => {
              props.choice.choose(() => {
                calls.setTheme(value as Theme);
              });
            }}
          >
            {THEMES.map((theme) => (
              <MenubarRadioItem key={theme} value={theme}>
                {t(THEME_KEYS[theme])}
              </MenubarRadioItem>
            ))}
          </MenubarRadioGroup>
        </MenubarSubContent>
      </MenubarSub>
    </Menu>
  );
}

/**
 * Menu bar (File, Edit, View, Tools, Help) bound to {@link useDocs}.
 * Can be rendered inside {@link DocsHeader} or inside any host-provided custom header.
 */
export function DocsMenuBar({ className }: { className?: string }) {
  const { t } = useDocsI18n();
  const {
    state,
    calls,
    setFidelityOpen,
    reportFidelityEnabled,
    openReportDialog,
    renameEnabled,
  } = useDocs();
  const chosen = useRef<(() => void) | null>(null);
  const choice: Choice = {
    choose: (command) => {
      chosen.current = command;
    },
    take: () => {
      const command = chosen.current;
      chosen.current = null;
      return command;
    },
  };
  const props = { state, calls, choice };
  return (
    <Menubar
      aria-label={t("viewer.menus.aria")}
      className={className ?? "-ml-1.5"}
    >
      <FileMenu {...props} renameEnabled={renameEnabled} />
      <EditMenu {...props} />
      <ViewMenu
        {...props}
        onShowFidelity={() => {
          setFidelityOpen(true);
        }}
      />
      <Menu title={t("common.tools")} calls={calls} choice={choice}>
        <Item id="advanced" {...props} />
      </Menu>
      <Menu title={t("common.help")} calls={calls} choice={choice}>
        <Item id="shortcuts" {...props} />
        <Item id="about" {...props} />
        {reportFidelityEnabled && (
          <>
            <MenubarSeparator />
            <MenubarItem
              disabled={state.name === null}
              onSelect={() => {
                choice.choose(openReportDialog);
              }}
            >
              {t("viewer.compareWithWordEllipsis")}
            </MenubarItem>
          </>
        )}
      </Menu>
    </Menubar>
  );
}
