//! Cached GPUI views for the four fixed-size chrome bars (header/menu bar, toolbar, horizontal
//! ruler, and vertical ruler).
//!
//! During plain typing, every keystroke notifies `EditorView` -> `HostedView` -> `EditorShell`,
//! even though the header, toolbar buttons, and rulers rarely change. Wrapping each bar in an
//! [`Entity::cached`] view with a definite layout box lets GPUI skip `render`, Taffy layout,
//! `prepaint`, and `paint` for unchanged bars and replay their prepaint/paint slices in O(1).

use gpui::{
    App, AppContext as _, Context, Entity, IntoElement, Length, ParentElement as _, Render,
    SharedString, StyleRefinement, Styled as _, WeakEntity, Window, div, px, relative,
};

use super::palette::ThemeColors;
use super::rulers::RulerGeometry;
use super::{AccountStatus, ChromeState, EditorShell, FontChoices, UpdatePillKind, toolbar};
use crate::contract::{EditorViewState, SelectionFormat, SyncStatus, ThemeMode};
use crate::presence::Avatar;
use crate::theme::size;

/// Which chrome bar a [`CachedBar`] renders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BarKind {
    Header,
    Toolbar,
    HorizontalRuler,
    VerticalRuler,
}

/// Thin GPUI view delegating one fixed-size chrome bar to [`EditorShell`].
pub(super) struct CachedBar {
    shell: WeakEntity<EditorShell>,
    kind: BarKind,
}

impl Render for CachedBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(shell) = self.shell.upgrade() else {
            return div().into_any_element();
        };
        shell.update(cx, |shell, cx| {
            let state = shell.frame_state(cx);
            match self.kind {
                BarKind::Header => div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(shell.render_header(&state, window, cx))
                    .into_any_element(),
                BarKind::Toolbar => div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(shell.render_toolbar(&state, window, cx))
                    .into_any_element(),
                BarKind::HorizontalRuler => div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(shell.render_horizontal_ruler(&state, window, cx))
                    .into_any_element(),
                BarKind::VerticalRuler => div()
                    .size_full()
                    .flex()
                    .flex_row()
                    .child(shell.render_vertical_ruler(&state, window, cx))
                    .into_any_element(),
            }
        })
    }
}

/// Subset of [`ChromeState`] that affects [`EditorShell::render_header`].
#[derive(Clone, PartialEq)]
struct HeaderKey {
    title: SharedString,
    sync: SyncStatus,
    auto_save: Option<bool>,
    agents: usize,
    update_pill: Option<UpdatePillKind>,
    account: Option<AccountStatus>,
    in_table: bool,
    has_selection: bool,
    can_undo: bool,
    can_redo: bool,
    has_copied_formatting: bool,
    view: EditorViewState,
    collaborators: Vec<Avatar>,
    following: Option<SharedString>,
}

impl HeaderKey {
    fn of(state: &ChromeState) -> Self {
        Self {
            title: state.title.clone(),
            sync: state.sync.clone(),
            auto_save: state.auto_save,
            agents: state.agents,
            update_pill: state.update_pill,
            account: state.account.as_ref().map(|account| account.status.clone()),
            in_table: state.in_table,
            has_selection: state.has_selection,
            can_undo: state.can_undo,
            can_redo: state.can_redo,
            has_copied_formatting: state.has_copied_formatting,
            view: state.view.clone(),
            collaborators: state.collaborators.clone(),
            following: state.following.clone(),
        }
    }
}

/// Subset of [`ChromeState`] that affects [`EditorShell::render_toolbar`].
#[derive(Clone, PartialEq)]
struct ToolbarKey {
    format: SelectionFormat,
    drawing_font: Option<SharedString>,
    can_undo: bool,
    can_redo: bool,
    has_copied_formatting: bool,
    in_table: bool,
    has_selection: bool,
    view: EditorViewState,
    theme_colors: ThemeColors,
    fonts: FontChoices,
    toolbar_top_margin: f32,
}

impl ToolbarKey {
    fn of(state: &ChromeState, toolbar_top_margin: f32) -> Self {
        Self {
            format: state.format.clone(),
            drawing_font: state.drawing_font.clone(),
            can_undo: state.can_undo,
            can_redo: state.can_redo,
            has_copied_formatting: state.has_copied_formatting,
            in_table: state.in_table,
            has_selection: state.has_selection,
            view: state.view.clone(),
            theme_colors: state.theme_colors,
            fonts: state.fonts.clone(),
            toolbar_top_margin,
        }
    }
}

/// Subset of [`ChromeState`] that affects the horizontal and vertical rulers.
#[derive(Clone, PartialEq)]
struct RulerKey {
    ruler: RulerGeometry,
    theme: ThemeMode,
}

impl RulerKey {
    fn of(state: &ChromeState) -> Self {
        Self {
            ruler: state.ruler.clone(),
            theme: state.view.theme,
        }
    }
}

/// The four cached bar entities and their last-rendered state keys.
pub(super) struct CachedBars {
    header: Entity<CachedBar>,
    toolbar: Entity<CachedBar>,
    h_ruler: Entity<CachedBar>,
    v_ruler: Entity<CachedBar>,
    header_key: HeaderKey,
    toolbar_key: ToolbarKey,
    ruler_key: RulerKey,
}

impl CachedBars {
    /// Creates the four cached chrome bar views owned by `shell`.
    pub(super) fn new(
        shell: WeakEntity<EditorShell>,
        state: &ChromeState,
        toolbar_top_margin: f32,
        cx: &mut App,
    ) -> Self {
        let bar = |kind, cx: &mut App| {
            let shell = shell.clone();
            cx.new(move |_| CachedBar { shell, kind })
        };
        Self {
            header: bar(BarKind::Header, cx),
            toolbar: bar(BarKind::Toolbar, cx),
            h_ruler: bar(BarKind::HorizontalRuler, cx),
            v_ruler: bar(BarKind::VerticalRuler, cx),
            header_key: HeaderKey::of(state),
            toolbar_key: ToolbarKey::of(state, toolbar_top_margin),
            ruler_key: RulerKey::of(state),
        }
    }

    /// Notifies only the cached bars whose rendered inputs changed (or that hold an active menu
    /// or popover).
    pub(super) fn sync(
        &mut self,
        state: &ChromeState,
        toolbar_top_margin: f32,
        (header_active, toolbar_active, ruler_active): (bool, bool, bool),
        cx: &mut App,
    ) {
        let header_key = HeaderKey::of(state);
        if header_active || header_key != self.header_key {
            self.header_key = header_key;
            self.notify_header(cx);
        }
        let toolbar_key = ToolbarKey::of(state, toolbar_top_margin);
        if toolbar_active || toolbar_key != self.toolbar_key {
            self.toolbar_key = toolbar_key;
            self.notify_toolbar(cx);
        }
        let ruler_key = RulerKey::of(state);
        if ruler_active || ruler_key != self.ruler_key {
            self.ruler_key = ruler_key;
            self.notify_rulers(cx);
        }
    }

    pub(super) fn notify_header(&self, cx: &mut App) {
        self.header.update(cx, |_, cx| cx.notify());
    }

    pub(super) fn notify_toolbar(&self, cx: &mut App) {
        self.toolbar.update(cx, |_, cx| cx.notify());
    }

    pub(super) fn notify_rulers(&self, cx: &mut App) {
        self.h_ruler.update(cx, |_, cx| cx.notify());
        self.v_ruler.update(cx, |_, cx| cx.notify());
    }

    pub(super) fn notify_all(&self, cx: &mut App) {
        self.notify_header(cx);
        self.notify_toolbar(cx);
        self.notify_rulers(cx);
    }

    /// Cached header bar element with its fixed outer height.
    pub(super) fn header_element(&self, height: f32) -> impl IntoElement {
        let mut style = StyleRefinement::default();
        style.size.width = Some(relative(1.0).into());
        style.size.height = Some(Length::Definite(px(height).into()));
        style.flex_shrink = Some(0.0);
        self.header.clone().cached(style)
    }

    /// Cached toolbar element with its fixed outer height (including vertical margins).
    pub(super) fn toolbar_element(&self, top_margin: f32) -> impl IntoElement {
        let height = size::TOOLBAR + top_margin + toolbar::SPACE_BELOW;
        let mut style = StyleRefinement::default();
        style.size.width = Some(relative(1.0).into());
        style.size.height = Some(Length::Definite(px(height).into()));
        style.flex_shrink = Some(0.0);
        self.toolbar.clone().cached(style)
    }

    /// Cached horizontal ruler element with its fixed outer height.
    pub(super) fn h_ruler_element(&self) -> impl IntoElement {
        let mut style = StyleRefinement::default();
        style.size.width = Some(relative(1.0).into());
        style.size.height = Some(Length::Definite(px(size::RULER).into()));
        style.flex_shrink = Some(0.0);
        self.h_ruler.clone().cached(style)
    }

    /// Cached vertical ruler element with its fixed outer width.
    pub(super) fn v_ruler_element(&self) -> impl IntoElement {
        let mut style = StyleRefinement::default();
        style.size.width = Some(Length::Definite(px(size::RULER).into()));
        style.size.height = Some(relative(1.0).into());
        style.flex_shrink = Some(0.0);
        self.v_ruler.clone().cached(style)
    }
}
