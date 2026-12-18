//! The Search the menus dialog: the menu items whose names match the typed words, with their
//! places in the menus and their keys. Up and Down move the selected row, and Enter or a click
//! runs it.

use gpui::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, div, px,
};
use gpui_component::{
    Sizable as _,
    input::{Input, InputEvent, InputState, MoveDown, MoveUp},
    kbd::Kbd,
};

use super::shortcuts::matches_words;
use super::{focus_field, set_text, text_of};
use crate::chrome::browser_keys::KeyHost;
use crate::chrome::command::Command;
use crate::chrome::command_table::{CommandRow, rows, submenu_label};
use crate::chrome::menus::enabled;
use crate::chrome::{ChromeState, EditorShell};
use crate::contract::EditorCommand;
use crate::i18n::{MessageKey, t};
use crate::theme::ChromeTheme;

/// The most rows that the list shows.
const MOST_ROWS: usize = 12;

/// Where a row is in the menus: the menu, its submenus and the item, joined by arrows.
pub fn menu_path(row: &CommandRow) -> SharedString {
    let Some(place) = row.place else {
        return row.label.clone();
    };
    let mut parts = vec![place.menu.label()];
    parts.extend(place.path.iter().copied());
    parts.push(row.label.as_ref());
    parts.join(" > ").into()
}

/// The menu items that match a search, whose command `offered` accepts, in the menus' order;
/// none before the user types.
pub fn menu_matches(
    search: &str,
    offered: &dyn Fn(&CommandRow) -> bool,
) -> Vec<&'static CommandRow> {
    if search.trim().is_empty() {
        return Vec::new();
    }
    rows()
        .iter()
        .filter(|row| {
            row.place.is_some()
                && row.command != Command::Editor(EditorCommand::OpenMenuSearch)
                && offered(row)
                && matches_words(&menu_path(row), search)
        })
        .take(MOST_ROWS)
        .collect()
}

/// Where a row is in the menus in the active UI locale: the menu, its submenus and the item,
/// joined by arrows.
#[must_use]
pub fn menu_path_for(row: &CommandRow, cx: &App) -> SharedString {
    let Some(place) = row.place else {
        return row.localized_label(cx);
    };
    let mut parts = Vec::with_capacity(place.path.len() + 2);
    parts.push(place.menu.localized_label(cx).to_string());
    for segment in place.path {
        parts.push(submenu_label(segment, cx).to_string());
    }
    parts.push(row.localized_label(cx).to_string());
    parts.join(" > ").into()
}

/// Bilingual menu search: matches `search` against both the localized menu path/label and the
/// canonical English menu path/label so bilingual users can always type English command names.
#[must_use]
pub fn menu_matches_for(
    search: &str,
    offered: &dyn Fn(&CommandRow) -> bool,
    cx: &App,
) -> Vec<&'static CommandRow> {
    if search.trim().is_empty() {
        return Vec::new();
    }
    rows()
        .iter()
        .filter(|row| {
            row.place.is_some()
                && row.command != Command::Editor(EditorCommand::OpenMenuSearch)
                && offered(row)
                && (matches_words(&menu_path_for(row, cx), search)
                    || matches_words(&menu_path(row), search))
        })
        .take(MOST_ROWS)
        .collect()
}

/// The Search the menus dialog's field and selected row.
pub(super) struct MenuSearchForm {
    search: Entity<InputState>,
    selected: usize,
    _events: Subscription,
}

impl MenuSearchForm {
    pub(super) fn new(window: &mut Window, cx: &mut Context<EditorShell>) -> MenuSearchForm {
        let placeholder = t(cx, MessageKey::EditorCmdSearchMenus);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let events = cx.subscribe_in(
            &search,
            window,
            |shell: &mut EditorShell, _, event: &InputEvent, _, cx| match event {
                InputEvent::Change => {
                    shell.dialogs.menu_search.selected = 0;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } | InputEvent::Focus | InputEvent::Blur => {}
            },
        );
        MenuSearchForm {
            search,
            selected: 0,
            _events: events,
        }
    }

    pub(super) fn refresh_locale(&self, window: &mut Window, cx: &mut App) {
        let placeholder = t(cx, MessageKey::EditorCmdSearchMenus);
        self.search.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx)
        });
    }
}

impl EditorShell {
    pub(super) fn open_menu_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dialogs.menu_search.selected = 0;
        let placeholder = t(cx, MessageKey::EditorCmdSearchMenus);
        let search = &self.dialogs.menu_search.search;
        search.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx)
        });
        set_text(search, "", window, cx);
        focus_field(search, window, cx);
    }

    /// The menu items that the dialog lists now.
    fn menu_search_rows(
        &self,
        state: &ChromeState,
        cx: &Context<Self>,
    ) -> Vec<&'static CommandRow> {
        let search = text_of(&self.dialogs.menu_search.search, cx);
        menu_matches_for(
            &search,
            &|row| self.available(&row.command, cx) && enabled(&row.command, state),
            cx,
        )
    }

    /// Closes the dialog and runs a row: the given one, or the selected one.
    pub(super) fn run_menu_search_row(
        &mut self,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = self.state(cx);
        let rows = self.menu_search_rows(&state, cx);
        let Some(row) = rows.get(index.unwrap_or(self.dialogs.menu_search.selected)) else {
            return;
        };
        let command = row.command.clone();
        self.close_dialog(window, cx);
        self.run(command, window, cx);
    }

    fn step_menu_search(&mut self, down: bool, state: &ChromeState, cx: &mut Context<Self>) {
        let count = self.menu_search_rows(state, cx).len();
        if count == 0 {
            return;
        }
        let selected = &mut self.dialogs.menu_search.selected;
        *selected = if down {
            (*selected + 1) % count
        } else {
            (*selected + count - 1) % count
        };
        cx.notify();
    }

    pub(super) fn render_menu_search(
        &mut self,
        state: &ChromeState,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let palette = ChromeTheme::palette(cx);
        let rows = self.menu_search_rows(state, cx);
        let selected = self
            .dialogs
            .menu_search
            .selected
            .min(rows.len().saturating_sub(1));
        let has_search = !text_of(&self.dialogs.menu_search.search, cx)
            .trim()
            .is_empty();
        let mut list = div()
            .id("menu-search-list")
            .debug_selector(|| "menu-search-list".to_owned())
            .flex()
            .flex_col();
        if has_search && rows.is_empty() {
            list = list.child(
                div()
                    .text_color(palette.muted_foreground.hsla())
                    .child(t(cx, MessageKey::EditorDialogMenuSearchNoMatch)),
            );
        }
        let host = KeyHost::current(cx);
        for (index, row) in rows.iter().enumerate() {
            let key = row
                .keys
                .iter()
                .find_map(|key| host.keystrokes(key))
                .and_then(|strokes| strokes.into_iter().next())
                .map(Kbd::new);
            let mut item = div()
                .id(("menu-search-row", index))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px_2()
                .py_1()
                .rounded(px(6.0))
                .cursor_pointer()
                .child(menu_path_for(row, cx))
                .children(key)
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.run_menu_search_row(Some(index), window, cx);
                }));
            if index == selected {
                item = item.bg(palette.accent.hsla());
            }
            list = list.child(item);
        }
        let state_up = state.clone();
        let state_down = state.clone();
        div()
            .flex()
            .flex_col()
            .gap_3()
            .capture_action(cx.listener(move |shell, _: &MoveUp, _, cx| {
                shell.step_menu_search(false, &state_up, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(move |shell, _: &MoveDown, _, cx| {
                shell.step_menu_search(true, &state_down, cx);
                cx.stop_propagation();
            }))
            .child(
                div()
                    .id("menu-search-field")
                    .debug_selector(|| "menu-search-field".to_owned())
                    .child(Input::new(&self.dialogs.menu_search.search).small()),
            )
            .child(list)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{menu_matches, menu_path};

    #[test]
    fn a_search_finds_menu_items_with_their_places() {
        let found = menu_matches("hanging", &|_| true);
        assert!(found.is_empty());
        let found = menu_matches("increase indent", &|_| true);
        let paths: Vec<String> = found.iter().map(|row| menu_path(row).to_string()).collect();
        assert_eq!(paths, ["Format > Align & indent > Increase indent"]);
        assert!(menu_matches("  ", &|_| true).is_empty());
        let menus = menu_matches("search", &|_| true);
        assert!(
            menus
                .iter()
                .all(|row| !menu_path(row).contains("Search the menus"))
        );
    }
}
