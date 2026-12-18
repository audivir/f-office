import { useEffect, useRef, type RefObject } from "react";
import type { FOfficeDocsElement } from "@f-office/docs";
import {
  ariaKeys,
  commandIsCmd,
  commandLabel,
  copiedAddress,
  keyTexts,
  linkOfElement,
  type CommandId,
  type MenuRequest,
} from "@f-office/docs/chrome";
import { useDocsI18n, type DocsI18nValue } from "./i18n.js";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from "./ui/context-menu.js";
import { MenuShortcut } from "./ui/menu-shortcut.js";

type Command = (element: FOfficeDocsElement) => void;

type Item = {
  name: string;
  key: string | undefined;
  aria: string | undefined;
  disabled: boolean;
  run: Command;
};

function commandItem(
  id: CommandId,
  disabled: boolean,
  run: Command,
  t: DocsI18nValue["t"],
): Item {
  const mac = commandIsCmd(navigator.userAgent);
  const key = keyTexts(id, mac)[0];
  return {
    name: commandLabel(id, t),
    key,
    aria: ariaKeys(id, mac),
    disabled,
    run,
  };
}

function itemsOf(
  request: MenuRequest | null,
  t: DocsI18nValue["t"],
): readonly (Item | null)[] {
  const link = request?.link ?? null;
  const address = link && copiedAddress(link);
  const linkItems: (Item | null)[] = [];
  if (link) {
    linkItems.push({
      name: t("common.openLink"),
      key: undefined,
      aria: undefined,
      disabled: false,
      run: (element) => {
        element.followLink(link);
      },
    });
  }
  if (address !== null) {
    linkItems.push({
      name: t("common.copyLink"),
      key: undefined,
      aria: undefined,
      disabled: false,
      run: (element) => {
        element.copyText(address);
      },
    });
  }
  return [
    ...linkItems,
    ...(link ? [null] : []),
    commandItem(
      "copy",
      !request?.selected,
      (element) => {
        element.copyText(null);
      },
      t,
    ),
    commandItem(
      "select-all",
      false,
      (element) => {
        element.selectAll();
      },
      t,
    ),
  ];
}

/** Right-click / Shift+F10 context menu for pages inside {@link DocsCanvas}. */
export function PageMenu({
  request,
  elementRef,
}: {
  request: MenuRequest | null;
  elementRef: RefObject<FOfficeDocsElement | null>;
}) {
  const { t } = useDocsI18n();
  const trigger = useRef<HTMLSpanElement>(null);
  const chosen = useRef<Command | null>(null);
  const from = useRef<HTMLElement | null>(null);

  useEffect(() => {
    if (request) {
      const active = elementRef.current?.shadowRoot?.activeElement ?? null;
      from.current =
        active instanceof HTMLElement && linkOfElement(active) ? active : null;
      trigger.current?.dispatchEvent(
        new MouseEvent("contextmenu", {
          bubbles: true,
          cancelable: true,
          clientX: request.x,
          clientY: request.y,
        }),
      );
    }
  }, [request, elementRef]);

  return (
    <ContextMenu>
      <ContextMenuTrigger ref={trigger} className="hidden" />
      <ContextMenuContent
        aria-label={t("viewer.pageMenu.aria")}
        onContextMenu={(event) => {
          event.preventDefault();
        }}
        onCloseAutoFocus={(event) => {
          event.preventDefault();
          const element = elementRef.current;
          const command = chosen.current;
          chosen.current = null;
          const link = from.current;
          from.current = null;
          if (link?.isConnected) {
            link.focus();
          } else {
            element?.focus();
          }
          if (element) {
            command?.(element);
          }
        }}
      >
        {itemsOf(request, t).map((item) =>
          item === null ? (
            <ContextMenuSeparator key="separator" />
          ) : (
            <ContextMenuItem
              key={item.name}
              disabled={item.disabled}
              aria-keyshortcuts={item.aria}
              onSelect={() => {
                chosen.current = item.run;
              }}
            >
              {item.name}
              {item.key !== undefined && (
                <MenuShortcut>{item.key}</MenuShortcut>
              )}
            </ContextMenuItem>
          ),
        )}
      </ContextMenuContent>
    </ContextMenu>
  );
}
