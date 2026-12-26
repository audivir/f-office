//! Compact top-right Files popover for the desktop app: Recent files, an in-UI local folder
//! explorer, and the folders and Word files of the signed-in user's F-Office Drive.
//!
//! Opened from the top-bar folder button (`HostAction::OpenDocumentList`) when
//! [`super::ChromeConfig::in_app_documents_panel`] is enabled. Web / embedded builds leave that
//! flag off and continue forwarding `OpenDocumentList` directly to their JavaScript host.
//!
//! Anchored directly below the `header-files` button with no dark backdrop (matching web
//! `QuickFiles`), dismissing on `Escape` or any click outside. The **Recent** tab, the **Files**
//! folder explorer and the **Drive** tab share one explorer row component, and the two folder
//! lists share one list and breadcrumb UI, whose clicks go to the computer or to the Drive by the
//! list's [`Source`]. The Drive tab asks the person to sign in while nobody is signed in.

use gpui::{
    AnyElement, AppContext as _, ClickEvent, Context, Entity, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};
use gpui_base::actions::Cancel;
use gpui_component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonRounded, ButtonVariants as _},
    input::{Escape, Input, InputEvent, InputState},
    scroll::ScrollableElement as _,
};

use super::command::Command;
use super::command_table::{CONTEXT, RunCommand, label_for};
use super::dialogs;
use super::icons::Icon;
use super::{
    AccountAction, AccountState, AccountStatus, EditorShell, FolderCrumb, FolderEntry,
    FolderEntryKind, FolderListing, PopoverFocus, RecentDocument, surface, tagged,
};
use crate::contract::HostAction;
use crate::i18n::{Catalog, MessageKey, t};
use crate::theme::{ChromeTheme, size};

/// Popover width in logical pixels (matches compact top-right dropdown ergonomics).
const POPOVER_WIDTH: f32 = 380.0;

/// Maximum popover height in logical pixels.
const POPOVER_MAX_HEIGHT: f32 = 460.0;

/// Horizontal margin from the window edge when anchored under the top-right folder button.
const POPOVER_EDGE_INSET: f32 = 12.0;

/// Maximum breadcrumb segments displayed before eliding earlier ancestors with `…`.
const MAX_VISIBLE_CRUMBS: usize = 3;

/// Active tab inside the top-right Files popover.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum DocumentsTab {
    #[default]
    Recent,
    Files,
    /// The folders and Word files of the user's F-Office Drive, on a host with the account.
    Drive,
}

/// Where the items of a folder list are, which decides where its clicks go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    /// The folders of this computer.
    Computer,
    /// The folders of the user's F-Office Drive.
    Drive,
}

/// The search field of the Drive tab, which filters the shown folder's items by name.
struct DriveSearch {
    input: Entity<InputState>,
    _events: Subscription,
}

/// State of the top-right Files popover.
pub(super) struct DocumentsPanelState {
    popover: PopoverFocus,
    tab: DocumentsTab,
    recent: Vec<RecentDocument>,
    folder: FolderListing,
    folder_loaded: bool,
    /// The Drive tab's search field, made when the tab first opens.
    drive_search: Option<DriveSearch>,
}

impl DocumentsPanelState {
    pub(super) fn new(cx: &mut Context<EditorShell>) -> Self {
        Self {
            popover: PopoverFocus::new(cx),
            tab: DocumentsTab::Recent,
            recent: Vec::new(),
            folder: FolderListing::default(),
            folder_loaded: false,
            drive_search: None,
        }
    }

    pub(super) const fn popover(&self) -> &PopoverFocus {
        &self.popover
    }
}

/// Shared layout parameters for one row in the Files popover (recent document, subfolder, or local
/// document).
struct ExplorerRowSpec {
    id: (&'static str, usize),
    selector: String,
    icon: Icon,
    icon_color: Hsla,
    title: SharedString,
    subtitle: Option<SharedString>,
    modified_label: SharedString,
    is_current: bool,
    trailing: Option<AnyElement>,
}

impl EditorShell {
    /// Whether the in-app Files popover is currently open.
    #[must_use]
    pub fn documents_panel_open(&self) -> bool {
        self.documents_panel.popover.is_open()
    }

    /// Opens the top-right Files popover on the **Recent** tab, refreshing recent files from the
    /// host and focusing the popover so `Escape` dismisses it cleanly.
    pub fn open_documents_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu_bar.close();
        self.close_toolbar_popups(cx);
        if self.connect_agent_popover.popover().is_open() {
            self.close_connect_agent_popover(window, cx);
        }
        if self.account_popover_open() {
            self.close_account_popover(window, cx);
        }
        self.documents_panel.recent = (self.target.recent_documents)(cx);
        self.documents_panel.tab = DocumentsTab::Recent;
        self.documents_panel.folder_loaded = false;
        self.documents_panel.popover.open = true;
        self.documents_panel.popover.focus.focus(window, cx);
        self.bars.notify_header(cx);
        cx.notify();
    }

    /// Opens the top-right Files popover directly on the **Files** folder explorer tab.
    pub fn open_documents_files_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.documents_panel.popover.open {
            self.open_documents_panel(window, cx);
        }
        self.set_documents_tab(DocumentsTab::Files, cx);
    }

    /// Closes the top-right Files popover and returns keyboard focus to the document view.
    pub fn close_documents_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.documents_panel.popover.open {
            return;
        }
        self.documents_panel.popover.open = false;
        self.focus_document(window, cx);
        cx.notify();
    }

    /// Refreshes the cached lists shown inside an open Files popover.
    pub(super) fn refresh_documents_panel(&mut self, cx: &mut Context<Self>) {
        if !self.documents_panel.popover.open {
            return;
        }
        self.documents_panel.recent = (self.target.recent_documents)(cx);
        if self.documents_panel.folder_loaded {
            let current = self.documents_panel.folder.current.clone();
            let path = (!current.is_empty()).then_some(current.as_ref());
            self.documents_panel.folder = (self.target.list_folder)(path, cx);
        }
        cx.notify();
    }

    /// Opens the top-right Files popover directly on the **Drive** tab, which lists the shown
    /// Drive folder again.
    pub fn open_documents_drive_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.documents_panel.popover.open {
            self.open_documents_panel(window, cx);
        }
        self.show_drive_tab(window, cx);
    }

    /// Shows the Drive tab: makes its search field once, and asks the host to list the shown
    /// folder again while someone is signed in.
    fn show_drive_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.documents_panel.drive_search.is_none() {
            let placeholder = t(cx, MessageKey::EditorDocumentsDriveSearch);
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
            let events = cx.subscribe_in(
                &input,
                window,
                |_: &mut EditorShell, _, event: &InputEvent, _, cx: &mut Context<EditorShell>| {
                    if let InputEvent::Change = event {
                        cx.notify();
                    }
                },
            );
            self.documents_panel.drive_search = Some(DriveSearch {
                input,
                _events: events,
            });
        }
        self.documents_panel.tab = DocumentsTab::Drive;
        if signed_in(self.frame_state(cx).account.as_ref()) {
            (self.target.account_action)(AccountAction::RefreshDrive, window, cx);
        }
        cx.notify();
    }

    /// Lists the folder `path` of `source`.
    fn browse_in(
        &mut self,
        source: Source,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match source {
            Source::Computer => self.browse_folder(Some(path), cx),
            Source::Drive => {
                if let Some(search) = &self.documents_panel.drive_search {
                    search
                        .input
                        .update(cx, |input, cx| input.set_value("", window, cx));
                }
                let folder = SharedString::from(path.to_owned());
                (self.target.account_action)(AccountAction::BrowseDrive(folder), window, cx);
            }
        }
    }

    /// Opens the document `path` of `source`.
    fn open_in(&mut self, source: Source, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        match source {
            Source::Computer => self.open_recent_document(path, window, cx),
            Source::Drive => {
                self.close_documents_panel(window, cx);
                let file = SharedString::from(path.to_owned());
                (self.target.account_action)(AccountAction::OpenDriveFile(file), window, cx);
            }
        }
    }

    fn set_documents_tab(&mut self, tab: DocumentsTab, cx: &mut Context<Self>) {
        let changed = self.documents_panel.tab != tab;
        self.documents_panel.tab = tab;
        if tab == DocumentsTab::Files && !self.documents_panel.folder_loaded {
            self.documents_panel.folder = (self.target.list_folder)(None, cx);
            self.documents_panel.folder_loaded = true;
            cx.notify();
        } else if changed {
            cx.notify();
        }
    }

    fn browse_folder(&mut self, path: Option<&str>, cx: &mut Context<Self>) {
        self.documents_panel.folder = (self.target.list_folder)(path, cx);
        self.documents_panel.folder_loaded = true;
        cx.notify();
    }

    /// Renders the top-right anchored Files popover when open (transparent click-catcher outside,
    /// no dark backdrop).
    pub(super) fn render_documents_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        let rtl = Catalog::global(cx).is_rtl();
        let tab = self.documents_panel.tab;
        let recent = &self.documents_panel.recent;
        let top_offset = if self.config().unified_titlebar {
            size::UNIFIED_TITLEBAR + 4.0
        } else {
            size::HEADER + 4.0
        };

        let account = self.frame_state(cx).account;
        let header = self.render_documents_header(tab, recent.len(), account.is_some(), rtl, cx);
        let body = match (tab, account.as_ref()) {
            (DocumentsTab::Recent, _) | (DocumentsTab::Drive, None) => {
                self.render_recent_list(recent, rtl, cx)
            }
            (DocumentsTab::Files, _) => {
                self.render_folder_explorer(&self.documents_panel.folder, Source::Computer, rtl, cx)
            }
            (DocumentsTab::Drive, Some(account)) => self.render_drive_tab(account, rtl, cx),
        };
        let footer = self.render_documents_footer(rtl, cx);

        let card = surface(cx)
            .id("documents-panel")
            .debug_selector(|| "documents-panel".to_owned())
            .absolute()
            .top(px(top_offset))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .key_context(dialogs::CONTEXT)
            .track_focus(&self.documents_panel.popover.focus)
            .on_action(cx.listener(|shell, _: &Escape, window, cx| {
                shell.close_documents_panel(window, cx);
            }))
            .on_action(cx.listener(|shell, _: &Cancel, window, cx| {
                shell.close_documents_panel(window, cx);
            }))
            .w(px(POPOVER_WIDTH))
            .max_h(px(POPOVER_MAX_HEIGHT))
            .rounded(px(12.0))
            .shadow_lg()
            .overflow_hidden()
            .flex()
            .flex_col()
            .text_color(palette.foreground.hsla())
            .text_size(px(size::TEXT))
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .px_2()
                    .py_2()
                    .flex()
                    .flex_col()
                    .child(body),
            )
            .child(footer);

        let card = if rtl {
            card.left(px(POPOVER_EDGE_INSET))
        } else {
            card.right(px(POPOVER_EDGE_INSET))
        };

        div()
            .id("documents-backdrop")
            .debug_selector(|| "documents-backdrop".to_owned())
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|shell, _, window, cx| {
                    shell.close_documents_panel(window, cx);
                }),
            )
            .child(card)
            .into_any_element()
    }

    fn render_documents_header(
        &self,
        active: DocumentsTab,
        recent_count: usize,
        has_drive: bool,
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
                .h(px(28.0))
                .px(px(10.0))
                .rounded(ButtonRounded::Size(px(7.0)))
                .text_color(if is_active { active_fg } else { inactive_fg })
                .on_click(cx.listener(move |shell, _, window, cx| {
                    if target_tab == DocumentsTab::Drive {
                        shell.show_drive_tab(window, cx);
                    } else {
                        shell.set_documents_tab(target_tab, cx);
                    }
                }))
                .child(content);
            let btn = if is_active { btn.bg(active_bg) } else { btn };
            tagged(selector, btn)
        };

        let mut recent_label = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(5.0))
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(13.0))
            .child(t(cx, MessageKey::EditorDocumentsRecentTab));
        if recent_count > 0 {
            recent_label = recent_label.child(
                div()
                    .px(px(5.0))
                    .py(px(1.0))
                    .rounded_full()
                    .bg(palette.muted.hsla())
                    .text_size(px(11.0))
                    .text_color(palette.muted_foreground.hsla())
                    .child(recent_count.to_string()),
            );
        }

        let files_label = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(5.0))
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(13.0))
            .child(Icon::Folder.element(
                14.0,
                if active == DocumentsTab::Files {
                    active_fg
                } else {
                    inactive_fg
                },
            ))
            .child(t(cx, MessageKey::EditorHeaderFiles));

        let drive_label = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(5.0))
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(13.0))
            .child(Icon::CloudSaved.element(
                14.0,
                if active == DocumentsTab::Drive {
                    active_fg
                } else {
                    inactive_fg
                },
            ))
            .child(t(cx, MessageKey::EditorHeaderDrive));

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
            "documents-tab-files",
            "documents-tab-files",
            DocumentsTab::Files,
            files_label,
        ));
        if has_drive {
            tabs = tabs.child(tab_button(
                "documents-tab-drive",
                "documents-tab-drive",
                DocumentsTab::Drive,
                drive_label,
            ));
        }

        let mut actions = div().flex().items_center().gap_1();
        actions = if rtl {
            actions.flex_row_reverse()
        } else {
            actions.flex_row()
        };
        if active == DocumentsTab::Recent && recent_count > 0 {
            actions = actions.child(tagged(
                "documents-clear-recent",
                Button::new("documents-clear-recent")
                    .ghost()
                    .small()
                    .h(px(26.0))
                    .px_2()
                    .text_size(px(12.0))
                    .text_color(palette.muted_foreground.hsla())
                    .label(t(cx, MessageKey::EditorDocumentsClearRecent))
                    .on_click(cx.listener(|shell, _, _, cx| {
                        shell.clear_recent_documents(cx);
                    })),
            ));
        }
        actions = actions.child(tagged(
            "documents-close",
            Button::new("documents-close")
                .ghost()
                .p_0()
                .size(px(26.0))
                .rounded(ButtonRounded::Size(px(6.0)))
                .tooltip(t(cx, MessageKey::CommonClose))
                .on_click(cx.listener(|shell, _, window, cx| {
                    shell.close_documents_panel(window, cx);
                }))
                .child(Icon::Close.element(14.0, palette.muted_foreground.hsla())),
        ));

        let bar = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(palette.border.hsla())
            .child(tabs)
            .child(actions);
        if rtl {
            bar.flex_row_reverse()
        } else {
            bar.flex_row()
        }
    }

    fn render_documents_footer(&self, rtl: bool, cx: &mut Context<Self>) -> gpui::Div {
        let palette = ChromeTheme::palette(cx);
        let mut row = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .px_3()
            .py_2()
            .border_t_1()
            .border_color(palette.border.hsla());
        row = if rtl {
            row.flex_row_reverse()
        } else {
            row.flex_row()
        };

        let new_cmd = Command::Host(HostAction::NewDocument);
        if self.available(&new_cmd, cx) {
            let action = RunCommand(new_cmd.clone());
            let tip = label_for(&new_cmd, cx);
            row = row.child(tagged(
                "documents-new",
                Button::new("documents-new")
                    .primary()
                    .small()
                    .h(px(30.0))
                    .px(px(10.0))
                    .tooltip_with_action(tip, &action, Some(CONTEXT))
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.close_documents_panel(window, cx);
                        shell.run(new_cmd.clone(), window, cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(5.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(px(13.0))
                            .child(Icon::Plus.element(14.0, palette.primary_foreground.hsla()))
                            .child(t(cx, MessageKey::EditorDocumentsNewDocument)),
                    ),
            ));
        }

        let open_cmd = Command::Host(HostAction::OpenFile);
        if self.available(&open_cmd, cx) {
            let action = RunCommand(open_cmd.clone());
            let tip = label_for(&open_cmd, cx);
            row = row.child(tagged(
                "documents-open",
                Button::new("documents-open")
                    .ghost()
                    .small()
                    .h(px(30.0))
                    .px(px(10.0))
                    .tooltip_with_action(tip, &action, Some(CONTEXT))
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.close_documents_panel(window, cx);
                        shell.run(open_cmd.clone(), window, cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(5.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(px(13.0))
                            .child(Icon::FolderOpen.element(14.0, palette.muted_foreground.hsla()))
                            .child(t(cx, MessageKey::CommonOpenEllipsis)),
                    ),
            ));
        }

        row
    }

    /// Reusable explorer row shared across the Recent tab and the Files folder explorer (and any
    /// future F-Office Drive source).
    fn render_explorer_row(
        &self,
        spec: ExplorerRowSpec,
        rtl: bool,
        on_click: impl Fn(&mut Self, &ClickEvent, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let palette = ChromeTheme::palette(cx);
        let hover_bg = palette.accent.hsla();
        let current_bg = palette.agent_soft.hsla();
        let current_border = palette.agent_line.hsla();

        let mut title_line = div().flex().items_center().gap(px(6.0)).min_w_0();
        title_line = if rtl {
            title_line.flex_row_reverse()
        } else {
            title_line.flex_row()
        }
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(13.0))
                .text_color(palette.foreground.hsla())
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(spec.title),
        );

        if spec.is_current {
            title_line = title_line.child(
                div()
                    .debug_selector(|| "documents-current-badge".to_owned())
                    .flex_none()
                    .px(px(5.0))
                    .py(px(1.0))
                    .rounded_full()
                    .bg(current_bg)
                    .border_1()
                    .border_color(current_border)
                    .text_size(px(10.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.primary.hsla())
                    .child(t(cx, MessageKey::EditorDocumentsCurrent)),
            );
        }

        let mut text_col = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(1.0))
            .child(title_line);
        if let Some(subtitle) = spec.subtitle
            && !subtitle.is_empty()
        {
            text_col = text_col.child(
                div()
                    .text_size(px(11.5))
                    .text_color(palette.muted_foreground.hsla())
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(subtitle),
            );
        }

        let mut right_col = div().flex().flex_none().items_center().gap(px(6.0));
        right_col = if rtl {
            right_col.flex_row_reverse()
        } else {
            right_col.flex_row()
        };
        if !spec.modified_label.is_empty() {
            right_col = right_col.child(
                div()
                    .text_size(px(11.5))
                    .text_color(palette.muted_foreground.hsla())
                    .whitespace_nowrap()
                    .child(spec.modified_label),
            );
        }
        if let Some(trailing) = spec.trailing {
            right_col = right_col.child(trailing);
        }

        let selector = spec.selector;
        let mut row = div()
            .id(spec.id)
            .debug_selector(move || selector.clone())
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .px(px(8.0))
            .py(px(6.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(if spec.is_current {
                current_border
            } else {
                gpui::transparent_black()
            })
            .cursor_pointer()
            .hover(move |style| style.bg(hover_bg))
            .on_click(cx.listener(on_click));
        if spec.is_current {
            row = row.bg(current_bg);
        }
        let row = if rtl {
            row.flex_row_reverse()
        } else {
            row.flex_row()
        };
        row.child(spec.icon.element(16.0, spec.icon_color))
            .child(text_col)
            .child(right_col)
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
                .gap(px(6.0))
                .child(Icon::Folder.element(24.0, palette.muted_foreground.hsla().opacity(0.65)))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(13.0))
                        .text_color(palette.foreground.hsla())
                        .child(t(cx, MessageKey::EditorDocumentsEmptyTitle)),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_center()
                        .text_color(palette.muted_foreground.hsla())
                        .child(t(cx, MessageKey::EditorDocumentsEmptySubtitle)),
                )
                .into_any_element();
        }

        let remove_tooltip = t(cx, MessageKey::EditorDocumentsRemoveFromRecent);
        let mut list = div()
            .id("documents-recent-list")
            .debug_selector(|| "documents-recent-list".to_owned())
            .max_h(px(300.0))
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap(px(2.0));

        for (index, doc) in recent.iter().enumerate() {
            let open_path = doc.path.clone();
            let remove_path = doc.path.clone();
            let icon_color = if doc.is_current {
                palette.primary.hsla()
            } else {
                palette.muted_foreground.hsla()
            };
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
                        .size(px(22.0))
                        .rounded(ButtonRounded::Size(px(5.0)))
                        .tooltip(remove_tooltip.clone())
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            cx.stop_propagation();
                            shell.remove_recent_document(remove_path.as_ref(), cx);
                        }))
                        .child(Icon::Close.element(12.0, palette.muted_foreground.hsla())),
                )
                .into_any_element();

            list = list.child(self.render_explorer_row(
                ExplorerRowSpec {
                    id: ("recent-row", index),
                    selector: format!("documents-recent-row-{index}"),
                    icon: Icon::File,
                    icon_color,
                    title: doc.title.clone(),
                    subtitle: Some(doc.folder.clone()),
                    modified_label: doc.modified_label.clone(),
                    is_current: doc.is_current,
                    trailing: Some(remove_btn),
                },
                rtl,
                move |shell, _, window, cx| {
                    shell.open_recent_document(open_path.as_ref(), window, cx);
                },
                cx,
            ));
        }

        list.into_any_element()
    }

    fn render_folder_explorer(
        &self,
        listing: &FolderListing,
        source: Source,
        rtl: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let breadcrumbs = self.render_folder_breadcrumbs(listing, source, rtl, cx);
        let body = self.render_folder_entries(listing, source, rtl, cx);

        div()
            .id("documents-files-pane")
            .debug_selector(|| "documents-files-pane".to_owned())
            .flex()
            .flex_col()
            .min_h_0()
            .gap(px(4.0))
            .child(breadcrumbs)
            .child(body)
            .into_any_element()
    }

    fn render_folder_breadcrumbs(
        &self,
        listing: &FolderListing,
        source: Source,
        rtl: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let palette = ChromeTheme::palette(cx);
        let parent_path = listing.parent.clone();
        let can_go_up = parent_path.is_some();
        let up_icon = if rtl {
            Icon::ChevronRight
        } else {
            Icon::ChevronLeft
        };
        let sep_icon = if rtl {
            Icon::ChevronLeft
        } else {
            Icon::ChevronRight
        };

        let mut up_btn = Button::new("documents-folder-up")
            .ghost()
            .p_0()
            .size(px(24.0))
            .rounded(ButtonRounded::Size(px(5.0)))
            .disabled(!can_go_up)
            .child(up_icon.element(
                14.0,
                if can_go_up {
                    palette.foreground.hsla()
                } else {
                    palette.muted_foreground.hsla().opacity(0.45)
                },
            ));
        if let Some(parent) = parent_path {
            up_btn = up_btn.on_click(cx.listener(move |shell, _, window, cx| {
                shell.browse_in(source, parent.as_ref(), window, cx);
            }));
        }

        let total = listing.crumbs.len();
        let start = total.saturating_sub(MAX_VISIBLE_CRUMBS);
        let visible_crumbs: &[FolderCrumb] = listing.crumbs.get(start..).unwrap_or(&[]);

        let mut trail = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(2.0))
            .overflow_hidden();
        trail = if rtl {
            trail.flex_row_reverse()
        } else {
            trail.flex_row()
        };

        if start > 0 {
            trail = trail
                .child(
                    div()
                        .flex_none()
                        .px(px(3.0))
                        .text_size(px(12.0))
                        .text_color(palette.muted_foreground.hsla())
                        .child("…"),
                )
                .child(sep_icon.element(11.0, palette.muted_foreground.hsla().opacity(0.7)));
        }

        for (offset, crumb) in visible_crumbs.iter().enumerate() {
            let crumb_idx = start + offset;
            let is_last = offset + 1 == visible_crumbs.len();
            if offset > 0 {
                trail = trail
                    .child(sep_icon.element(11.0, palette.muted_foreground.hsla().opacity(0.7)));
            }
            if is_last {
                trail = trail.child(
                    div()
                        .debug_selector(move || format!("documents-crumb-{crumb_idx}"))
                        .min_w_0()
                        .px(px(4.0))
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.foreground.hsla())
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(crumb.label.clone()),
                );
            } else {
                let target_path = crumb.path.clone();
                let hover_bg = palette.accent.hsla();
                trail = trail.child(
                    div()
                        .id(("documents-crumb", crumb_idx))
                        .debug_selector(move || format!("documents-crumb-{crumb_idx}"))
                        .flex_none()
                        .px(px(5.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .text_size(px(12.0))
                        .text_color(palette.muted_foreground.hsla())
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover_bg))
                        .on_click(cx.listener(move |shell, _, window, cx| {
                            shell.browse_in(source, target_path.as_ref(), window, cx);
                        }))
                        .child(crumb.label.clone()),
                );
            }
        }

        let bar = div()
            .id("documents-breadcrumbs")
            .debug_selector(|| "documents-breadcrumbs".to_owned())
            .flex()
            .items_center()
            .gap(px(4.0))
            .px_1()
            .pb(px(6.0))
            .border_b_1()
            .border_color(palette.border.hsla())
            .child(tagged("documents-folder-up", up_btn))
            .child(trail);
        if rtl {
            bar.flex_row_reverse()
        } else {
            bar.flex_row()
        }
    }

    fn render_folder_entries(
        &self,
        listing: &FolderListing,
        source: Source,
        rtl: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        if let Some(error) = &listing.error {
            return div()
                .id("documents-files-error")
                .debug_selector(|| "documents-files-error".to_owned())
                .py_6()
                .px_4()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(4.0))
                .child(Icon::Folder.element(22.0, palette.destructive.hsla().opacity(0.8)))
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_center()
                        .text_color(palette.muted_foreground.hsla())
                        .child(error.clone()),
                )
                .into_any_element();
        }

        if listing.entries.is_empty() {
            return div()
                .id("documents-files-empty")
                .debug_selector(|| "documents-files-empty".to_owned())
                .py_8()
                .px_4()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.0))
                .child(Icon::Folder.element(24.0, palette.muted_foreground.hsla().opacity(0.65)))
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(palette.muted_foreground.hsla())
                        .child(t(cx, MessageKey::EditorDocumentsFolderEmpty)),
                )
                .into_any_element();
        }

        let mut list = div()
            .id("documents-files-list")
            .debug_selector(|| "documents-files-list".to_owned())
            .max_h(px(268.0))
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap(px(2.0));

        let mut folder_idx = 0usize;
        let mut file_idx = 0usize;
        for (index, entry) in listing.entries.iter().enumerate() {
            let kind_idx = match entry.kind {
                FolderEntryKind::Folder => {
                    let i = folder_idx;
                    folder_idx += 1;
                    i
                }
                FolderEntryKind::Document => {
                    let i = file_idx;
                    file_idx += 1;
                    i
                }
            };
            list =
                list.child(self.render_folder_entry_row((index, kind_idx), entry, source, rtl, cx));
        }

        list.into_any_element()
    }

    fn render_folder_entry_row(
        &self,
        (index, kind_idx): (usize, usize),
        entry: &FolderEntry,
        source: Source,
        rtl: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let palette = ChromeTheme::palette(cx);
        let path = entry.path.clone();
        match entry.kind {
            FolderEntryKind::Folder => {
                let drill_icon = if rtl {
                    Icon::ChevronLeft
                } else {
                    Icon::ChevronRight
                };
                let chevron = drill_icon
                    .element(14.0, palette.muted_foreground.hsla().opacity(0.75))
                    .into_any_element();
                self.render_explorer_row(
                    ExplorerRowSpec {
                        id: ("folder-entry-row", index),
                        selector: format!("documents-folder-row-{kind_idx}"),
                        icon: Icon::Folder,
                        icon_color: palette.muted_foreground.hsla(),
                        title: entry.name.clone(),
                        subtitle: None,
                        modified_label: SharedString::default(),
                        is_current: false,
                        trailing: Some(chevron),
                    },
                    rtl,
                    move |shell, _, window, cx| {
                        shell.browse_in(source, path.as_ref(), window, cx);
                    },
                    cx,
                )
            }
            FolderEntryKind::Document => {
                let icon_color = if entry.is_current {
                    palette.primary.hsla()
                } else {
                    palette.muted_foreground.hsla()
                };
                self.render_explorer_row(
                    ExplorerRowSpec {
                        id: ("folder-entry-row", index),
                        selector: format!("documents-file-row-{kind_idx}"),
                        icon: Icon::File,
                        icon_color,
                        title: entry.name.clone(),
                        subtitle: None,
                        modified_label: entry.modified_label.clone(),
                        is_current: entry.is_current,
                        trailing: None,
                    },
                    rtl,
                    move |shell, _, window, cx| {
                        shell.open_in(source, path.as_ref(), window, cx);
                    },
                    cx,
                )
            }
        }
    }

    /// The Drive tab: a prompt to sign in while nobody is signed in; else the search field, the
    /// refresh button and the shown Drive folder, whose items the search filters by name.
    fn render_drive_tab(
        &self,
        account: &AccountState,
        rtl: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        if !matches!(account.status, AccountStatus::SignedIn(_)) {
            let busy = matches!(account.status, AccountStatus::SigningIn { .. });
            return div()
                .id("documents-drive-signed-out")
                .debug_selector(|| "documents-drive-signed-out".to_owned())
                .py_8()
                .px_4()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .child(
                    Icon::CloudSaved.element(24.0, palette.muted_foreground.hsla().opacity(0.65)),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_center()
                        .text_color(palette.muted_foreground.hsla())
                        .child(t(cx, MessageKey::EditorDocumentsDriveSignIn)),
                )
                .child(tagged(
                    "documents-drive-sign-in",
                    Button::new("documents-drive-sign-in")
                        .primary()
                        .small()
                        .h(px(28.0))
                        .px(px(10.0))
                        .disabled(busy)
                        .label(t(cx, MessageKey::EditorAccountSignIn))
                        .on_click(cx.listener(|shell, _, window, cx| {
                            (shell.target.account_action)(AccountAction::SignIn, window, cx);
                        })),
                ))
                .into_any_element();
        }
        let query = self
            .documents_panel
            .drive_search
            .as_ref()
            .map(|search| search.input.read(cx).value().trim().to_lowercase())
            .unwrap_or_default();
        let mut listing = account.drive.listing.clone();
        if !query.is_empty() {
            listing
                .entries
                .retain(|entry| entry.name.to_lowercase().contains(&query));
        }
        let mut tools = div().flex().items_center().gap(px(4.0)).px_1().pb(px(4.0));
        tools = if rtl {
            tools.flex_row_reverse()
        } else {
            tools.flex_row()
        };
        if let Some(search) = &self.documents_panel.drive_search {
            tools = tools.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .debug_selector(|| "documents-drive-search".to_owned())
                    .child(Input::new(&search.input).small()),
            );
        }
        let refresh = Button::new("documents-drive-refresh")
            .ghost()
            .p_0()
            .size(px(26.0))
            .rounded(ButtonRounded::Size(px(6.0)))
            .tooltip(t(cx, MessageKey::EditorDocumentsDriveRefresh))
            .disabled(account.drive.loading)
            .on_click(cx.listener(|shell, _, window, cx| {
                (shell.target.account_action)(AccountAction::RefreshDrive, window, cx);
            }))
            .child(Icon::CloudSaving.element(14.0, palette.muted_foreground.hsla()));
        tools = tools.child(tagged("documents-drive-refresh", refresh));
        let mut pane = div()
            .id("documents-drive-pane")
            .debug_selector(|| "documents-drive-pane".to_owned())
            .flex()
            .flex_col()
            .min_h_0()
            .gap(px(4.0))
            .child(tools);
        if account.drive.loading {
            pane = pane.child(
                div()
                    .debug_selector(|| "documents-drive-loading".to_owned())
                    .px_2()
                    .text_size(px(11.5))
                    .text_color(palette.muted_foreground.hsla())
                    .child(t(cx, MessageKey::EditorDocumentsDriveLoading)),
            );
        }
        pane.child(self.render_folder_explorer(&listing, Source::Drive, rtl, cx))
            .into_any_element()
    }
}

/// Whether someone is signed in to the account of `account`.
fn signed_in(account: Option<&AccountState>) -> bool {
    account.is_some_and(|account| matches!(account.status, AccountStatus::SignedIn(_)))
}
