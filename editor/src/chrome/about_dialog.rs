//! Desktop About, Updates & What's New dialog and cross-target state snapshots.
//!
//! Strictly desktop-only in the rendered UI (`ChromeConfig::in_app_about_and_updates` is `false`
//! on web / embedded builds, so neither the dialog nor the quiet header pill ever renders on
//! WebAssembly). Cross-target types live here so `EditorShell` (`editor/src/chrome/`) and
//! `DesktopHost` (`editor/src/host/desktop/`) share one canonical representation with zero
//! public crate API changes and zero new WASM dependencies.

use gpui::{
    AnyElement, App, ClipboardItem, Context, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, SharedString, Styled as _, Window, div, img, px,
};
use gpui_base::actions::Cancel;
use gpui_component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonRounded, ButtonVariants as _},
    input::Escape,
    scroll::ScrollableElement as _,
};

use super::dialogs;
use super::header::mark_image;
use super::icons::Icon;
use super::{EditorShell, PopoverFocus, surface, tagged};
use crate::i18n::{MessageKey, t};
use crate::theme::{ChromeTheme, Token, size};

/// Custom desktop menu item id for `Check for updates…`.
pub const CHECK_FOR_UPDATES_ITEM_ID: &str = "checkForUpdates";

/// Custom desktop menu item id for `What's New`.
pub const WHATS_NEW_ITEM_ID: &str = "whatsNew";

/// Dialog width in logical pixels.
const DIALOG_WIDTH: f32 = 540.0;

/// Maximum dialog height in logical pixels.
const DIALOG_MAX_HEIGHT: f32 = 640.0;

/// Minimum outer inset around the dialog inside the window viewport.
const DIALOG_EDGE_INSET: f32 = 24.0;

/// Minimum usable dialog width when clamped to narrow viewports.
const DIALOG_MIN_WIDTH: f32 = 320.0;

/// Minimum usable dialog max-height when clamped to short viewports.
const DIALOG_MIN_HEIGHT: f32 = 260.0;

/// User-facing product tagline shown in the About dialog footer.
pub const ABOUT_TAGLINE: &str = "A drop-in replacement for Microsoft Word.";

#[must_use]
fn dialog_width_for(viewport_width: f32) -> f32 {
    let available = (viewport_width - 2.0 * DIALOG_EDGE_INSET).max(0.0);
    if available <= 0.0 {
        DIALOG_WIDTH
    } else {
        available
            .min(DIALOG_WIDTH)
            .max(DIALOG_MIN_WIDTH.min(available))
    }
}

#[must_use]
fn dialog_max_height_for(viewport_height: f32) -> f32 {
    let available = (viewport_height - 2.0 * DIALOG_EDGE_INSET).max(0.0);
    if available <= 0.0 {
        DIALOG_MAX_HEIGHT
    } else {
        available
            .min(DIALOG_MAX_HEIGHT)
            .max(DIALOG_MIN_HEIGHT.min(available))
    }
}

/// User preference for background desktop updates, persisted in `config.json`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(
    not(target_family = "wasm"),
    derive(serde::Serialize, serde::Deserialize)
)]
#[cfg_attr(not(target_family = "wasm"), serde(rename_all = "snake_case"))]
pub enum UpdateMode {
    /// Silently download, verify, and stage updates in the background; apply on quit or restart.
    #[default]
    Automatic,
    /// Check for updates in the background and show availability + notes without downloading.
    NotifyOnly,
    /// Skip background checks; manual Check for updates still works on demand.
    Off,
}

impl UpdateMode {
    /// Short segmented-control label for this mode.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Automatic => "Automatic",
            Self::NotifyOnly => "Notify only",
            Self::Off => "Off",
        }
    }

    /// Concise caption explaining what this mode does.
    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::Automatic => {
                "Downloads verified updates in the background and installs when you quit or restart."
            }
            Self::NotifyOnly => {
                "Checks in the background and notifies you before downloading anything."
            }
            Self::Off => "No background checks. You can still check manually anytime.",
        }
    }
}

/// Quiet desktop header pill variant derived from [`UpdateStatus`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdatePillKind {
    /// A newer update is available in Notify-only / manual mode.
    Available,
    /// A verified update is staged (`.new.noindex`) and ready to apply on Restart or Quit.
    ReadyToRestart,
}

impl UpdatePillKind {
    /// Short calm label rendered in the top-right desktop header pill.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Available => "Update available",
            Self::ReadyToRestart => "Restart to update",
        }
    }
}

/// Live desktop update state displayed in the About & Updates dialog and quiet header pill.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum UpdateStatus {
    /// Idle (no check completed yet).
    #[default]
    Idle,
    /// Checking the signed release manifest.
    Checking,
    /// Running the latest verified release on this channel.
    UpToDate,
    /// A newer signed release is available and awaiting user confirmation to download.
    Available {
        version: SharedString,
        notes: SharedString,
    },
    /// Downloading, verifying Ed25519 + SHA-256, and staging `.new.noindex`.
    Downloading { version: SharedString },
    /// Verified update is staged (`.new.noindex`) and ready to apply on Restart or Quit.
    ReadyToRestart {
        version: SharedString,
        notes: SharedString,
    },
    /// Linux package-manager install (`apt`/`dnf`): show copyable upgrade command.
    ManagedByPackageManager {
        manager: SharedString,
        upgrade_command: SharedString,
        latest_version: Option<SharedString>,
    },
    /// Last check, download, or staging attempt failed.
    Error { message: SharedString },
}

impl UpdateStatus {
    /// Returns the quiet header pill variant for this status, or `None` when no pill should show.
    #[must_use]
    pub const fn pill_kind(&self) -> Option<UpdatePillKind> {
        match self {
            Self::ReadyToRestart { .. } => Some(UpdatePillKind::ReadyToRestart),
            Self::Available { .. }
            | Self::ManagedByPackageManager {
                latest_version: Some(_),
                ..
            } => Some(UpdatePillKind::Available),
            Self::Idle
            | Self::Checking
            | Self::UpToDate
            | Self::Downloading { .. }
            | Self::ManagedByPackageManager {
                latest_version: None,
                ..
            }
            | Self::Error { .. } => None,
        }
    }
}

/// Active tab/view inside the About & Updates dialog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AboutDialogView {
    /// App identity, live update status + action, 3-way UpdateMode selector, and release notes.
    #[default]
    About,
    /// Focused What's New / multi-version release notes view.
    WhatsNew,
}

/// One bordered highlight card inside a release's What's New section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseHighlight {
    pub title: SharedString,
    pub detail: SharedString,
}

/// Parsed release notes for one version (`## <version>`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseSection {
    pub version: SharedString,
    pub date: Option<SharedString>,
    pub highlights: Vec<ReleaseHighlight>,
    pub also_fixed: Vec<SharedString>,
}

/// Linux duplicate/shadowed install notice surfaced in the About & Updates dialog when a
/// user-local binary (such as `~/.local/bin/f-office-desktop`) shadows the channel's system
/// package-manager binary (such as `/usr/libexec/f-office-desktop`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShadowedInstallNotice {
    pub running_executable: SharedString,
    pub system_executable: SharedString,
}

/// Complete read-only snapshot rendered by the About & Updates dialog.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AboutUpdatesSnapshot {
    pub app_name: SharedString,
    pub current_version: SharedString,
    pub is_preview: bool,
    pub mode: UpdateMode,
    pub status: UpdateStatus,
    /// Release sections to display (incoming update notes when Available/ReadyToRestart,
    /// otherwise current or multi-version skipped release notes).
    pub releases: Vec<ReleaseSection>,
    /// Optional banner summary when opened after an upgrade (e.g. `"Updated from v0.12.0 to v0.13.0"`).
    pub upgrade_summary: Option<SharedString>,
    /// Optional Linux shadowed/duplicate install notice when a standalone binary shadows the
    /// installed system package binary.
    pub shadowed_install: Option<ShadowedInstallNotice>,
}

/// Local UI state of the desktop About & Updates dialog owned by [`EditorShell`].
pub(super) struct AboutDialogState {
    popover: PopoverFocus,
    view: AboutDialogView,
    copied_command: bool,
}

impl AboutDialogState {
    pub(super) fn new(cx: &mut Context<EditorShell>) -> Self {
        Self {
            popover: PopoverFocus::new(cx),
            view: AboutDialogView::About,
            copied_command: false,
        }
    }

    pub(super) const fn popover(&self) -> &PopoverFocus {
        &self.popover
    }

    pub(super) const fn view(&self) -> AboutDialogView {
        self.view
    }
}

fn status_accent_color(status: &UpdateStatus, cx: &App) -> Hsla {
    let palette = ChromeTheme::palette(cx);
    let dark = ChromeTheme::global(cx).dark;
    match status {
        UpdateStatus::ReadyToRestart { .. } | UpdateStatus::UpToDate => {
            if dark {
                Token::solid(0x4ade80).hsla()
            } else {
                Token::solid(0x16a34a).hsla()
            }
        }
        UpdateStatus::Available { .. }
        | UpdateStatus::Checking
        | UpdateStatus::Downloading { .. } => palette.primary.hsla(),
        UpdateStatus::Error { .. } => palette.destructive.hsla(),
        UpdateStatus::Idle | UpdateStatus::ManagedByPackageManager { .. } => {
            palette.muted_foreground.hsla()
        }
    }
}

fn preview_badge_colors(cx: &App) -> (Hsla, Hsla) {
    if ChromeTheme::global(cx).dark {
        (
            Token::solid(0xf59e0b).hsla().opacity(0.20),
            Token::solid(0xfbbf24).hsla(),
        )
    } else {
        (
            Token::solid(0xf59e0b).hsla().opacity(0.16),
            Token::solid(0xb45309).hsla(),
        )
    }
}

fn status_headline(status: &UpdateStatus) -> SharedString {
    match status {
        UpdateStatus::Idle => "Updates enabled".into(),
        UpdateStatus::Checking => "Checking for updates…".into(),
        UpdateStatus::UpToDate => "F-Office is up to date.".into(),
        UpdateStatus::Available { version, .. } => {
            format!("Version {version} is available.").into()
        }
        UpdateStatus::Downloading { version } => {
            format!("Downloading and verifying version {version}…").into()
        }
        UpdateStatus::ReadyToRestart { version, .. } => {
            format!("Version {version} is ready to install.").into()
        }
        UpdateStatus::ManagedByPackageManager {
            manager,
            latest_version,
            ..
        } => match latest_version {
            Some(ver) => format!("Version {ver} available via {manager}.").into(),
            None => format!("Updates are managed by {manager}.").into(),
        },
        UpdateStatus::Error { .. } => "Update check failed.".into(),
    }
}

impl EditorShell {
    /// Whether the desktop About & Updates dialog is currently open.
    #[must_use]
    pub fn about_dialog_open(&self) -> bool {
        self.about_dialog.popover.is_open()
    }

    /// The active tab/view of the desktop About & Updates dialog.
    #[must_use]
    pub fn about_dialog_view(&self) -> AboutDialogView {
        self.about_dialog.view()
    }

    /// Opens the desktop About & Updates dialog on `view` (no-op when disabled, e.g. on web).
    pub fn open_about_dialog(
        &mut self,
        view: AboutDialogView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.config().in_app_about_and_updates {
            return;
        }
        self.menu_bar.close();
        self.close_toolbar_popups(cx);
        if self.documents_panel.popover().is_open() {
            self.close_documents_panel(window, cx);
        }
        if self.connect_agent_popover.popover().is_open() {
            self.close_connect_agent_popover(window, cx);
        }
        self.about_dialog.popover.open = true;
        self.about_dialog.view = view;
        self.about_dialog.copied_command = false;
        self.about_dialog.popover.focus.focus(window, cx);
        if view == AboutDialogView::WhatsNew {
            (self.target.mark_whats_new_presented)(cx);
        }
        cx.notify();
    }

    /// Closes the desktop About & Updates dialog and restores focus to the document.
    pub fn close_about_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.about_dialog.popover.open {
            return;
        }
        self.about_dialog.popover.open = false;
        self.about_dialog.copied_command = false;
        (self.target.mark_whats_new_presented)(cx);
        self.focus_document(window, cx);
        cx.notify();
    }

    fn set_about_dialog_view(&mut self, view: AboutDialogView, cx: &mut Context<Self>) {
        self.about_dialog.view = view;
        if view == AboutDialogView::WhatsNew {
            (self.target.mark_whats_new_presented)(cx);
        }
        cx.notify();
    }

    fn copy_upgrade_command(&mut self, command: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(command));
        self.about_dialog.copied_command = true;
        cx.notify();
    }

    /// Renders the centered desktop About & Updates / What's New modal dialog.
    pub(super) fn render_about_dialog(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        let snapshot = (self.target.about_updates_snapshot)(cx);
        let view = self.about_dialog.view;
        let viewport = window.viewport_size();
        let dialog_width = dialog_width_for(f32::from(viewport.width));
        let dialog_max_height = dialog_max_height_for(f32::from(viewport.height));

        let header = self.render_about_header(&snapshot, cx);
        let tabs = self.render_about_tabs(view, cx);

        let mut content = div()
            .id("about-dialog-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .pr(px(2.0))
            .flex()
            .flex_col()
            .gap(px(12.0));

        match view {
            AboutDialogView::About => {
                if let Some(shadowed) = &snapshot.shadowed_install {
                    content = content.child(self.render_shadowed_install_notice(shadowed, cx));
                }
                content = content
                    .child(self.render_updates_card(&snapshot, cx))
                    .child(self.render_release_notes_section(&snapshot, false, cx));
            }
            AboutDialogView::WhatsNew => {
                content = content.child(self.render_release_notes_section(&snapshot, true, cx));
            }
        }

        let footer = div()
            .flex()
            .flex_none()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .pt(px(10.0))
            .border_t_1()
            .border_color(palette.border.hsla())
            .child(
                div()
                    .debug_selector(|| "about-app-tagline".to_owned())
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.0))
                    .text_color(palette.muted_foreground.hsla())
                    .child(ABOUT_TAGLINE),
            )
            .child(
                div().flex_none().child(tagged(
                    "about-dialog-close",
                    Button::new("about-dialog-close")
                        .outline()
                        .small()
                        .label(t(cx, MessageKey::CommonClose))
                        .on_click(cx.listener(|shell, _, window, cx| {
                            shell.close_about_dialog(window, cx);
                        })),
                )),
            );

        let card = surface(cx)
            .id("about-updates-dialog")
            .debug_selector(|| "about-updates-dialog".to_owned())
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .key_context(dialogs::CONTEXT)
            .track_focus(&self.about_dialog.popover.focus)
            .on_action(cx.listener(|shell, _: &Escape, window, cx| {
                shell.close_about_dialog(window, cx);
            }))
            .on_action(cx.listener(|shell, _: &Cancel, window, cx| {
                shell.close_about_dialog(window, cx);
            }))
            .w(px(dialog_width))
            .max_h(px(dialog_max_height))
            .p_5()
            .rounded(px(12.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .text_color(palette.foreground.hsla())
            .text_size(px(size::TEXT))
            .child(header)
            .child(tabs)
            .child(content)
            .child(footer);

        div()
            .id("about-dialog-backdrop")
            .debug_selector(|| "about-dialog-backdrop".to_owned())
            .absolute()
            .inset_0()
            .p(px(DIALOG_EDGE_INSET))
            .occlude()
            .bg(gpui::black().opacity(0.32))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|shell, _, window, cx| {
                    shell.close_about_dialog(window, cx);
                }),
            )
            .flex()
            .items_center()
            .justify_center()
            .child(card)
            .into_any_element()
    }

    fn render_shadowed_install_notice(
        &self,
        notice: &ShadowedInstallNotice,
        cx: &App,
    ) -> gpui::Div {
        let (bg, fg) = preview_badge_colors(cx);
        let detail = format!(
            "Running {} while the system package is installed at {}. Remove the extra copy to avoid stale versions.",
            notice.running_executable, notice.system_executable
        );
        div()
            .debug_selector(|| "about-shadowed-install-notice".to_owned())
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(4.0))
            .px_3()
            .py(px(10.0))
            .rounded(px(10.0))
            .bg(bg)
            .border_1()
            .border_color(fg.opacity(0.35))
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(fg)
                    .child("Duplicate install detected"),
            )
            .child(
                div()
                    .min_w_0()
                    .text_size(px(12.0))
                    .text_color(ChromeTheme::palette(cx).foreground.hsla())
                    .child(detail),
            )
    }

    fn render_about_header(
        &self,
        snapshot: &AboutUpdatesSnapshot,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let palette = ChromeTheme::palette(cx);
        let mut title_row = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .debug_selector(|| "about-app-name".to_owned())
                    .text_size(px(18.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(snapshot.app_name.clone()),
            );

        if snapshot.is_preview {
            let (bg, fg) = preview_badge_colors(cx);
            title_row = title_row.child(
                div()
                    .debug_selector(|| "about-channel-badge".to_owned())
                    .flex_none()
                    .px(px(7.0))
                    .py(px(2.0))
                    .rounded_full()
                    .bg(bg)
                    .text_color(fg)
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Preview"),
            );
        }

        let identity = div()
            .flex()
            .flex_1()
            .min_w_0()
            .flex_row()
            .items_center()
            .gap(px(12.0))
            .child(
                div()
                    .size(px(40.0))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .rounded(px(10.0))
                    .bg(palette.muted.hsla())
                    .border_1()
                    .border_color(palette.border.hsla())
                    .child(img(mark_image()).size(px(26.0))),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .flex_col()
                    .gap(px(2.0))
                    .child(title_row)
                    .child(
                        div()
                            .debug_selector(|| "about-app-version".to_owned())
                            .min_w_0()
                            .text_size(px(12.5))
                            .text_color(palette.muted_foreground.hsla())
                            .child(format!("Version {}", snapshot.current_version)),
                    ),
            );

        let close_btn = div().flex_none().child(tagged(
            "about-close-x",
            Button::new("about-close-x")
                .ghost()
                .p_0()
                .size(px(28.0))
                .rounded(ButtonRounded::Size(px(6.0)))
                .tooltip(t(cx, MessageKey::CommonClose))
                .on_click(cx.listener(|shell, _, window, cx| {
                    shell.close_about_dialog(window, cx);
                }))
                .child(Icon::Close.element(14.0, palette.muted_foreground.hsla())),
        ));

        div()
            .flex()
            .flex_none()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(identity)
            .child(close_btn)
    }

    fn render_about_tabs(&self, active: AboutDialogView, cx: &mut Context<Self>) -> gpui::Div {
        let palette = ChromeTheme::palette(cx);
        let tab = |id: &'static str,
                   label: &'static str,
                   view: AboutDialogView,
                   cx: &mut Context<Self>| {
            let selected = active == view;
            let mut btn = Button::new(id)
                .ghost()
                .small()
                .h(px(28.0))
                .px(px(12.0))
                .rounded(ButtonRounded::Size(px(6.0)))
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.set_about_dialog_view(view, cx);
                }))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(if selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if selected {
                            palette.foreground.hsla()
                        } else {
                            palette.muted_foreground.hsla()
                        })
                        .child(label),
                );
            if selected {
                btn = btn
                    .bg(palette.background.hsla())
                    .border_1()
                    .border_color(palette.border.hsla());
            }
            tagged(id, btn)
        };

        div()
            .flex()
            .flex_none()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .p(px(3.0))
            .rounded(px(8.0))
            .bg(palette.muted.hsla())
            .child(tab(
                "about-tab-about",
                "About & Updates",
                AboutDialogView::About,
                cx,
            ))
            .child(tab(
                "about-tab-whats-new",
                "What's New",
                AboutDialogView::WhatsNew,
                cx,
            ))
    }

    fn render_updates_card(
        &self,
        snapshot: &AboutUpdatesSnapshot,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let palette = ChromeTheme::palette(cx);
        let dot_color = status_accent_color(&snapshot.status, cx);
        let headline = status_headline(&snapshot.status);

        let status_left = div()
            .flex()
            .flex_1()
            .min_w_0()
            .flex_row()
            .items_start()
            .gap(px(8.0))
            .child(
                div()
                    .mt(px(5.0))
                    .size(px(8.0))
                    .flex_none()
                    .rounded_full()
                    .bg(dot_color),
            )
            .child(
                div()
                    .debug_selector(|| "about-update-status".to_owned())
                    .flex_1()
                    .min_w_0()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::MEDIUM)
                    .child(headline),
            );

        let action_el: AnyElement = match &snapshot.status {
            UpdateStatus::Idle | UpdateStatus::UpToDate | UpdateStatus::Error { .. } => tagged(
                "about-action-check",
                Button::new("about-action-check")
                    .outline()
                    .small()
                    .label("Check for updates")
                    .on_click(cx.listener(|shell, _, window, cx| {
                        (shell.target.check_for_updates)(window, cx);
                        cx.notify();
                    })),
            )
            .into_any_element(),
            UpdateStatus::Checking => tagged(
                "about-action-checking",
                Button::new("about-action-checking")
                    .outline()
                    .small()
                    .disabled(true)
                    .label("Checking…"),
            )
            .into_any_element(),
            UpdateStatus::Downloading { .. } => tagged(
                "about-action-downloading",
                Button::new("about-action-downloading")
                    .outline()
                    .small()
                    .disabled(true)
                    .label("Downloading…"),
            )
            .into_any_element(),
            UpdateStatus::Available { .. } => tagged(
                "about-action-download",
                Button::new("about-action-download")
                    .primary()
                    .small()
                    .label("Download & install")
                    .on_click(cx.listener(|shell, _, window, cx| {
                        (shell.target.download_update)(window, cx);
                        cx.notify();
                    })),
            )
            .into_any_element(),
            UpdateStatus::ReadyToRestart { .. } => tagged(
                "about-action-restart",
                Button::new("about-action-restart")
                    .primary()
                    .small()
                    .label("Restart to update")
                    .on_click(cx.listener(|shell, _, window, cx| {
                        (shell.target.restart_to_update)(window, cx);
                    })),
            )
            .into_any_element(),
            UpdateStatus::ManagedByPackageManager {
                upgrade_command, ..
            } => {
                let cmd = upgrade_command.to_string();
                let copied = self.about_dialog.copied_command;
                tagged(
                    "about-action-copy-cmd",
                    Button::new("about-action-copy-cmd")
                        .outline()
                        .small()
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            shell.copy_upgrade_command(cmd.clone(), cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(5.0))
                                .child(
                                    if copied { Icon::Check } else { Icon::Copy }
                                        .element(13.0, palette.foreground.hsla()),
                                )
                                .child(if copied {
                                    "Copied"
                                } else {
                                    "Copy upgrade command"
                                }),
                        ),
                )
                .into_any_element()
            }
        };

        let mut card = div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(10.0))
            .p_3()
            .rounded(px(10.0))
            .bg(palette.muted.hsla().opacity(0.45))
            .border_1()
            .border_color(palette.border.hsla())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .justify_between()
                    .gap(px(10.0))
                    .child(status_left)
                    .child(div().flex_none().child(action_el)),
            );

        if let UpdateStatus::Error { message } = &snapshot.status {
            card = card.child(
                div()
                    .debug_selector(|| "about-update-error".to_owned())
                    .min_w_0()
                    .text_size(px(12.0))
                    .text_color(palette.destructive.hsla())
                    .child(message.clone()),
            );
        }

        if let UpdateStatus::ManagedByPackageManager {
            upgrade_command, ..
        } = &snapshot.status
        {
            let mono = cx.theme().mono_font_family.clone();
            card = card.child(
                div()
                    .debug_selector(|| "about-managed-command".to_owned())
                    .min_w_0()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(palette.background.hsla())
                    .border_1()
                    .border_color(palette.border.hsla())
                    .font_family(mono)
                    .text_size(px(12.0))
                    .child(upgrade_command.clone()),
            );
        }

        // 3-way segmented control: Automatic | Notify only | Off.
        card = card
            .child(self.render_update_mode_segmented(snapshot.mode, cx))
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(palette.muted_foreground.hsla())
                    .child(snapshot.mode.description()),
            );

        card
    }

    fn render_update_mode_segmented(
        &self,
        current: UpdateMode,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let palette = ChromeTheme::palette(cx);
        let segment = |id: &'static str, mode: UpdateMode, cx: &mut Context<Self>| {
            let selected = current == mode;
            let mut btn = Button::new(id)
                .ghost()
                .small()
                .flex_1()
                .h(px(26.0))
                .px(px(8.0))
                .rounded(ButtonRounded::Size(px(6.0)))
                .on_click(cx.listener(move |shell, _, _, cx| {
                    (shell.target.set_update_mode)(mode, cx);
                    cx.notify();
                }))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(if selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if selected {
                            palette.foreground.hsla()
                        } else {
                            palette.muted_foreground.hsla()
                        })
                        .child(mode.label()),
                );
            if selected {
                btn = btn
                    .bg(palette.background.hsla())
                    .border_1()
                    .border_color(palette.border.hsla());
            }
            div()
                .flex_1()
                .debug_selector(move || id.to_owned())
                .child(btn)
        };

        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.muted_foreground.hsla())
                    .child("Update mode"),
            )
            .child(
                div()
                    .debug_selector(|| "about-update-mode-control".to_owned())
                    .flex_1()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(2.0))
                    .p(px(2.0))
                    .rounded(px(8.0))
                    .bg(palette.muted.hsla())
                    .border_1()
                    .border_color(palette.border.hsla())
                    .child(segment("about-mode-automatic", UpdateMode::Automatic, cx))
                    .child(segment("about-mode-notify", UpdateMode::NotifyOnly, cx))
                    .child(segment("about-mode-off", UpdateMode::Off, cx)),
            )
    }

    fn render_release_notes_section(
        &self,
        snapshot: &AboutUpdatesSnapshot,
        full_view: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let palette = ChromeTheme::palette(cx);
        let section_heading: SharedString = match &snapshot.status {
            UpdateStatus::Available { version, .. }
            | UpdateStatus::ReadyToRestart { version, .. }
            | UpdateStatus::ManagedByPackageManager {
                latest_version: Some(version),
                ..
            } => format!("What's New in {version}").into(),
            _ => "What's New".into(),
        };

        let mut title_row = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(section_heading),
            );

        if let Some(summary) = &snapshot.upgrade_summary {
            title_row = title_row.child(
                div()
                    .debug_selector(|| "about-upgrade-summary".to_owned())
                    .px(px(8.0))
                    .py(px(2.0))
                    .rounded_full()
                    .bg(palette.primary.hsla().opacity(0.14))
                    .text_color(palette.primary.hsla())
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .child(summary.clone()),
            );
        }

        let mut list = div()
            .id("about-release-notes-scroll")
            .debug_selector(|| "about-release-notes".to_owned())
            .flex_1()
            .min_h(px(if full_view { 120.0 } else { 88.0 }))
            .max_h(px(if full_view { 410.0 } else { 240.0 }))
            .overflow_y_scrollbar()
            .pr(px(4.0))
            .flex()
            .flex_col()
            .gap(px(12.0));

        if snapshot.releases.is_empty() {
            list = list.child(
                div()
                    .p_3()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(palette.border.hsla())
                    .text_size(px(12.5))
                    .text_color(palette.muted_foreground.hsla())
                    .child("Release notes are not available for this build."),
            );
        } else {
            for release in &snapshot.releases {
                list = list.child(self.render_release_section(release, cx));
            }
        }

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(title_row)
            .child(list)
    }

    fn render_release_section(&self, release: &ReleaseSection, cx: &App) -> gpui::Div {
        let palette = ChromeTheme::palette(cx);
        let mut version_row = div().flex().flex_row().items_baseline().gap(px(8.0)).child(
            div()
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(format!("v{}", release.version)),
        );
        if let Some(date) = &release.date {
            version_row = version_row.child(
                div()
                    .text_size(px(11.5))
                    .text_color(palette.muted_foreground.hsla())
                    .child(date.clone()),
            );
        }

        let mut block = div().flex().flex_col().gap(px(6.0)).child(version_row);

        for highlight in &release.highlights {
            let mut card = div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .px_3()
                .py_2()
                .rounded(px(8.0))
                .bg(palette.muted.hsla().opacity(0.35))
                .border_1()
                .border_color(palette.border.hsla())
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(highlight.title.clone()),
                );
            if !highlight.detail.is_empty() {
                card = card.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(palette.muted_foreground.hsla())
                        .child(highlight.detail.clone()),
                );
            }
            block = block.child(card);
        }

        if !release.also_fixed.is_empty() {
            let mut fixes = div().flex().flex_col().gap(px(4.0)).pt(px(2.0)).child(
                div()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.muted_foreground.hsla())
                    .child("Also fixed"),
            );
            for item in &release.also_fixed {
                fixes = fixes.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_start()
                        .gap(px(6.0))
                        .pl(px(4.0))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(palette.muted_foreground.hsla())
                                .child("•"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(12.0))
                                .text_color(palette.muted_foreground.hsla())
                                .child(item.clone()),
                        ),
                );
            }
            block = block.child(fixes);
        }

        block
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{
        App, AppContext as _, Context, Entity, FocusHandle, Focusable, InteractiveElement as _,
        IntoElement, Render, SharedString, TestAppContext, Window, div,
    };

    use super::{
        AboutDialogView, AboutUpdatesSnapshot, CHECK_FOR_UPDATES_ITEM_ID, ReleaseHighlight,
        ReleaseSection, UpdateMode, UpdatePillKind, UpdateStatus, WHATS_NEW_ITEM_ID,
    };
    use crate::chrome::command::Command;
    use crate::chrome::command_table::TopMenu;
    use crate::chrome::{
        ChromeConfig, ChromeState, ChromeTarget, CustomItem, EditorShell, test_chrome_state,
    };
    use crate::contract::{
        CommandOutcome, EditRefusal, EditorCommand, HostAction, HostCapabilities,
    };

    struct AboutTestTarget {
        focus: FocusHandle,
        config: ChromeConfig,
        snapshot: AboutUpdatesSnapshot,
        check_calls: usize,
        download_calls: usize,
        restart_calls: usize,
        whats_new_presented_calls: usize,
        host_about_calls: usize,
    }

    impl AboutTestTarget {
        fn new(desktop: bool, cx: &mut Context<Self>) -> Self {
            let mut config = ChromeConfig::full();
            if desktop {
                config.unified_titlebar = true;
                config.in_app_about_and_updates = true;
                config
                    .add_item(CustomItem {
                        id: SharedString::new_static(CHECK_FOR_UPDATES_ITEM_ID),
                        menu: TopMenu::Help,
                        top_group: None,
                        label: SharedString::new_static("Check for updates…"),
                        key: None,
                    })
                    .expect("add check item");
                config
                    .add_item(CustomItem {
                        id: SharedString::new_static(WHATS_NEW_ITEM_ID),
                        menu: TopMenu::Help,
                        top_group: None,
                        label: SharedString::new_static("What's New"),
                        key: None,
                    })
                    .expect("add whats new item");
            }
            Self {
                focus: cx.focus_handle(),
                config,
                snapshot: AboutUpdatesSnapshot {
                    app_name: "F-Office".into(),
                    current_version: "0.13.0".into(),
                    is_preview: false,
                    mode: UpdateMode::Automatic,
                    status: UpdateStatus::UpToDate,
                    releases: vec![ReleaseSection {
                        version: "0.13.0".into(),
                        date: Some("2026-12-22".into()),
                        highlights: vec![ReleaseHighlight {
                            title: "Native desktop installers".into(),
                            detail: "Signed macOS and Linux packages.".into(),
                        }],
                        also_fixed: vec!["Blank document numbering.".into()],
                    }],
                    upgrade_summary: None,
                    shadowed_install: None,
                },
                check_calls: 0,
                download_calls: 0,
                restart_calls: 0,
                whats_new_presented_calls: 0,
                host_about_calls: 0,
            }
        }
    }

    impl Focusable for AboutTestTarget {
        fn focus_handle(&self, _cx: &App) -> FocusHandle {
            self.focus.clone()
        }
    }

    impl Render for AboutTestTarget {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().track_focus(&self.focus)
        }
    }

    impl ChromeTarget for AboutTestTarget {
        fn chrome_state(&self, _cx: &App) -> ChromeState {
            let mut state = test_chrome_state("Document1", None);
            if self.config.in_app_about_and_updates {
                state.update_pill = self.snapshot.status.pill_kind();
            }
            state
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
            _cx: &mut Context<Self>,
        ) {
            if matches!(action, HostAction::About) {
                self.host_about_calls += 1;
            }
        }

        fn clear_refusal(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

        fn chrome_config(&self) -> &ChromeConfig {
            &self.config
        }

        fn about_updates_snapshot(&self, _cx: &App) -> AboutUpdatesSnapshot {
            self.snapshot.clone()
        }

        fn set_update_mode(&mut self, mode: UpdateMode, cx: &mut Context<Self>) {
            self.snapshot.mode = mode;
            cx.notify();
        }

        fn check_for_updates_now(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
            self.check_calls += 1;
            self.snapshot.status = UpdateStatus::Checking;
            cx.notify();
        }

        fn download_available_update(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
            self.download_calls += 1;
            self.snapshot.status = UpdateStatus::Downloading {
                version: "0.13.1".into(),
            };
            cx.notify();
        }

        fn restart_to_apply_update(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {
            self.restart_calls += 1;
        }

        fn mark_whats_new_presented(&mut self, _cx: &mut Context<Self>) {
            self.whats_new_presented_calls += 1;
        }
    }

    #[gpui::test]
    fn desktop_about_dialog_opens_toggles_modes_renders_notes_and_shows_quiet_pill(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_component::init);
        let target_slot: Rc<RefCell<Option<Entity<AboutTestTarget>>>> = Rc::default();
        let slot_init = target_slot.clone();
        let (shell, vcx) = cx.add_window_view(|window, cx| {
            let target = cx.new(|cx| AboutTestTarget::new(true, cx));
            *slot_init.borrow_mut() = Some(target.clone());
            EditorShell::new(target, window, cx)
        });
        vcx.run_until_parked();
        let target = target_slot.borrow().clone().expect("target");

        // 1. UpToDate -> no header pill.
        vcx.refresh().expect("render idle");
        assert!(vcx.debug_bounds("header-update-pill").is_none());
        assert!(!shell.read_with(vcx, |s, _| s.about_dialog_open()));

        // 2. HostAction::About opens About & Updates dialog (About tab) without delegating to host alert.
        shell.update_in(vcx, |shell, window, cx| {
            shell.run(Command::Host(HostAction::About), window, cx);
        });
        vcx.run_until_parked();
        vcx.refresh().expect("render about dialog");
        assert!(shell.read_with(vcx, |s, _| s.about_dialog_open()));
        assert_eq!(
            shell.read_with(vcx, |s, _| s.about_dialog_view()),
            AboutDialogView::About
        );
        assert_eq!(target.read_with(vcx, |t, _| t.host_about_calls), 0);
        assert!(vcx.debug_bounds("about-updates-dialog").is_some());
        assert!(vcx.debug_bounds("about-update-mode-control").is_some());
        assert!(vcx.debug_bounds("about-release-notes").is_some());
        assert!(vcx.debug_bounds("about-action-check").is_some());

        // 3. Switch 3-way UpdateMode via target action and verify live update.
        let notify_bounds = vcx
            .debug_bounds("about-mode-notify")
            .expect("Notify only segment rendered");
        vcx.simulate_click(notify_bounds.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
        assert_eq!(
            target.read_with(vcx, |t, _| t.snapshot.mode),
            UpdateMode::NotifyOnly
        );

        let off_bounds = vcx
            .debug_bounds("about-mode-off")
            .expect("Off segment rendered");
        vcx.simulate_click(off_bounds.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
        assert_eq!(
            target.read_with(vcx, |t, _| t.snapshot.mode),
            UpdateMode::Off
        );

        // 4. Transition to Available -> shows Download & install button + quiet header pill.
        target.update(vcx, |t, cx| {
            t.snapshot.status = UpdateStatus::Available {
                version: "0.13.1".into(),
                notes: "### Added\n- Fast PDF".into(),
            };
            cx.notify();
        });
        vcx.run_until_parked();
        vcx.refresh().expect("render available");
        assert!(vcx.debug_bounds("about-action-download").is_some());
        assert!(vcx.debug_bounds("header-update-pill").is_some());
        assert_eq!(
            target.read_with(vcx, |t, _| t.snapshot.status.pill_kind()),
            Some(UpdatePillKind::Available)
        );

        // Clicking Download & install invokes download callback.
        let dl_bounds = vcx
            .debug_bounds("about-action-download")
            .expect("Download button");
        vcx.simulate_click(dl_bounds.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
        assert_eq!(target.read_with(vcx, |t, _| t.download_calls), 1);

        // 5. Transition to ReadyToRestart -> shows Restart to update button + quiet header pill.
        target.update(vcx, |t, cx| {
            t.snapshot.is_preview = true;
            t.snapshot.app_name = "F-Office Preview".into();
            t.snapshot.status = UpdateStatus::ReadyToRestart {
                version: "0.13.1-preview.4".into(),
                notes: "- Fix".into(),
            };
            cx.notify();
        });
        vcx.run_until_parked();
        vcx.refresh().expect("render ready to restart");
        assert!(vcx.debug_bounds("about-channel-badge").is_some());
        assert!(vcx.debug_bounds("about-action-restart").is_some());
        assert!(vcx.debug_bounds("header-update-pill").is_some());

        let restart_bounds = vcx
            .debug_bounds("about-action-restart")
            .expect("Restart button");
        vcx.simulate_click(restart_bounds.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
        assert_eq!(target.read_with(vcx, |t, _| t.restart_calls), 1);

        // 6. Close dialog cleanly via Close button.
        let close_bounds = vcx
            .debug_bounds("about-dialog-close")
            .expect("Close button");
        vcx.simulate_click(close_bounds.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
        vcx.refresh().expect("render closed");
        assert!(!shell.read_with(vcx, |s, _| s.about_dialog_open()));
        assert!(vcx.debug_bounds("about-updates-dialog").is_none());

        // 7. Clicking quiet header pill re-opens the dialog cleanly.
        let pill_bounds = vcx
            .debug_bounds("header-update-pill")
            .expect("quiet header pill");
        vcx.simulate_click(pill_bounds.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
        vcx.refresh().expect("render reopened");
        assert!(shell.read_with(vcx, |s, _| s.about_dialog_open()));

        // 8. What's New custom menu item opens directly to the What's New tab.
        shell.update_in(vcx, |shell, window, cx| {
            shell.close_about_dialog(window, cx);
            shell.run(
                Command::Custom(SharedString::new_static(WHATS_NEW_ITEM_ID)),
                window,
                cx,
            );
        });
        vcx.run_until_parked();
        vcx.refresh().expect("render whats new tab");
        assert!(shell.read_with(vcx, |s, _| s.about_dialog_open()));
        assert_eq!(
            shell.read_with(vcx, |s, _| s.about_dialog_view()),
            AboutDialogView::WhatsNew
        );
        assert!(target.read_with(vcx, |t, _| t.whats_new_presented_calls) > 0);

        // 9. Check for updates custom menu item opens About tab and invokes check_for_updates_now.
        shell.update_in(vcx, |shell, window, cx| {
            shell.close_about_dialog(window, cx);
            shell.run(
                Command::Custom(SharedString::new_static(CHECK_FOR_UPDATES_ITEM_ID)),
                window,
                cx,
            );
        });
        vcx.run_until_parked();
        assert!(shell.read_with(vcx, |s, _| s.about_dialog_open()));
        assert_eq!(
            shell.read_with(vcx, |s, _| s.about_dialog_view()),
            AboutDialogView::About
        );
        assert_eq!(target.read_with(vcx, |t, _| t.check_calls), 1);
    }

    #[gpui::test]
    fn web_chrome_config_never_renders_desktop_about_dialog_or_update_pill(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_component::init);
        let target_slot: Rc<RefCell<Option<Entity<AboutTestTarget>>>> = Rc::default();
        let slot_init = target_slot.clone();
        let (shell, vcx) = cx.add_window_view(|window, cx| {
            let target = cx.new(|cx| {
                let mut t = AboutTestTarget::new(false, cx);
                t.snapshot.status = UpdateStatus::ReadyToRestart {
                    version: "0.13.1".into(),
                    notes: "- Web must never show this".into(),
                };
                t
            });
            *slot_init.borrow_mut() = Some(target.clone());
            EditorShell::new(target, window, cx)
        });
        vcx.run_until_parked();
        vcx.refresh().expect("render web shell");
        let target = target_slot.borrow().clone().expect("target");

        // Header pill MUST NOT render on web even if status is ReadyToRestart.
        assert!(vcx.debug_bounds("header-update-pill").is_none());

        // HostAction::About forwards to web host instead of opening desktop dialog.
        shell.update_in(vcx, |shell, window, cx| {
            shell.run(Command::Host(HostAction::About), window, cx);
        });
        vcx.run_until_parked();
        assert!(!shell.read_with(vcx, |s, _| s.about_dialog_open()));
        assert_eq!(target.read_with(vcx, |t, _| t.host_about_calls), 1);
    }

    #[gpui::test]
    fn about_dialog_bounds_never_clip_version_tagline_or_actions_on_short_narrow_viewports(
        cx: &mut TestAppContext,
    ) {
        use super::{ShadowedInstallNotice, dialog_max_height_for, dialog_width_for};
        use gpui::{Bounds, Pixels, WindowBounds, WindowOptions, px, size};

        assert_eq!(dialog_width_for(1280.0), 540.0);
        assert_eq!(dialog_max_height_for(900.0), 640.0);
        assert!(dialog_width_for(460.0) <= 460.0 - 48.0);
        assert!(dialog_max_height_for(460.0) <= 460.0 - 48.0);

        let assert_inside_dialog = |vcx: &mut gpui::VisualTestContext, selector: &'static str| {
            let dialog = vcx
                .debug_bounds("about-updates-dialog")
                .expect("about-updates-dialog rendered");
            let b: Bounds<Pixels> = vcx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("expected rendered element `{selector}`"));
            assert!(
                f32::from(b.size.width) > 0.0 && f32::from(b.size.height) > 0.0,
                "`{selector}` collapsed to zero size: {b:?}"
            );
            assert!(
                b.left() >= dialog.left() - px(1.0)
                    && b.right() <= dialog.right() + px(1.0)
                    && b.top() >= dialog.top() - px(1.0)
                    && b.bottom() <= dialog.bottom() + px(1.0),
                "`{selector}` ({b:?}) clipped outside dialog ({dialog:?})"
            );
        };

        cx.update(gpui_component::init);
        let target_slot: Rc<RefCell<Option<Entity<AboutTestTarget>>>> = Rc::default();
        let slot_init = target_slot.clone();
        cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(460.0), px(480.0)),
                    cx,
                ))),
                ..WindowOptions::default()
            };
            cx.open_window(options, move |window, cx| {
                let target = cx.new(|cx| {
                    let mut t = AboutTestTarget::new(true, cx);
                    t.snapshot.shadowed_install = Some(ShadowedInstallNotice {
                        running_executable: "/home/alice/.local/bin/f-office-desktop".into(),
                        system_executable: "/usr/libexec/f-office-desktop".into(),
                    });
                    t.snapshot.status = UpdateStatus::ManagedByPackageManager {
                        manager: "apt".into(),
                        upgrade_command:
                            "sudo apt update && sudo apt install --only-upgrade f-office".into(),
                        latest_version: Some("0.13.3".into()),
                    };
                    t
                });
                *slot_init.borrow_mut() = Some(target.clone());
                cx.new(|cx| EditorShell::new(target, window, cx))
            })
            .detach();
        });
        cx.run_until_parked();
        let window = cx
            .windows()
            .into_iter()
            .find_map(|w| w.downcast::<EditorShell>())
            .expect("open compact window");
        let mut vcx = gpui::VisualTestContext::from_window(window.into(), cx);
        vcx.run_until_parked();
        let target = target_slot.borrow().clone().expect("target");

        // Open About & Updates in compact 460x480 viewport with shadowed notice + apt command.
        vcx.update_window(window.into(), |root_view, window, cx| {
            let shell = root_view.downcast::<EditorShell>().expect("EditorShell");
            shell.update(cx, |shell, cx| {
                shell.run(Command::Host(HostAction::About), window, cx);
            });
        })
        .expect("open about");
        vcx.run_until_parked();
        vcx.refresh().expect("render compact managed state");

        let dialog_bounds = vcx
            .debug_bounds("about-updates-dialog")
            .expect("dialog bounds");
        assert!(
            f32::from(dialog_bounds.size.width) <= 460.0,
            "dialog width must clamp within viewport: {dialog_bounds:?}"
        );
        assert!(
            f32::from(dialog_bounds.size.height) <= 480.0,
            "dialog height must clamp within viewport: {dialog_bounds:?}"
        );

        for selector in [
            "about-app-name",
            "about-app-version",
            "about-shadowed-install-notice",
            "about-update-status",
            "about-action-copy-cmd",
            "about-managed-command",
            "about-app-tagline",
            "about-dialog-close",
        ] {
            assert_inside_dialog(&mut vcx, selector);
        }

        // Long error headline must wrap cleanly without pushing Check for updates or footer off-card.
        target.update(&mut vcx, |t, cx| {
            t.snapshot.status = UpdateStatus::Error {
                message: "Could not verify signed update manifest from https://f-office.org/downloads/releases.json: connection timed out after 30 seconds while resolving host".into(),
            };
            cx.notify();
        });
        vcx.run_until_parked();
        vcx.refresh().expect("render long error state");

        for selector in [
            "about-app-name",
            "about-app-version",
            "about-shadowed-install-notice",
            "about-update-status",
            "about-update-error",
            "about-action-check",
            "about-app-tagline",
            "about-dialog-close",
        ] {
            assert_inside_dialog(&mut vcx, selector);
        }
    }
}
