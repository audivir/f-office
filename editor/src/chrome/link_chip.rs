//! The link chip: while the caret is inside a link, a chip below the link's box on the caret's line
//! shows the link's address with Open, Copy link, Edit link and Remove link.

use gpui::{
    AnyElement, Context, InteractiveElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

use super::command::Command;
use super::icons::Icon;
use super::link_popover::below_box;
use super::{ChromeState, EditorShell, icon_button, surface, tagged};
use crate::contract::{EditorCommand, HostAction};
use crate::i18n::{MessageKey, t};
use crate::theme::ChromeTheme;

/// The widest that the address shows before it is cut.
const ADDRESS_WIDTH: f32 = 240.0;

impl EditorShell {
    pub(super) fn render_link_chip(
        &mut self,
        state: &ChromeState,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let url = state.format.active_link_url.clone()?;
        let palette = ChromeTheme::palette(cx);
        let open = Command::Host(HostAction::OpenUrl { url: url.clone() });
        let edit = Command::Editor(EditorCommand::OpenLinkPopover);
        let copy = Command::Editor(EditorCommand::CopyLink);
        let remove = Command::Editor(EditorCommand::RemoveLink);
        let mut chip = surface(cx)
            .id("link-chip")
            .debug_selector(|| "link-chip".to_owned())
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .pl_3()
            .pr_1()
            .py_1()
            .child(
                div()
                    .id("link-address")
                    .debug_selector(|| "link-address".to_owned())
                    .max_w(px(ADDRESS_WIDTH))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(palette.primary.hsla())
                    .underline()
                    .cursor_pointer()
                    .child(url)
                    .on_click({
                        let open = open.clone();
                        cx.listener(move |shell, _, window, cx| {
                            shell.run(open.clone(), window, cx);
                        })
                    }),
            );
        if self.available(&open, cx) {
            chip = chip.child(tagged(
                "link-open",
                icon_button(
                    "link-open",
                    Icon::OpenLink,
                    t(cx, MessageKey::CommonOpenLink),
                    true,
                    cx,
                )
                .on_click(
                    cx.listener(move |shell, _, window, cx| shell.run(open.clone(), window, cx)),
                ),
            ));
        }
        if self.available(&copy, cx) {
            chip = chip.child(tagged(
                "link-copy",
                icon_button(
                    "link-copy",
                    Icon::Copy,
                    t(cx, MessageKey::CommonCopyLink),
                    true,
                    cx,
                )
                .on_click(
                    cx.listener(move |shell, _, window, cx| shell.run(copy.clone(), window, cx)),
                ),
            ));
        }
        if self.available(&edit, cx) {
            chip = chip.child(tagged(
                "link-edit",
                icon_button(
                    "link-edit",
                    Icon::Edit,
                    t(cx, MessageKey::EditorLinkEdit),
                    true,
                    cx,
                )
                .on_click(
                    cx.listener(move |shell, _, window, cx| shell.run(edit.clone(), window, cx)),
                ),
            ));
        }
        if self.available(&remove, cx) {
            chip = chip.child(tagged(
                "link-remove",
                icon_button(
                    "link-remove",
                    Icon::Unlink,
                    t(cx, MessageKey::EditorLinkRemove),
                    true,
                    cx,
                )
                .on_click(
                    cx.listener(move |shell, _, window, cx| shell.run(remove.clone(), window, cx)),
                ),
            ));
        }
        Some(below_box(state.link_bounds, chip))
    }
}
