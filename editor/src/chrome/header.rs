//! The header, as f-office.org's header draws it, in two rows: at the left the F-Office mark
//! across both rows, the document's title in the top row and the menu bar under it; at the right
//! the cloud bar of f-office.org: the sync indicator, Files, Share, the theme button, and Connect
//! agent or the agents, always last.
//!
//! A page that draws its own header, such as f-office.org's `/docs`, turns the header off
//! ([`super::ChromeConfig::header`]) and draws it over the editor: the editor then keeps the
//! header's area free and draws only the menu bar in it, in the same place, under the page's
//! title and to the right of the page's mark.

use std::sync::{Arc, LazyLock};

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, Focusable as _, FontWeight, Image,
    ImageFormat, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, img, px,
};
use gpui_component::{
    Side,
    button::{Button, ButtonRounded, ButtonVariants as _},
    input::{Escape, Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    tooltip::Tooltip,
};

use super::command::Command;
use super::command_table::{RunCommand, theme_label_for};
use super::icons::Icon;
use super::{ChromeState, EditorShell, tagged};
use crate::contract::{EditorCommand, HostAction, SyncStatus, ThemeMode};
use crate::i18n::{Arg, Catalog, MessageKey, t, t_fmt};
use crate::theme::{ChromeTheme, size};

/// The F-Office mark of f-office.org's header, the one file that its pages and this header draw.
const MARK_SVG: &str = include_str!("../../../packages/docs-react/src/assets/mark.svg");

/// The size that the mark's file names: 512 units of its square.
const MARK_FILE_SIZE: &str = r#"width="512" height="512""#;

/// The space between the header's top and its title row (f-office.org's title is 28 pixels high
/// in the middle of the 40-pixel row above its menu bar).
const TITLE_TOP: f32 = 6.0;

/// How far the menu bar's row reaches up into the title row, as f-office.org's menu bar does.
const MENU_OVERLAP: f32 = 2.0;

/// The space at each side of a title or menu text, inside its box (`px-1.5`): the boxes reach
/// that far left of the column, so that the texts line up with it.
const TEXT_INSET: f32 = 6.0;

/// The space between the cloud bar's controls (`gap-1`).
const CLOUD_GAP: f32 = 4.0;

/// The space inside a pill button at each end (`px-3`).
const PILL_PADDING: f32 = 12.0;

/// The side of the dot of an unsaved local file or of the agents' button.
const DOT: f32 = 8.0;

/// The mark at the header's size. GPUI draws an SVG image at the size that its file names, so
/// the file names the size of the mark in the header; its gradients and shading are the file's.
fn mark_image() -> Arc<Image> {
    static MARK: LazyLock<Arc<Image>> = LazyLock::new(|| {
        let side = size::MARK;
        let svg = MARK_SVG.replacen(
            MARK_FILE_SIZE,
            &format!(r#"width="{side}" height="{side}""#),
            1,
        );
        Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()))
    });
    MARK.clone()
}

/// The mark in its 40-pixel box, as f-office.org's header draws it.
fn mark() -> gpui::Div {
    div()
        .debug_selector(|| "mark".to_owned())
        .size(px(size::HEADER_BUTTON))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .child(img(mark_image()).size(px(size::MARK)))
}

/// A round dot of the given color.
fn dot(color: gpui::Hsla) -> gpui::Div {
    div().size(px(DOT)).flex_none().rounded_full().bg(color)
}

/// The tooltip of a local file: its place on this computer, and whether it has changes that are
/// not saved.
fn local_tooltip(path: Option<&str>, modified: bool, catalog: &Catalog) -> SharedString {
    match (path, modified) {
        (Some(path), false) => path.to_owned().into(),
        (Some(path), true) => catalog.format(
            MessageKey::EditorHeaderUnsavedChanges,
            &[("path", Arg::Str(path))],
        ),
        (None, _) => catalog.translate(MessageKey::EditorHeaderNotSavedYet),
    }
}

/// The label of the agents' button: Connect agent with no agent, else their count.
fn agents_label(count: usize, catalog: &Catalog) -> SharedString {
    catalog.format(
        MessageKey::EditorHeaderAgentCount,
        &[("count", Arg::Uint(count))],
    )
}

/// The header's state: the title field and the title that the host last confirmed.
pub(super) struct HeaderState {
    title: Entity<InputState>,
    committed: SharedString,
    _events: Subscription,
}

impl HeaderState {
    pub(super) fn new(
        state: &ChromeState,
        window: &mut Window,
        cx: &mut Context<EditorShell>,
    ) -> HeaderState {
        let initial = state.title.clone();
        let title = cx.new(|cx| InputState::new(window, cx).default_value(initial));
        let events = cx.subscribe_in(
            &title,
            window,
            |shell: &mut EditorShell, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    shell.commit_title(window, cx);
                    shell.focus_document(window, cx);
                }
                InputEvent::Blur => shell.commit_title(window, cx),
                InputEvent::Change | InputEvent::Focus => {}
            },
        );
        HeaderState {
            title,
            committed: state.title.clone(),
            _events: events,
        }
    }

    /// Shows a title that the host changed, unless the user is editing the title.
    pub(super) fn sync(
        &mut self,
        state: &ChromeState,
        window: &mut Window,
        cx: &mut Context<EditorShell>,
    ) {
        if state.title == self.committed || self.has_focus(window, cx) {
            return;
        }
        self.committed = state.title.clone();
        let title = state.title.clone();
        self.title
            .update(cx, |input, cx| input.set_value(title, window, cx));
    }

    /// Whether the title field has the focus.
    pub(super) fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.title.focus_handle(cx).contains_focused(window, cx)
    }

    /// The text in the title field.
    pub(super) fn text(&self, cx: &App) -> SharedString {
        self.title.read(cx).value()
    }
}

impl EditorShell {
    /// Puts the focus in the title field with its text selected.
    pub(super) fn focus_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.header.title.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
    }

    /// Sends a changed title to the host; an empty title goes back to the last one.
    fn commit_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.header.text(cx);
        let title = SharedString::from(text.trim().to_owned());
        if title.is_empty() {
            self.cancel_title(window, cx);
            return;
        }
        if title == self.header.committed {
            return;
        }
        self.header.committed = title.clone();
        self.run(
            Command::Host(HostAction::RenameDocument {
                title: title.to_string(),
            }),
            window,
            cx,
        );
    }

    /// Puts the last title back and returns the focus to the document.
    fn cancel_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.header.committed.clone();
        self.header
            .title
            .update(cx, |input, cx| input.set_value(title, window, cx));
        self.focus_document(window, cx);
    }

    fn header_button(&self, id: &'static str, command: Command, cx: &mut Context<Self>) -> Button {
        Button::new(id).on_click(cx.listener(move |shell, _, window, cx| {
            shell.run(command.clone(), window, cx);
        }))
    }

    /// A pill button of the cloud bar, 36 pixels high, with its label in medium weight.
    fn pill(
        &self,
        id: &'static str,
        command: Command,
        label: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> Button {
        self.header_button(id, command, cx)
            .h(px(size::PILL))
            .px(px(PILL_PADDING))
            .rounded(ButtonRounded::Size(px(size::PILL / 2.0)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .font_weight(FontWeight::MEDIUM)
                    .child(label),
            )
    }

    /// A round 40-pixel button with an icon in the secondary text color, as f-office.org's
    /// header draws the Files and theme buttons.
    fn round_button(&self, id: &'static str, icon: Icon, cx: &App) -> Button {
        let palette = ChromeTheme::palette(cx);
        Button::new(id)
            .ghost()
            .p_0()
            .size(px(size::HEADER_BUTTON))
            .rounded(ButtonRounded::Size(px(size::HEADER_BUTTON / 2.0)))
            .child(icon.element(size::HEADER_ICON, palette.muted_foreground.hsla()))
    }

    /// The header's area: the header's two rows, or, for a page that draws its own header, the
    /// menu bar alone in the place that it has under the page's title.
    pub(super) fn render_header(
        &mut self,
        state: &ChromeState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = ChromeTheme::palette(cx);
        let rtl = Catalog::global(cx).is_rtl();
        let (header, menu_bar) = (self.config().header, self.config().menu_bar);
        let mut column = div().flex().flex_col().flex_1().min_w_0().h_full();
        column = if header && !menu_bar {
            column.justify_center()
        } else {
            column.pt(px(TITLE_TOP))
        };
        if rtl {
            column = column.items_end();
        }
        column = column.child(if header {
            self.render_title(state, window, cx)
        } else {
            div().h(px(size::TITLE_ROW)).into_any_element()
        });
        if menu_bar {
            let menu_wrap = div()
                .mt(px(-MENU_OVERLAP))
                .child(self.render_menu_bar(state, window, cx));
            let menu_wrap = if rtl {
                menu_wrap.mr(px(-TEXT_INSET))
            } else {
                menu_wrap.ml(px(-TEXT_INSET))
            };
            column = column.child(menu_wrap);
        }
        let row = div()
            .id("header")
            // Without the header, its area holds the menu bar alone.
            .debug_selector(move || if header { "header" } else { "header-area" }.to_owned())
            .flex();
        let mut row = if rtl {
            row.flex_row_reverse()
        } else {
            row.flex_row()
        }
        .items_center()
        .flex_none()
        .h(px(size::HEADER))
        .px(px(size::HEADER_PADDING))
        .gap(px(size::HEADER_GAP))
        .bg(palette.background.hsla())
        .child(if header {
            self.render_mark(cx)
        } else {
            div()
                .size(px(size::HEADER_BUTTON))
                .flex_none()
                .into_any_element()
        })
        .child(column);
        if header {
            row = row.child(self.render_cloud_bar(state, cx));
        }
        row
    }

    /// The mark: a button where the host has a list of documents, else the mark alone.
    fn render_mark(&self, cx: &mut Context<Self>) -> AnyElement {
        let list = Command::Host(HostAction::OpenDocumentList);
        if self.available(&list, cx) {
            self.header_button("document-list", list, cx)
                .ghost()
                .p_0()
                .size(px(size::HEADER_BUTTON))
                .tooltip(t(cx, MessageKey::EditorHeaderDocuments))
                .child(mark())
                .into_any_element()
        } else {
            mark().into_any_element()
        }
    }

    /// The title: a field that renames the document where the host can rename it, else the
    /// title's text.
    fn render_title(
        &self,
        state: &ChromeState,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        let rtl = Catalog::global(cx).is_rtl();
        let rename = Command::Host(HostAction::RenameDocument {
            title: String::new(),
        });
        let title = div()
            .id("title")
            .debug_selector(|| "title".to_owned())
            .h(px(size::TITLE_ROW))
            .w(px(320.0))
            .flex()
            .items_center()
            .text_size(px(size::TITLE));
        let title = if rtl {
            title.mr(px(-TEXT_INSET)).justify_end()
        } else {
            title.ml(px(-TEXT_INSET))
        };
        if !self.available(&rename, cx) {
            return title
                .px(px(TEXT_INSET))
                .child(state.title.clone())
                .into_any_element();
        }
        let border = palette.border.hsla();
        let title = title
            .rounded(px(size::RADIUS_CONTROL - 2.0))
            .border_1()
            .border_color(gpui::transparent_black())
            .hover(move |style| style.border_color(border));
        if rtl
            && !self
                .header
                .title
                .focus_handle(cx)
                .contains_focused(window, cx)
        {
            return title
                .px(px(TEXT_INSET - 1.0))
                .cursor_text()
                .on_click(cx.listener(|shell, _, window, cx| {
                    shell.focus_title(window, cx);
                }))
                .child(state.title.clone())
                .into_any_element();
        }
        title
            .on_action(cx.listener(|shell, _: &Escape, window, cx| {
                shell.cancel_title(window, cx);
            }))
            .child(
                Input::new(&self.header.title)
                    .appearance(false)
                    .h(px(size::TITLE_ROW - 2.0))
                    .px(px(TEXT_INSET - 1.0))
                    .py_0()
                    .text_size(px(size::TITLE)),
            )
            .into_any_element()
    }

    /// The right side of the header, in the order of f-office.org's cloud bar: the sync
    /// indicator, Files, Share, the theme button, and Connect agent or the agents, always last.
    fn render_cloud_bar(&self, state: &ChromeState, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ChromeTheme::palette(cx);
        let rtl = Catalog::global(cx).is_rtl();
        let bar = div().debug_selector(|| "cloud-bar".to_owned()).flex();
        let mut bar = if rtl {
            bar.flex_row_reverse()
        } else {
            bar.flex_row()
        }
        .flex_none()
        .items_center()
        .gap(px(CLOUD_GAP))
        .child(self.render_sync(&state.sync, cx));

        let files = Command::Host(HostAction::OpenDocumentList);
        if self.available(&files, cx) {
            bar = bar.child(tagged(
                "header-files",
                self.round_button("files", Icon::Folder, cx)
                    .tooltip(t(cx, MessageKey::EditorHeaderFiles))
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.run(files.clone(), window, cx);
                    })),
            ));
        }

        let share = Command::Host(HostAction::Share);
        if self.available(&share, cx) {
            bar = bar.child(tagged(
                "header-share",
                self.pill("share", share, t(cx, MessageKey::CommonShare), cx)
                    .ghost(),
            ));
        }

        bar = bar.child(tagged(
            "header-theme",
            self.render_theme_button(state.view.theme, cx),
        ));

        let agents = Command::Host(HostAction::ConnectAgent);
        if self.available(&agents, cx) {
            let label = agents_label(state.agents, Catalog::global(cx));
            let agents_box = div().debug_selector(|| "header-agents".to_owned());
            let agents_box = if rtl {
                agents_box.mr(px(CLOUD_GAP))
            } else {
                agents_box.ml(px(CLOUD_GAP))
            };
            bar = bar.child(agents_box.child(if state.agents == 0 {
                self.pill("connect-agent", agents, label, cx)
                    .primary()
                    .tooltip(t(cx, MessageKey::EditorHeaderConnectAgentTooltip))
            } else {
                let muted = palette.muted_foreground.hsla();
                self.pill(
                    "connect-agent",
                    agents,
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(dot(muted))
                        .child(label),
                    cx,
                )
                .ghost()
                .tooltip(t(cx, MessageKey::EditorHeaderAgents))
            }));
        }
        bar
    }

    /// The sync indicator: where the document lives and how its saving stands. A file on this
    /// computer shows a page and Local, with a dot while it has unsaved changes and its place in
    /// the tooltip, and never a cloud; a document that a cloud store keeps shows the cloud and
    /// Drive, the arrows and Saving…, Not saved with Retry, or the agent that changed it.
    fn render_sync(&self, sync: &SyncStatus, cx: &mut Context<Self>) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        let muted = palette.muted_foreground.hsla();
        let save = Command::Editor(EditorCommand::SaveNow);
        if let SyncStatus::NotSaved { reason } = sync
            && self.available(&save, cx)
        {
            let tooltip: SharedString = reason
                .clone()
                .map(SharedString::from)
                .unwrap_or_else(|| t(cx, MessageKey::EditorHeaderNotSaved));
            return self
                .pill(
                    "retry-save",
                    save,
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            Icon::CloudError.element(size::HEADER_ICON, palette.destructive.hsla()),
                        )
                        .child(t(cx, MessageKey::EditorHeaderNotSavedRetry)),
                    cx,
                )
                .ghost()
                .tooltip(tooltip)
                .into_any_element();
        }
        let (icon, text, tooltip, unsaved): (Icon, SharedString, SharedString, bool) = match sync {
            SyncStatus::Local { path, modified } => (
                Icon::File,
                t(cx, MessageKey::EditorHeaderLocal),
                local_tooltip(path.as_deref(), *modified, Catalog::global(cx)),
                *modified,
            ),
            SyncStatus::Saved => (
                Icon::CloudSaved,
                t(cx, MessageKey::EditorHeaderDrive),
                t(cx, MessageKey::EditorHeaderDriveSaved),
                false,
            ),
            SyncStatus::Saving => (
                Icon::CloudSaving,
                t(cx, MessageKey::EditorHeaderSaving),
                t(cx, MessageKey::EditorHeaderDriveSaving),
                false,
            ),
            SyncStatus::NotSaved { reason } => (
                Icon::CloudError,
                t(cx, MessageKey::EditorHeaderNotSaved),
                reason
                    .clone()
                    .map(SharedString::from)
                    .unwrap_or_else(|| t(cx, MessageKey::EditorHeaderNotSaved)),
                false,
            ),
            SyncStatus::AgentUpdated { agent_name } => {
                let text = t_fmt(
                    cx,
                    MessageKey::EditorHeaderUpdatedBy,
                    &[("agent", Arg::Str(agent_name))],
                );
                (Icon::CloudSaved, text.clone(), text, false)
            }
        };
        let mut badge = div()
            .id("sync")
            .debug_selector(|| "sync".to_owned())
            .flex()
            .flex_row()
            .items_center()
            .h(px(size::PILL))
            .pl(px(6.0))
            .pr(px(10.0))
            .gap(px(6.0))
            .text_color(muted)
            .font_weight(FontWeight::MEDIUM)
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .child(icon.element(size::HEADER_ICON, muted))
            .child(text);
        if unsaved {
            badge = badge.child(
                div()
                    .debug_selector(|| "sync-unsaved".to_owned())
                    .child(dot(muted).size(px(6.0))),
            );
        }
        badge.into_any_element()
    }

    /// The theme button of f-office.org's header: a round button with the sun while the window
    /// is light and the moon while it is dark, whose menu offers System, Light and Dark, each
    /// with its icon, and marks the choice at its right end.
    fn render_theme_button(&self, current: ThemeMode, cx: &mut Context<Self>) -> impl IntoElement {
        let document = self.target.focus.clone();
        let icon = if ChromeTheme::global(cx).dark {
            Icon::Moon
        } else {
            Icon::Sun
        };
        let theme_name = theme_label_for(current, cx);
        let tooltip = t_fmt(
            cx,
            MessageKey::CommonThemeLabel,
            &[("theme", Arg::Str(theme_name.as_ref()))],
        );
        self.round_button("theme", icon, cx)
            .tooltip(tooltip)
            .dropdown_menu(move |menu, _, cx| {
                let mut menu = menu
                    .action_context(document.clone())
                    .check_side(Side::Right)
                    .min_w(px(144.0));
                for (mode, icon) in [
                    (ThemeMode::System, Icon::Monitor),
                    (ThemeMode::Light, Icon::Sun),
                    (ThemeMode::Dark, Icon::Moon),
                ] {
                    menu = menu.item(
                        PopupMenuItem::new(theme_label_for(mode, cx))
                            .icon(icon.kit_icon())
                            .checked(mode == current)
                            .action(Box::new(RunCommand(Command::Editor(
                                EditorCommand::SetTheme(mode),
                            )))),
                    );
                }
                menu
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{Catalog, agents_label, local_tooltip};

    #[test]
    fn a_local_file_names_its_place_and_its_unsaved_changes() {
        let en = Catalog::english();
        assert_eq!(
            local_tooltip(Some("/files/a.docx"), false, &en),
            "/files/a.docx"
        );
        assert_eq!(
            local_tooltip(Some("/files/a.docx"), true, &en),
            "/files/a.docx (unsaved changes)"
        );
        assert_eq!(local_tooltip(None, true, &en), "Not saved to a file yet");
    }

    #[test]
    fn the_agents_button_says_connect_agent_until_an_agent_connects() {
        let en = Catalog::english();
        assert_eq!(agents_label(0, &en), "Connect agent");
        assert_eq!(agents_label(1, &en), "1 agent");
        assert_eq!(agents_label(3, &en), "3 agents");
    }
}
