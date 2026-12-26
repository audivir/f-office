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
    ImageFormat, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, img, px,
};
use gpui_component::{
    Side, Sizable as _, TitleBar,
    button::{Button, ButtonRounded, ButtonVariants as _},
    input::{Escape, Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    switch::Switch,
    tooltip::Tooltip,
};

use super::command::Command;
use super::command_table::{CONTEXT, RunCommand, label_for, theme_label_for};
use super::connect_agent_popover::agent_live_dot_color;
use super::icons::Icon;
use super::{
    AboutDialogView, ChromeState, EditorShell, SAVE_TO_DRIVE_ITEM_ID, UpdatePillKind,
    show_save_to_drive, tagged,
};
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
pub(super) fn mark_image() -> Arc<Image> {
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

/// The mark at the unified desktop title bar's compact size (22 px).
fn compact_mark_image() -> Arc<Image> {
    static COMPACT_MARK: LazyLock<Arc<Image>> = LazyLock::new(|| {
        let side = size::UNIFIED_MARK;
        let svg = MARK_SVG.replacen(
            MARK_FILE_SIZE,
            &format!(r#"width="{side}" height="{side}""#),
            1,
        );
        Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()))
    });
    COMPACT_MARK.clone()
}

/// The compact F-Office mark in a 28-pixel box for the unified desktop title bar.
fn compact_mark() -> gpui::Div {
    div()
        .debug_selector(|| "mark".to_owned())
        .size(px(size::BUTTON))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .child(img(compact_mark_image()).size(px(size::UNIFIED_MARK)))
}

/// Stops left mouse-down events from reaching `TitleBar`'s window-drag and double-click-zoom
/// listeners so interactive controls inside the unified title bar never accidentally drag or zoom
/// the window.
fn stop_titlebar_drag(container: gpui::Div) -> gpui::Div {
    container.on_mouse_down(MouseButton::Left, |_, window, cx| {
        window.prevent_default();
        cx.stop_propagation();
    })
}

/// Computes a tidy clamped width for the editable filename field in the unified title bar so
/// short filenames sit right beside Save/Print while long filenames have room to breathe.
fn unified_title_width(title: &str, focused: bool) -> f32 {
    let min_width = if focused { 160.0 } else { 84.0 };
    let estimated = (title.chars().count() as f32) * 7.2 + 18.0;
    estimated.clamp(min_width, 260.0)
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
        self.reset_title_display(state.title.clone(), window, cx);
    }

    /// Updates the title input text and resets its caret and horizontal scroll back to the start
    /// so a long filename shows its beginning instead of staying scrolled to the tail.
    fn reset_title_display(
        &self,
        title: SharedString,
        window: &mut Window,
        cx: &mut Context<EditorShell>,
    ) {
        self.title.update(cx, |input, cx| {
            input.set_value(title, window, cx);
            input.set_selected_range(0..0, cx);
        });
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
        self.header.reset_title_display(title.clone(), window, cx);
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
        self.header.reset_title_display(title, window, cx);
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

    /// A compact 28-pixel ghost icon button for the unified desktop title bar.
    fn compact_icon_button(&self, id: &'static str, icon: Icon, cx: &App) -> Button {
        let palette = ChromeTheme::palette(cx);
        Button::new(id)
            .ghost()
            .p_0()
            .size(px(size::BUTTON))
            .rounded(ButtonRounded::Size(px(6.0)))
            .child(icon.element(size::UNIFIED_ICON, palette.muted_foreground.hsla()))
    }

    /// A compact 28-pixel action button in the unified title bar with an action-aware shortcut
    /// tooltip.
    fn titlebar_action_button(
        &self,
        id: &'static str,
        icon: Icon,
        command: Command,
        cx: &mut Context<Self>,
    ) -> Button {
        let palette = ChromeTheme::palette(cx);
        let tooltip = label_for(&command, cx);
        let action = RunCommand(command.clone());
        Button::new(id)
            .ghost()
            .p_0()
            .size(px(size::BUTTON))
            .rounded(ButtonRounded::Size(px(6.0)))
            .tooltip_with_action(tooltip, &action, Some(CONTEXT))
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.run(command.clone(), window, cx);
            }))
            .child(icon.element(size::UNIFIED_ICON, palette.muted_foreground.hsla()))
    }

    /// The header's area: either the unified desktop title bar (with an optional slim menu bar
    /// row underneath on platforms without a native global menu bar), or the classic two-row
    /// f-office.org header for web and embedded builds.
    pub(super) fn render_header(
        &mut self,
        state: &ChromeState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.config().unified_titlebar {
            self.render_unified_header(state, window, cx)
                .into_any_element()
        } else {
            self.render_classic_header(state, window, cx)
                .into_any_element()
        }
    }

    /// Unified desktop header: one 40-pixel `TitleBar` row (window controls, compact mark,
    /// editable filename, Open, Save, Print, open drag area, local AutoSave switch, Local status
    /// pill, Files, Theme), plus a slim 24-pixel menu bar row underneath on Linux/non-macOS
    /// desktops when not collapsed.
    fn render_unified_header(
        &mut self,
        state: &ChromeState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = ChromeTheme::palette(cx);
        let rtl = Catalog::global(cx).is_rtl();
        let request_close = self.target.request_close.clone();

        let left = stop_titlebar_drag(
            div()
                .debug_selector(|| "titlebar-left".to_owned())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.0)),
        );
        let mut left = if rtl {
            left.flex_row_reverse()
        } else {
            left.flex_row()
        }
        .child(compact_mark())
        .child(self.render_unified_title(state, window, cx));

        let open = Command::Host(HostAction::OpenFile);
        if self.available(&open, cx) {
            left = left.child(tagged(
                "titlebar-open",
                self.titlebar_action_button("titlebar-open", Icon::FolderOpen, open, cx),
            ));
        }

        let save = Command::Editor(EditorCommand::SaveNow);
        if self.available(&save, cx) {
            left = left.child(tagged(
                "titlebar-save",
                self.titlebar_action_button("titlebar-save", Icon::Save, save, cx),
            ));
        }

        if show_save_to_drive(self.config(), &state.sync) {
            let cmd = Command::Custom(SharedString::new_static(SAVE_TO_DRIVE_ITEM_ID));
            let tooltip = t(cx, MessageKey::EditorMenuSaveToDrive);
            let palette = ChromeTheme::palette(cx);
            let btn = Button::new("titlebar-save-to-drive")
                .ghost()
                .p_0()
                .size(px(size::BUTTON))
                .rounded(ButtonRounded::Size(px(6.0)))
                .tooltip(tooltip)
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.run(cmd.clone(), window, cx);
                }))
                .child(
                    Icon::CloudUpload.element(size::UNIFIED_ICON, palette.muted_foreground.hsla()),
                );
            left = left.child(tagged("titlebar-save-to-drive", btn));
        }

        let print = Command::Host(HostAction::Print);
        if self.available(&print, cx) {
            left = left.child(tagged(
                "titlebar-print",
                self.titlebar_action_button("titlebar-print", Icon::Print, print, cx),
            ));
        }

        let right = stop_titlebar_drag(
            div()
                .debug_selector(|| "cloud-bar".to_owned())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(CLOUD_GAP)),
        );
        let mut right = if rtl {
            right.flex_row_reverse()
        } else {
            right.flex_row()
        };

        if let Some(enabled) = state.auto_save
            && matches!(state.sync, SyncStatus::Local { .. })
        {
            right = right.child(self.render_autosave_toggle(enabled, cx));
        }

        right = right.child(self.render_sync_with_size(&state.sync, true, cx));

        if self.config().in_app_about_and_updates
            && let Some(pill) = state.update_pill
        {
            right = right.child(self.render_update_pill(pill, cx));
        }

        let files = Command::Host(HostAction::OpenDocumentList);
        if self.available(&files, cx) {
            right = right.child(tagged(
                "header-files",
                self.compact_icon_button("files", Icon::Folder, cx)
                    .tooltip(t(cx, MessageKey::EditorHeaderFiles))
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.run(files.clone(), window, cx);
                    })),
            ));
        }

        if let Some(stack) = self.render_avatar_stack(state, true, window, cx) {
            right = right.child(stack);
        }

        right = right.child(tagged(
            "header-theme",
            self.render_theme_button_with_size(state.view.theme, true, cx),
        ));

        if let Some(agents_box) = self.render_agents_button(state, true, cx) {
            right = right.child(agents_box);
        }

        if self.config().in_app_account
            && let Some(account) = &state.account
        {
            right = right.child(self.render_account_control(account, cx));
        }

        let content = div()
            .id("unified-titlebar-content")
            .debug_selector(|| "unified-titlebar".to_owned())
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .pr(px(8.0))
            .gap(px(6.0));
        let content = if rtl {
            content.flex_row_reverse()
        } else {
            content.flex_row()
        }
        .child(left)
        .child(
            div()
                .id("titlebar-drag-spacer")
                .debug_selector(|| "titlebar-drag-spacer".to_owned())
                .flex_1()
                .min_w(px(16.0))
                .h_full(),
        )
        .child(right);

        let title_bar = TitleBar::new()
            .h(px(size::UNIFIED_TITLEBAR))
            .bg(palette.background.hsla())
            .border_color(palette.border.hsla())
            .on_close_window(move |_, window, cx| {
                if (request_close)(window, cx) {
                    window.remove_window();
                }
            })
            .child(content);

        let mut wrapper = div()
            .id("header")
            .debug_selector(|| "header".to_owned())
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .bg(palette.background.hsla())
            .child(title_bar);

        if self.config().menu_bar && !state.view.compact_chrome {
            let menu_row = div()
                .id("unified-menu-bar")
                .debug_selector(|| "unified-menu-bar".to_owned())
                .flex()
                .flex_none()
                .items_center()
                .h(px(size::MENU_ROW))
                .px(px(size::HEADER_PADDING - TEXT_INSET))
                .bg(palette.background.hsla());
            let menu_row = if rtl {
                menu_row.flex_row_reverse()
            } else {
                menu_row.flex_row()
            }
            .child(self.render_menu_bar(state, window, cx));
            wrapper = wrapper.child(menu_row);
        }

        wrapper
    }

    /// Editable document filename field sized cleanly for the 40-pixel unified desktop title bar.
    fn render_unified_title(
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
        let focused = self.header.has_focus(window, cx);
        let width = unified_title_width(state.title.as_ref(), focused);
        let title = div()
            .id("title")
            .debug_selector(|| "title".to_owned())
            .h(px(size::UNIFIED_TITLE_ROW))
            .w(px(width))
            .flex()
            .items_center()
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(size::UNIFIED_TITLE));
        let title = if rtl { title.justify_end() } else { title };
        if !self.available(&rename, cx) {
            return title
                .px(px(TEXT_INSET))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(state.title.clone())
                .into_any_element();
        }
        let border = palette.border.hsla();
        let title = title
            .rounded(px(6.0))
            .border_1()
            .border_color(if focused {
                border
            } else {
                gpui::transparent_black()
            })
            .hover(move |style| style.border_color(border));
        if rtl && !focused {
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
                    .h(px(size::UNIFIED_TITLE_ROW - 2.0))
                    .px(px(TEXT_INSET - 1.0))
                    .py_0()
                    .text_size(px(size::UNIFIED_TITLE)),
            )
            .into_any_element()
    }

    /// Local AutoSave label and compact switch, shown immediately beside the `Local` status pill.
    fn render_autosave_toggle(&self, enabled: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ChromeTheme::palette(cx);
        let rtl = Catalog::global(cx).is_rtl();
        let label = t(cx, MessageKey::EditorHeaderAutoSave);
        let tooltip = t(cx, MessageKey::EditorHeaderAutoSaveTooltip);
        let label_color = if enabled {
            palette.foreground.hsla()
        } else {
            palette.muted_foreground.hsla()
        };
        let row = div()
            .id("header-autosave")
            .debug_selector(|| "header-autosave".to_owned())
            .flex()
            .flex_none()
            .items_center()
            .h(px(size::BUTTON))
            .px(px(4.0))
            .gap(px(6.0));
        let row = if rtl {
            row.flex_row_reverse()
        } else {
            row.flex_row()
        };
        row.child(
            div()
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(label_color)
                .child(label.clone()),
        )
        .child(
            Switch::new("autosave-switch")
                .small()
                .checked(enabled)
                .accessibility_label(label)
                .tooltip(tooltip)
                .on_change(cx.listener(|shell, checked, window, cx| {
                    shell.set_auto_save(*checked, window, cx);
                })),
        )
    }

    /// Classic f-office.org two-row header (web and embedded builds).
    fn render_classic_header(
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
            row = row.child(self.render_cloud_bar(state, window, cx));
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
    /// indicator, Files, the other people's avatars, Share, the theme button, and Connect agent
    /// or the agents, always last.
    fn render_cloud_bar(
        &self,
        state: &ChromeState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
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

        if let Some(stack) = self.render_avatar_stack(state, false, window, cx) {
            bar = bar.child(stack);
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

        if let Some(agents_box) = self.render_agents_button(state, false, cx) {
            bar = bar.child(agents_box);
        }
        bar
    }

    /// Top-right `Connect agent` / `N agent(s)` pill button shared between the unified desktop
    /// title bar (`compact = true`) and classic cloud bar (`compact = false`).
    fn render_agents_button(
        &self,
        state: &ChromeState,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let agents = Command::Host(HostAction::ConnectAgent);
        if !self.available(&agents, cx) {
            return None;
        }
        let palette = ChromeTheme::palette(cx);
        let rtl = Catalog::global(cx).is_rtl();
        let label = agents_label(state.agents, Catalog::global(cx));
        let height = if compact { size::BUTTON } else { size::PILL };
        let h_pad = if compact { 10.0 } else { PILL_PADDING };
        let base_btn = self
            .header_button("connect-agent", agents, cx)
            .h(px(height))
            .px(px(h_pad))
            .rounded(ButtonRounded::Size(px(height / 2.0)));

        let content = if state.agents == 0 {
            let mut inner = div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .font_weight(FontWeight::MEDIUM)
                .child(label);
            if compact {
                inner = inner.text_size(px(12.5));
            }
            base_btn
                .primary()
                .tooltip(t(cx, MessageKey::EditorHeaderConnectAgentTooltip))
                .child(inner)
        } else {
            let green = agent_live_dot_color(cx);
            let mut inner = div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .font_weight(FontWeight::MEDIUM)
                .child(dot(green))
                .child(label);
            if compact {
                inner = inner.text_size(px(12.5));
            }
            let btn = base_btn
                .ghost()
                .tooltip(t(cx, MessageKey::EditorHeaderAgents))
                .child(inner);
            if compact {
                btn.border_1().border_color(palette.border.hsla())
            } else {
                btn
            }
        };

        let box_div = div().debug_selector(|| "header-agents".to_owned());
        let box_div = if rtl {
            box_div.mr(px(CLOUD_GAP))
        } else {
            box_div.ml(px(CLOUD_GAP))
        };
        Some(box_div.child(content))
    }

    /// Quiet desktop-only top-bar update pill shown ONLY when an update is `ReadyToRestart`
    /// (`"Restart to update"`) or `Available` (`"Update available"`). Clicking opens the About &
    /// Updates dialog. Never rendered on web / embedded builds.
    fn render_update_pill(&self, pill: UpdatePillKind, cx: &mut Context<Self>) -> gpui::Div {
        let palette = ChromeTheme::palette(cx);
        let accent = match pill {
            UpdatePillKind::ReadyToRestart => agent_live_dot_color(cx),
            UpdatePillKind::Available => palette.primary.hsla(),
        };
        let label = pill.label();
        let btn = Button::new("header-update-pill")
            .ghost()
            .h(px(size::BUTTON))
            .px(px(10.0))
            .rounded(ButtonRounded::Size(px(size::BUTTON / 2.0)))
            .bg(palette.muted.hsla().opacity(0.65))
            .border_1()
            .border_color(palette.border.hsla())
            .tooltip(label)
            .on_click(cx.listener(|shell, _, window, cx| {
                shell.open_about_dialog(AboutDialogView::About, window, cx);
            }))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.foreground.hsla())
                    .child(dot(accent).size(px(7.0)))
                    .child(label),
            );
        tagged("header-update-pill", btn)
    }

    /// The sync indicator: where the document lives and how its saving stands. A file on this
    /// computer shows a page and Local, with a dot while it has unsaved changes and its place in
    /// the tooltip, and never a cloud; a document that a cloud store keeps shows the cloud and
    /// Drive, the arrows and Saving…, Not saved with Retry, or the agent that changed it.
    fn render_sync(&self, sync: &SyncStatus, cx: &mut Context<Self>) -> AnyElement {
        self.render_sync_with_size(sync, false, cx)
    }

    fn render_sync_with_size(
        &self,
        sync: &SyncStatus,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        let muted = palette.muted_foreground.hsla();
        let icon_size = if compact {
            size::UNIFIED_SYNC_ICON
        } else {
            size::HEADER_ICON
        };
        let badge_height = if compact { size::BUTTON } else { size::PILL };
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
                        .child(Icon::CloudError.element(icon_size, palette.destructive.hsla()))
                        .child(t(cx, MessageKey::EditorHeaderNotSavedRetry)),
                    cx,
                )
                .ghost()
                .tooltip(tooltip)
                .into_any_element();
        }
        let clickable_local = show_save_to_drive(self.config(), sync);
        let (icon, text, tooltip, unsaved): (Icon, SharedString, SharedString, bool) = match sync {
            SyncStatus::Local { path, modified } => {
                let local_tip = local_tooltip(path.as_deref(), *modified, Catalog::global(cx));
                let tooltip = if clickable_local {
                    let save_label = t(cx, MessageKey::EditorMenuSaveToDrive);
                    format!("{local_tip} · {save_label}").into()
                } else {
                    local_tip
                };
                (
                    Icon::File,
                    t(cx, MessageKey::EditorHeaderLocal),
                    tooltip,
                    *modified,
                )
            }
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
            .h(px(badge_height))
            .pl(px(6.0))
            .pr(px(if compact { 6.0 } else { 10.0 }))
            .gap(px(6.0))
            .text_color(muted)
            .font_weight(FontWeight::MEDIUM)
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .child(icon.element(icon_size, muted))
            .child(text);
        if clickable_local {
            let hover_bg = palette.muted.hsla();
            let cmd = Command::Custom(SharedString::new_static(SAVE_TO_DRIVE_ITEM_ID));
            badge = badge
                .rounded(px(6.0))
                .cursor_pointer()
                .hover(move |style| style.bg(hover_bg))
                .active(move |style| style.bg(hover_bg))
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.run(cmd.clone(), window, cx);
                }));
        }
        if compact {
            badge = badge.text_size(px(13.0));
        }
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
        self.render_theme_button_with_size(current, false, cx)
    }

    fn render_theme_button_with_size(
        &self,
        current: ThemeMode,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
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
        let trigger = if compact {
            self.compact_icon_button("theme", icon, cx)
        } else {
            self.round_button("theme", icon, cx)
        };
        trigger.tooltip(tooltip).dropdown_menu(move |menu, _, cx| {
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
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{
        App, AppContext as _, Context, Entity, FocusHandle, Focusable, InteractiveElement as _,
        IntoElement, Render, SharedString, TestAppContext, VisualTestContext, Window, div, px,
    };

    use super::{Catalog, EditorShell, agents_label, local_tooltip};
    use crate::chrome::{ChromeConfig, ChromeState, ChromeTarget, test_chrome_state};
    use crate::contract::{
        CommandOutcome, EditRefusal, EditorCommand, HostAction, HostCapabilities,
    };

    struct TitleTestDoc {
        focus: FocusHandle,
        state: ChromeState,
        config: ChromeConfig,
        renamed: Vec<String>,
    }

    impl TitleTestDoc {
        fn new(title: &str, cx: &mut Context<Self>) -> Self {
            let mut config = ChromeConfig::full();
            config.unified_titlebar = true;
            let state = test_chrome_state(title, Some("/tmp/test.docx"));
            Self {
                focus: cx.focus_handle(),
                state,
                config,
                renamed: Vec::new(),
            }
        }
    }

    impl Focusable for TitleTestDoc {
        fn focus_handle(&self, _cx: &App) -> FocusHandle {
            self.focus.clone()
        }
    }

    impl Render for TitleTestDoc {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().track_focus(&self.focus)
        }
    }

    impl ChromeTarget for TitleTestDoc {
        fn chrome_state(&self, _cx: &App) -> ChromeState {
            self.state.clone()
        }

        fn supports(&self, _command: &EditorCommand) -> bool {
            true
        }

        fn host_capabilities(&self) -> HostCapabilities {
            HostCapabilities::default()
        }

        fn dispatch(
            &mut self,
            _command: EditorCommand,
            _window: &mut Window,
            _cx: &mut Context<Self>,
        ) -> Result<CommandOutcome, EditRefusal> {
            Ok(CommandOutcome::NoOp)
        }

        fn host_action(
            &mut self,
            action: HostAction,
            _window: &mut Window,
            cx: &mut Context<Self>,
        ) {
            if let HostAction::RenameDocument { title } = action {
                self.state.title = title.clone().into();
                self.renamed.push(title);
                cx.notify();
            }
        }

        fn clear_refusal(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

        fn chrome_config(&self) -> &ChromeConfig {
            &self.config
        }
    }

    /// Focuses the title input and moves the caret to the end of its text so the single-line
    /// viewport scrolls horizontally past the left edge, returning the scrolled x offset.
    fn focus_and_scroll_title_to_tail(
        shell: &Entity<EditorShell>,
        vcx: &mut VisualTestContext,
    ) -> f32 {
        shell.update_in(vcx, |shell, window, cx| {
            shell.header.title.update(cx, |input, cx| {
                input.focus(window, cx);
                let end = input.value().len();
                input.set_selected_range(end..end, cx);
            });
        });
        vcx.run_until_parked();
        vcx.refresh().expect("refresh test window");
        vcx.run_until_parked();
        let x: f32 = shell.read_with(vcx, |shell, cx| {
            f32::from(shell.header.title.read(cx).scroll_offset().x)
        });
        assert!(
            x < 0.0,
            "precondition: long title should scroll past the start while editing its tail, got x={x}"
        );
        x
    }

    fn assert_title_at_start(
        shell: &Entity<EditorShell>,
        vcx: &mut VisualTestContext,
        expected: &str,
        context: &str,
    ) {
        // Render two frames so any one-frame deferred scroll override is consumed and the real
        // steady-state horizontal scroll offset is verified.
        vcx.run_until_parked();
        vcx.refresh().expect("refresh test window");
        vcx.run_until_parked();
        vcx.refresh().expect("refresh test window");
        vcx.run_until_parked();
        let (value, scroll_x, selection, focused) = vcx.update(|window, cx| {
            let shell = shell.read(cx);
            let input = shell.header.title.read(cx);
            (
                input.value(),
                input.scroll_offset().x,
                input.selected_range(),
                shell.header.has_focus(window, cx),
            )
        });
        assert!(!focused, "{context}: title input should not retain focus");
        assert_eq!(value.as_ref(), expected, "{context}: title value mismatch");
        assert_eq!(
            scroll_x,
            px(0.0),
            "{context}: horizontal scroll offset should reset to 0 (selection={selection:?}, focused={focused})"
        );
        assert_eq!(
            selection,
            0..0,
            "{context}: caret/selection should reset to 0..0"
        );
    }

    #[gpui::test]
    fn long_title_resets_horizontal_scroll_on_commit_blur_cancel_and_sync(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let initial_long =
            "Quarterly-Financial-Review-And-Operating-Plan-2026-Final-Revision-Desktop";
        let renamed_long =
            "Annual-Strategic-Board-Presentation-With-Appendix-Tables-And-Charts-2026";
        let synced_long = "Synced-Long-Document-Filename-Loaded-From-Host-Filesystem-Archive-2026";

        let doc_slot: Rc<RefCell<Option<Entity<TitleTestDoc>>>> = Rc::default();
        let doc_slot_init = doc_slot.clone();
        let (shell, vcx) = cx.add_window_view(|window, cx| {
            let doc = cx.new(|cx| TitleTestDoc::new(initial_long, cx));
            *doc_slot_init.borrow_mut() = Some(doc.clone());
            EditorShell::new(doc, window, cx)
        });
        vcx.update(|window, _| window.activate_window());
        vcx.run_until_parked();
        let doc = doc_slot.borrow().clone().expect("doc");

        // 1. Edit and commit a new long filename via Enter -> scroll resets to 0.
        shell.update_in(vcx, |shell, window, cx| {
            shell.header.title.update(cx, |input, cx| {
                input.focus(window, cx);
                input.set_value(SharedString::from(renamed_long), window, cx);
                let end = input.value().len();
                input.set_selected_range(end..end, cx);
            });
        });
        vcx.run_until_parked();
        vcx.refresh().expect("refresh test window");
        vcx.run_until_parked();
        let edited_x: f32 = shell.read_with(vcx, |shell, cx| {
            f32::from(shell.header.title.read(cx).scroll_offset().x)
        });
        assert!(
            edited_x < 0.0,
            "precondition: typing a long title should scroll to its tail, got x={edited_x}"
        );
        vcx.simulate_keystrokes("enter");
        assert_title_at_start(&shell, vcx, renamed_long, "after Enter commit");
        assert_eq!(
            doc.read_with(vcx, |doc, _| doc.renamed.clone()),
            vec![renamed_long.to_owned()]
        );

        // 2. Focus, scroll to the tail without changing the title, then blur -> scroll resets to 0.
        focus_and_scroll_title_to_tail(&shell, vcx);
        shell.update_in(vcx, |shell, window, cx| {
            shell.focus_document(window, cx);
        });
        assert_title_at_start(&shell, vcx, renamed_long, "after unchanged blur");

        // 3. Focus, edit, scroll to the tail, then cancel via Escape -> scroll resets to 0.
        shell.update_in(vcx, |shell, window, cx| {
            shell.header.title.update(cx, |input, cx| {
                input.focus(window, cx);
                input.set_value(
                    SharedString::from(format!("{renamed_long}-unsaved-draft-suffix")),
                    window,
                    cx,
                );
                let end = input.value().len();
                input.set_selected_range(end..end, cx);
            });
        });
        vcx.run_until_parked();
        vcx.refresh().expect("refresh test window");
        vcx.run_until_parked();
        shell.update_in(vcx, |shell, window, cx| {
            shell.cancel_title(window, cx);
        });
        assert_title_at_start(&shell, vcx, renamed_long, "after Escape cancel");

        // 4. Host syncs a new long title while unfocused -> scroll and caret start at 0.
        doc.update(vcx, |doc, cx| {
            doc.state.title = synced_long.into();
            cx.notify();
        });
        assert_title_at_start(&shell, vcx, synced_long, "after host sync");
    }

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
