//! In-app Documents / Recent Files panel for the desktop app.
//!
//! Opened from the top-bar folder button (`HostAction::OpenDocumentList`) when
//! [`super::ChromeConfig::in_app_documents_panel`] is enabled. Web / embedded builds leave that
//! flag off and continue forwarding `OpenDocumentList` directly to their JavaScript host.
//!
//! Styled as a clean modal overlay matching f-office.org's Files view in light and dark themes:
//! - Header with "Documents" title and close button;
//! - Top actions: **New document** (`Cmd/Ctrl+N`) and **Open from computer…** (`Cmd/Ctrl+O`);
//! - **Recent** tab listing up to 20 persisted `.docx` files with file icon, title, abbreviated
//!   folder path (`~/`), human-friendly last-modified timestamp, current-file highlight, per-row
//!   remove (without touching disk), "Clear recent", and clean empty state;
//! - **F-Office Drive** tab with an honest local-first notice (zero fake auth buttons or dead
//!   network calls).

use gpui::{
    AnyElement, App, Context, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_base::actions::Cancel;
use gpui_component::{
    Sizable as _,
    button::{Button, ButtonRounded, ButtonVariants as _},
    input::Escape,
    scroll::ScrollableElement as _,
};

use super::command::Command;
use super::dialogs;
use super::icons::Icon;
use super::{EditorShell, RecentDocument, surface, tagged};
use crate::contract::HostAction;
use crate::i18n::{Catalog, MessageKey, t};
use crate::theme::{ChromeTheme, size};

/// Active tab inside the in-app Documents panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum DocumentsTab {
    #[default]
    Recent,
    Drive,
}

/// Modal state of the in-app Documents panel.
pub(super) struct DocumentsPanelState {
    open: bool,
    tab: DocumentsTab,
    focus: FocusHandle,
    recent: Vec<RecentDocument>,
}

impl DocumentsPanelState {
    pub(super) fn new(cx: &mut Context<EditorShell>) -> Self {
        Self {
            open: false,
            tab: DocumentsTab::Recent,
            focus: cx.focus_handle(),
            recent: Vec::new(),
        }
    }

    pub(super) const fn is_open(&self) -> bool {
        self.open
    }

    pub(super) fn has_focus(&self, window: &Window, cx: &gpui::App) -> bool {
        self.open && self.focus.contains_focused(window, cx)
    }
}

impl EditorShell {
    /// Whether the in-app Documents panel is currently open.
    #[must_use]
    pub fn documents_panel_open(&self) -> bool {
        self.documents_panel.is_open()
    }

    /// Opens the in-app Documents panel, refreshing recent files from the host and focusing the
    /// panel so Escape dismisses it cleanly.
    pub fn open_documents_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu_bar.close();
        self.close_toolbar_popups(cx);
        self.documents_panel.recent = (self.target.recent_documents)(cx);
        self.documents_panel.tab = DocumentsTab::Recent;
        self.documents_panel.open = true;
        self.documents_panel.focus.focus(window, cx);
        self.bars.notify_header(cx);
        cx.notify();
    }

    /// Closes the in-app Documents panel and returns keyboard focus to the document view.
    pub fn close_documents_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.documents_panel.open {
            return;
        }
        self.documents_panel.open = false;
        self.focus_document(window, cx);
        cx.notify();
    }

    /// Refreshes the cached recent-documents list shown inside an open Documents panel.
    pub(super) fn refresh_documents_panel(&mut self, cx: &mut Context<Self>) {
        if self.documents_panel.open {
            self.documents_panel.recent = (self.target.recent_documents)(cx);
            cx.notify();
        }
    }

    fn set_documents_tab(&mut self, tab: DocumentsTab, cx: &mut Context<Self>) {
        if self.documents_panel.tab != tab {
            self.documents_panel.tab = tab;
            cx.notify();
        }
    }

    /// Renders the modal Documents panel overlay when open.
    pub(super) fn render_documents_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        let rtl = Catalog::global(cx).is_rtl();
        let tab = self.documents_panel.tab;
        let recent = &self.documents_panel.recent;

        let header = {
            let row = div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .text_size(px(18.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(palette.foreground.hsla())
                        .child(t(cx, MessageKey::EditorHeaderDocuments)),
                )
                .child(tagged(
                    "documents-close",
                    Button::new("documents-close")
                        .ghost()
                        .p_0()
                        .size(px(size::BUTTON))
                        .rounded(ButtonRounded::Size(px(6.0)))
                        .tooltip(t(cx, MessageKey::CommonClose))
                        .on_click(cx.listener(|shell, _, window, cx| {
                            shell.close_documents_panel(window, cx);
                        }))
                        .child(Icon::Close.element(16.0, palette.muted_foreground.hsla())),
                ));
            if rtl {
                row.flex_row_reverse()
            } else {
                row.flex_row()
            }
        };

        let actions = {
            let mut row = div().flex().items_center().gap_2();
            row = if rtl {
                row.flex_row_reverse()
            } else {
                row.flex_row()
            };
            let new_cmd = Command::Host(HostAction::NewDocument);
            if self.available(&new_cmd, cx) {
                row = row.child(tagged(
                    "documents-new",
                    Button::new("documents-new")
                        .primary()
                        .small()
                        .h(px(34.0))
                        .px_3()
                        .on_click(cx.listener(move |shell, _, window, cx| {
                            shell.close_documents_panel(window, cx);
                            shell.run(new_cmd.clone(), window, cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .font_weight(FontWeight::MEDIUM)
                                .child(Icon::Plus.element(15.0, palette.primary_foreground.hsla()))
                                .child(t(cx, MessageKey::EditorDocumentsNewDocument)),
                        ),
                ));
            }
            let open_cmd = Command::Host(HostAction::OpenFile);
            if self.available(&open_cmd, cx) {
                row = row.child(tagged(
                    "documents-open",
                    Button::new("documents-open")
                        .outline()
                        .small()
                        .h(px(34.0))
                        .px_3()
                        .on_click(cx.listener(move |shell, _, window, cx| {
                            shell.close_documents_panel(window, cx);
                            shell.run(open_cmd.clone(), window, cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .font_weight(FontWeight::MEDIUM)
                                .child(Icon::Folder.element(15.0, palette.foreground.hsla()))
                                .child(t(cx, MessageKey::EditorDocumentsOpenFromComputer)),
                        ),
                ));
            }
            row
        };

        let tab_bar = self.render_documents_tab_bar(tab, recent.len(), rtl, cx);
        let body = match tab {
            DocumentsTab::Recent => self.render_recent_list(recent, rtl, cx),
            DocumentsTab::Drive => self.render_drive_notice(cx),
        };

        div()
            .id("documents-backdrop")
            .debug_selector(|| "documents-backdrop".to_owned())
            .absolute()
            .inset_0()
            .occlude()
            .bg(gpui::black().opacity(0.32))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|shell, _, window, cx| {
                    shell.close_documents_panel(window, cx);
                }),
            )
            .flex()
            .items_center()
            .justify_center()
            .child(
                surface(cx)
                    .id("documents-panel")
                    .debug_selector(|| "documents-panel".to_owned())
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .key_context(dialogs::CONTEXT)
                    .track_focus(&self.documents_panel.focus)
                    .on_action(cx.listener(|shell, _: &Escape, window, cx| {
                        shell.close_documents_panel(window, cx);
                    }))
                    .on_action(cx.listener(|shell, _: &Cancel, window, cx| {
                        shell.close_documents_panel(window, cx);
                    }))
                    .w(px(580.0))
                    .max_h(px(540.0))
                    .p_5()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .text_color(palette.foreground.hsla())
                    .text_size(px(size::TEXT))
                    .child(header)
                    .child(actions)
                    .child(tab_bar)
                    .child(body),
            )
            .into_any_element()
    }

    fn render_documents_tab_bar(
        &self,
        active: DocumentsTab,
        recent_count: usize,
        rtl: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let palette = ChromeTheme::palette(cx);
        let active_bg = palette.secondary.hsla();
        let active_fg = palette.foreground.hsla();
        let inactive_fg = palette.muted_foreground.hsla();

        let tab_button = |id: &'static str,
                          selector: &'static str,
                          target_tab: DocumentsTab,
                          content: gpui::Div| {
            let is_active = active == target_tab;
            let btn = Button::new(id)
                .ghost()
                .small()
                .h(px(30.0))
                .px(px(10.0))
                .rounded(ButtonRounded::Size(px(7.0)))
                .text_color(if is_active { active_fg } else { inactive_fg })
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.set_documents_tab(target_tab, cx);
                }))
                .child(content);
            let btn = if is_active { btn.bg(active_bg) } else { btn };
            tagged(selector, btn)
        };

        let mut recent_label = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .font_weight(FontWeight::MEDIUM)
            .child(t(cx, MessageKey::EditorDocumentsRecentTab));
        if recent_count > 0 {
            recent_label = recent_label.child(
                div()
                    .px(px(6.0))
                    .py(px(1.0))
                    .rounded_full()
                    .bg(palette.muted.hsla())
                    .text_size(px(11.0))
                    .text_color(palette.muted_foreground.hsla())
                    .child(recent_count.to_string()),
            );
        }

        let drive_label = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .font_weight(FontWeight::MEDIUM)
            .child(Icon::CloudSaved.element(
                15.0,
                if active == DocumentsTab::Drive {
                    active_fg
                } else {
                    inactive_fg
                },
            ))
            .child(t(cx, MessageKey::EditorDocumentsDriveTab));

        let mut tabs = div().flex().items_center().gap_1();
        tabs = if rtl {
            tabs.flex_row_reverse()
        } else {
            tabs.flex_row()
        }
        .child(tab_button(
            "documents-tab-recent",
            "documents-tab-recent",
            DocumentsTab::Recent,
            recent_label,
        ))
        .child(tab_button(
            "documents-tab-drive",
            "documents-tab-drive",
            DocumentsTab::Drive,
            drive_label,
        ));

        let mut bar = div()
            .flex()
            .items_center()
            .justify_between()
            .pb_2()
            .border_b_1()
            .border_color(palette.border.hsla())
            .child(tabs);
        bar = if rtl {
            bar.flex_row_reverse()
        } else {
            bar.flex_row()
        };

        if active == DocumentsTab::Recent && recent_count > 0 {
            bar = bar.child(tagged(
                "documents-clear-recent",
                Button::new("documents-clear-recent")
                    .ghost()
                    .small()
                    .h(px(28.0))
                    .px_2()
                    .text_color(palette.muted_foreground.hsla())
                    .label(t(cx, MessageKey::EditorDocumentsClearRecent))
                    .on_click(cx.listener(|shell, _, _, cx| {
                        shell.clear_recent_documents(cx);
                    })),
            ));
        }

        bar
    }

    fn render_recent_list(
        &self,
        recent: &[RecentDocument],
        rtl: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        if recent.is_empty() {
            return div()
                .id("documents-empty")
                .debug_selector(|| "documents-empty".to_owned())
                .py_8()
                .px_4()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .child(Icon::Folder.element(28.0, palette.muted_foreground.hsla().opacity(0.65)))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.foreground.hsla())
                        .child(t(cx, MessageKey::EditorDocumentsEmptyTitle)),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(palette.muted_foreground.hsla())
                        .child(t(cx, MessageKey::EditorDocumentsEmptySubtitle)),
                )
                .into_any_element();
        }

        let hover_bg = palette.accent.hsla();
        let current_bg = palette.agent_soft.hsla();
        let current_border = palette.agent_line.hsla();
        let current_badge_text = t(cx, MessageKey::EditorDocumentsCurrent);
        let remove_tooltip = t(cx, MessageKey::EditorDocumentsRemoveFromRecent);

        let mut list = div()
            .id("documents-recent-list")
            .debug_selector(|| "documents-recent-list".to_owned())
            .max_h(px(310.0))
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap(px(4.0));

        for (index, doc) in recent.iter().enumerate() {
            let open_path = doc.path.clone();
            let remove_path = doc.path.clone();
            let is_current = doc.is_current;
            let icon_color = if is_current {
                palette.primary.hsla()
            } else {
                palette.muted_foreground.hsla()
            };

            let mut title_line = div().flex().items_center().gap(px(6.0)).min_w_0();
            title_line = if rtl {
                title_line.flex_row_reverse()
            } else {
                title_line.flex_row()
            }
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(14.0))
                    .text_color(palette.foreground.hsla())
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(doc.title.clone()),
            );

            if is_current {
                title_line = title_line.child(
                    div()
                        .debug_selector(|| "documents-current-badge".to_owned())
                        .flex_none()
                        .px(px(6.0))
                        .py(px(1.0))
                        .rounded_full()
                        .bg(current_bg)
                        .border_1()
                        .border_color(current_border)
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.primary.hsla())
                        .child(current_badge_text.clone()),
                );
            }

            let text_col = div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(title_line)
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(palette.muted_foreground.hsla())
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(doc.folder.clone()),
                );

            let remove_btn = div()
                .flex_none()
                .debug_selector(move || format!("documents-recent-remove-{index}"))
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .child(
                    Button::new(("recent-remove", index))
                        .ghost()
                        .p_0()
                        .size(px(24.0))
                        .rounded(ButtonRounded::Size(px(6.0)))
                        .tooltip(remove_tooltip.clone())
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            cx.stop_propagation();
                            shell.remove_recent_document(remove_path.as_ref(), cx);
                        }))
                        .child(Icon::Close.element(13.0, palette.muted_foreground.hsla())),
                );

            let mut right_col = div().flex().flex_none().items_center().gap_2();
            right_col = if rtl {
                right_col.flex_row_reverse()
            } else {
                right_col.flex_row()
            };
            if !doc.modified_label.is_empty() {
                right_col = right_col.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(palette.muted_foreground.hsla())
                        .whitespace_nowrap()
                        .child(doc.modified_label.clone()),
                );
            }
            right_col = right_col.child(remove_btn);

            let mut row = div()
                .id(("recent-row", index))
                .debug_selector(move || format!("documents-recent-row-{index}"))
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .px_3()
                .py_2()
                .rounded(px(8.0))
                .border_1()
                .border_color(if is_current {
                    current_border
                } else {
                    gpui::transparent_black()
                })
                .cursor_pointer()
                .hover(move |style| style.bg(hover_bg))
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.open_recent_document(open_path.as_ref(), window, cx);
                }));
            if is_current {
                row = row.bg(current_bg);
            }
            let row = if rtl {
                row.flex_row_reverse()
            } else {
                row.flex_row()
            }
            .child(Icon::File.element(18.0, icon_color))
            .child(text_col)
            .child(right_col);

            list = list.child(row);
        }

        list.into_any_element()
    }

    fn render_drive_notice(&self, cx: &App) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        div()
            .id("documents-drive-pane")
            .debug_selector(|| "documents-drive-pane".to_owned())
            .py_8()
            .px_6()
            .rounded(px(10.0))
            .bg(palette.secondary.hsla())
            .border_1()
            .border_color(palette.border.hsla())
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .child(Icon::CloudSaved.element(28.0, palette.muted_foreground.hsla()))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.foreground.hsla())
                    .child(t(cx, MessageKey::EditorDocumentsDriveTab)),
            )
            .child(
                div()
                    .max_w(px(420.0))
                    .text_center()
                    .text_size(px(13.0))
                    .text_color(palette.muted_foreground.hsla())
                    .child(t(cx, MessageKey::EditorDocumentsDriveNotice)),
            )
            .into_any_element()
    }
}
