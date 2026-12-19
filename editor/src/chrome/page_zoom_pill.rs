//! The page and zoom pill at the bottom right of the document view, across from the word count
//! pill: the page that the view shows, "Page N of M" as Word's status bar says it, between the
//! arrows to the page before and the page after, and the zoom that the pages have, between Zoom
//! out and Zoom in. A click on the zoom opens the list of zoom levels, as the toolbar's zoom box
//! does. The pill follows every change of the zoom: the zoom list, the menus, the keys, a wheel
//! with Ctrl and a pinch.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, div, px,
};
use gpui_component::{
    Disableable as _,
    button::{Button, ButtonVariants as _},
    menu::DropdownMenu as _,
};

use super::command::Command;
use super::command_table::{CONTEXT, RunCommand, ZOOM_LEVELS, same_zoom, zoom_label_for};
use super::icons::Icon;
use super::{ChromeState, EditorShell, PageStatus};
use crate::contract::{EditorCommand, ZoomLevel};
use crate::i18n::{Arg, MessageKey, is_rtl, t, t_fmt};
use crate::theme::{ChromeTheme, size};

/// The height of the pill's buttons.
const BUTTON: f32 = 24.0;
/// The size of the pill's icons.
const ICON: f32 = 14.0;

/// The pill's English page text, with the page counted from one.
#[cfg(test)]
pub fn page_text(pages: PageStatus) -> SharedString {
    format!("Page {} of {}", pages.current + 1, pages.count).into()
}

/// The pill's localized page text, with the page counted from one.
#[must_use]
pub fn page_text_for(pages: PageStatus, cx: &gpui::App) -> SharedString {
    t_fmt(
        cx,
        MessageKey::CommonPageOfTotal,
        &[
            ("current", Arg::Uint(pages.current + 1)),
            ("total", Arg::Uint(pages.count)),
        ],
    )
}

/// The page before and the page after the one that the view shows, where there is one.
pub fn neighbours(pages: PageStatus) -> (Option<usize>, Option<usize>) {
    let before = pages.current.checked_sub(1);
    let after = Some(pages.current + 1).filter(|page| *page < pages.count);
    (before, after)
}

impl EditorShell {
    pub(super) fn render_page_zoom_pill(
        &self,
        state: &ChromeState,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        use EditorCommand as E;
        let pages = state.pages;
        let paging = pages.count > 0 && self.available(&Command::Editor(E::GoToPage(0)), cx);
        let zooming = self.available(&Command::Editor(E::ZoomIn), cx)
            || self.available(&Command::Editor(E::ZoomOut), cx);
        if !paging && !zooming {
            return None;
        }
        let palette = ChromeTheme::palette(cx);
        let rtl = is_rtl(cx);
        let pill = div()
            .id("page-zoom-pill")
            .debug_selector(|| "page-zoom-pill".to_owned())
            .absolute()
            .bottom(px(16.0));
        let mut pill = if rtl {
            pill.left(px(16.0))
        } else {
            pill.right(px(16.0))
        }
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .px_1()
        .py(px(2.0))
        .rounded_full()
        .border_1()
        .border_color(palette.border.hsla())
        .bg(palette.card.hsla())
        .shadow_sm()
        .text_size(px(size::TEXT - 1.0));
        if paging {
            let (before, after) = neighbours(pages);
            pill = pill
                .child(self.pill_button(
                    "page-before",
                    Icon::ChevronLeft,
                    t(cx, MessageKey::EditorPillPreviousPage),
                    before.map(E::GoToPage),
                    cx,
                ))
                .child(
                    div()
                        .debug_selector(|| "page-zoom-pill-page".to_owned())
                        .px_1()
                        .whitespace_nowrap()
                        .child(page_text_for(pages, cx)),
                )
                .child(self.pill_button(
                    "page-after",
                    Icon::ChevronRight,
                    t(cx, MessageKey::EditorPillNextPage),
                    after.map(E::GoToPage),
                    cx,
                ));
        }
        if paging && zooming {
            pill = pill.child(
                div()
                    .mx_1()
                    .w(px(1.0))
                    .h(px(16.0))
                    .bg(palette.border.hsla()),
            );
        }
        if zooming {
            pill = pill
                .child(self.pill_button(
                    "pill-zoom-out",
                    Icon::Minus,
                    t(cx, MessageKey::CommonZoomOut),
                    Some(E::ZoomOut),
                    cx,
                ))
                .child(self.pill_zoom_list(state, cx))
                .child(self.pill_button(
                    "pill-zoom-in",
                    Icon::Plus,
                    t(cx, MessageKey::CommonZoomIn),
                    Some(E::ZoomIn),
                    cx,
                ));
        }
        Some(pill.into_any_element())
    }

    /// A round icon button of the pill that runs `command`; off without one or while the chrome
    /// does not offer it.
    fn pill_button(
        &self,
        id: &'static str,
        icon: Icon,
        tooltip: SharedString,
        command: Option<EditorCommand>,
        cx: &mut Context<Self>,
    ) -> Button {
        let palette = ChromeTheme::palette(cx);
        let command = command
            .map(Command::Editor)
            .filter(|command| self.available(command, cx));
        let color = if command.is_some() {
            palette.foreground.hsla()
        } else {
            palette.muted_foreground.hsla().opacity(0.6)
        };
        let button = Button::new(id)
            .ghost()
            .p_0()
            .rounded_full()
            .h(px(BUTTON))
            .w(px(BUTTON))
            .disabled(command.is_none())
            .child(icon.element(ICON, color));
        match command {
            Some(command) => {
                let action = RunCommand(command.clone());
                button
                    .tooltip_with_action(tooltip, &action, Some(CONTEXT))
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.run(command.clone(), window, cx);
                    }))
            }
            None => button.tooltip(tooltip),
        }
    }

    /// The pill's zoom, which opens the list of zoom levels.
    fn pill_zoom_list(&self, state: &ChromeState, cx: &mut Context<Self>) -> impl IntoElement {
        let current = state.view.zoom;
        let levels: Vec<ZoomLevel> = ZOOM_LEVELS
            .into_iter()
            .filter(|level| self.available(&Command::Editor(EditorCommand::SetZoom(*level)), cx))
            .collect();
        let document = self.target.focus.clone();
        Button::new("pill-zoom-list")
            .ghost()
            .rounded_full()
            .h(px(BUTTON))
            .px_1()
            .tooltip(t(cx, MessageKey::CommonZoom))
            .child(
                div()
                    .debug_selector(|| "page-zoom-pill-zoom".to_owned())
                    .whitespace_nowrap()
                    .child(SharedString::from(format!("{}%", state.pages.zoom_percent))),
            )
            .dropdown_menu(move |mut menu, _, cx| {
                menu = menu.action_context(document.clone());
                for level in levels.iter().copied() {
                    menu = menu.menu_with_check(
                        zoom_label_for(level, cx),
                        same_zoom(current, level),
                        Box::new(RunCommand(Command::Editor(EditorCommand::SetZoom(level)))),
                    );
                }
                menu
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{PageStatus, neighbours, page_text};

    fn at(current: usize, count: usize) -> PageStatus {
        PageStatus {
            current,
            count,
            zoom_percent: 100,
        }
    }

    #[test]
    fn the_pill_counts_pages_from_one() {
        assert_eq!(page_text(at(0, 3)).as_ref(), "Page 1 of 3");
        assert_eq!(page_text(at(2, 3)).as_ref(), "Page 3 of 3");
    }

    #[test]
    fn the_arrows_stop_at_the_first_and_the_last_page() {
        assert_eq!(neighbours(at(0, 3)), (None, Some(1)));
        assert_eq!(neighbours(at(1, 3)), (Some(0), Some(2)));
        assert_eq!(neighbours(at(2, 3)), (Some(1), None));
        assert_eq!(neighbours(at(0, 1)), (None, None));
    }
}
