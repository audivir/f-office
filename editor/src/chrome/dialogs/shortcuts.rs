//! The Keyboard shortcuts dialog: every command of the command table that has a key, by menu,
//! with a search field. In a browser it shows none of the keys that the browser keeps, as the
//! editor does not bind them there.

use gpui::{
    App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, div, px,
};
use gpui_component::{
    Sizable as _,
    input::{Input, InputEvent, InputState},
    kbd::Kbd,
};

use super::{focus_field, set_text, text_of};
use crate::chrome::browser_keys::KeyHost;
use crate::chrome::command_table::{CommandRow, rows};
use crate::chrome::{ChromeState, EditorShell};
use crate::i18n::{MessageKey, t};
use crate::input::INPUT_SHORTCUTS;
use crate::theme::ChromeTheme;

/// The heading of the keys that no menu holds.
const NO_MENU: &str = "Other";

/// Whether a row's label holds every word of a search, in any case.
pub fn matches_words(text: &str, search: &str) -> bool {
    let text = text.to_lowercase();
    search
        .split_whitespace()
        .all(|word| text.contains(&word.to_lowercase()))
}

/// One line shown in the Keyboard shortcuts dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutLine {
    /// Human-readable label of the shortcut.
    pub label: SharedString,
    /// Keystrokes in GPUI notation.
    pub keys: &'static [&'static str],
}

/// The rows that have a key that the editor binds where it runs, whose command `offered`
/// accepts and whose label matches the search, by menu in the menus' order, followed by the
/// direct editing and navigation shortcuts handled by [`crate::view::EditorView`].
pub fn shortcut_sections(
    search: &str,
    host: KeyHost,
    offered: &dyn Fn(&CommandRow) -> bool,
) -> Vec<(&'static str, Vec<ShortcutLine>)> {
    let mut sections: Vec<(&'static str, Vec<ShortcutLine>)> = Vec::new();
    let mut push = |heading: &'static str, line: ShortcutLine| match sections
        .iter_mut()
        .find(|(name, _)| *name == heading)
    {
        Some((_, section)) => section.push(line),
        None => sections.push((heading, vec![line])),
    };
    for row in rows() {
        let bound =
            host.offers_row(row.desktop_only) && row.keys.iter().any(|key| host.editor_takes(key));
        if !bound || !offered(row) || !matches_words(&row.label, search) {
            continue;
        }
        let heading = row.place.map_or(NO_MENU, |place| place.menu.label());
        push(
            heading,
            ShortcutLine {
                label: row.label.clone(),
                keys: row.keys,
            },
        );
    }
    for input in INPUT_SHORTCUTS {
        let keys = input.keys(host.is_mac());
        let bound = keys.iter().any(|key| host.editor_takes(key));
        if !bound || !matches_words(input.label, search) {
            continue;
        }
        push(
            input.section,
            ShortcutLine {
                label: input.label.into(),
                keys,
            },
        );
    }
    sections
}

/// Localized shortcut sections matching both localized and canonical English labels.
#[must_use]
pub fn shortcut_sections_for(
    search: &str,
    host: KeyHost,
    offered: &dyn Fn(&CommandRow) -> bool,
    cx: &App,
) -> Vec<(SharedString, Vec<ShortcutLine>)> {
    let mut sections: Vec<(SharedString, Vec<ShortcutLine>)> = Vec::new();
    let mut push = |heading: SharedString, line: ShortcutLine| match sections
        .iter_mut()
        .find(|(name, _)| *name == heading)
    {
        Some((_, section)) => section.push(line),
        None => sections.push((heading, vec![line])),
    };
    for row in rows() {
        let bound =
            host.offers_row(row.desktop_only) && row.keys.iter().any(|key| host.editor_takes(key));
        if !bound || !offered(row) {
            continue;
        }
        let localized = row.localized_label(cx);
        if !matches_words(&localized, search) && !matches_words(&row.label, search) {
            continue;
        }
        let heading = row.place.map_or_else(
            || t(cx, MessageKey::EditorDialogShortcutsOther),
            |place| place.menu.localized_label(cx),
        );
        push(
            heading,
            ShortcutLine {
                label: localized,
                keys: row.keys,
            },
        );
    }
    for input in INPUT_SHORTCUTS {
        let keys = input.keys(host.is_mac());
        let bound = keys.iter().any(|key| host.editor_takes(key));
        if !bound || !matches_words(input.label, search) {
            continue;
        }
        let heading = match input.section {
            "Navigation" => t(cx, MessageKey::EditorDialogShortcutsNavigation),
            "Editing" => t(cx, MessageKey::EditorDialogShortcutsEditing),
            other => SharedString::new_static(other),
        };
        push(
            heading,
            ShortcutLine {
                label: input.label.into(),
                keys,
            },
        );
    }
    sections
}

/// The Keyboard shortcuts dialog's search field.
pub(super) struct ShortcutsForm {
    search: Entity<InputState>,
    _events: Subscription,
}

impl ShortcutsForm {
    pub(super) fn new(window: &mut Window, cx: &mut Context<EditorShell>) -> ShortcutsForm {
        let placeholder = t(cx, MessageKey::EditorDialogShortcutsPlaceholder);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let events = cx.subscribe_in(
            &search,
            window,
            |_: &mut EditorShell, _, event: &InputEvent, _, cx| {
                if let InputEvent::Change = event {
                    cx.notify();
                }
            },
        );
        ShortcutsForm {
            search,
            _events: events,
        }
    }

    pub(super) fn refresh_locale(&self, window: &mut Window, cx: &mut App) {
        let placeholder = t(cx, MessageKey::EditorDialogShortcutsPlaceholder);
        self.search.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx)
        });
    }
}

impl EditorShell {
    pub(super) fn open_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = t(cx, MessageKey::EditorDialogShortcutsPlaceholder);
        let search = &self.dialogs.shortcuts.search;
        search.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx)
        });
        set_text(search, "", window, cx);
        focus_field(search, window, cx);
    }

    pub(super) fn render_shortcuts(
        &mut self,
        _: &ChromeState,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let palette = ChromeTheme::palette(cx);
        let search = text_of(&self.dialogs.shortcuts.search, cx);
        let host = KeyHost::current(cx);
        let sections =
            shortcut_sections_for(&search, host, &|row| self.available(&row.command, cx), cx);
        let mut list = div()
            .id("shortcut-list")
            .debug_selector(|| "shortcut-list".to_owned())
            .flex()
            .flex_col()
            .gap_1()
            .max_h(px(420.0))
            .overflow_y_scroll();
        if sections.is_empty() {
            list = list.child(
                div()
                    .text_color(palette.muted_foreground.hsla())
                    .child(t(cx, MessageKey::EditorDialogShortcutsEmpty)),
            );
        }
        for (heading, section) in sections {
            list = list.child(
                div()
                    .pt(px(8.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(heading),
            );
            for row in section {
                let keys = row
                    .keys
                    .iter()
                    .filter_map(|key| host.keystrokes(key))
                    .flatten()
                    .map(Kbd::new);
                list = list.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .py(px(2.0))
                        .child(row.label.clone())
                        .child(div().flex().flex_row().gap_1().children(keys)),
                );
            }
        }
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .id("shortcut-search")
                    .debug_selector(|| "shortcut-search".to_owned())
                    .child(Input::new(&self.dialogs.shortcuts.search).small()),
            )
            .child(list)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use gpui::OperatingSystem;

    use super::{matches_words, shortcut_sections};
    use crate::chrome::browser_keys::KeyHost;

    const DESKTOP: KeyHost = KeyHost {
        os: OperatingSystem::Windows,
        browser: false,
    };

    #[test]
    fn a_search_keeps_the_rows_with_every_word() {
        assert!(matches_words("Increase font size", "font INC"));
        assert!(!matches_words("Increase font size", "font bold"));
        assert!(matches_words("Bold", ""));
    }

    #[test]
    fn the_sections_follow_the_menus() {
        let sections = shortcut_sections("", DESKTOP, &|_| true);
        let headings: Vec<&str> = sections.iter().map(|(heading, _)| *heading).collect();
        assert_eq!(headings.first(), Some(&"File"));
        assert!(headings.contains(&"Format"));
        assert!(headings.contains(&"Navigation"));
        assert!(headings.contains(&"Editing"));
        assert!(
            sections
                .iter()
                .all(|(_, rows)| rows.iter().all(|row| !row.keys.is_empty()))
        );
    }

    /// In a browser a command whose only key the browser keeps, such as Word count's
    /// Ctrl+Shift+C, has no line; the desktop app lists it.
    #[test]
    fn a_browser_lists_no_key_that_it_keeps() {
        let web = KeyHost {
            browser: true,
            ..DESKTOP
        };
        let labels = |host| -> Vec<String> {
            shortcut_sections("", host, &|_| true)
                .into_iter()
                .flat_map(|(_, rows)| rows.into_iter().map(|row| row.label.to_string()))
                .collect()
        };
        assert!(labels(DESKTOP).contains(&"Word count".to_owned()));
        assert!(!labels(web).contains(&"Word count".to_owned()));
        assert!(labels(web).contains(&"Bold".to_owned()));
    }

    /// A Mac shortcut has a space between its parts (⌘ O, ⇧ ⌘ Z), so that the symbol does
    /// not crowd the letter; elsewhere a + joins them (Ctrl+O).
    #[test]
    fn secondary_shortcuts_format_with_runtime_os_never_win_on_mac() {
        use gpui_component::kbd::Kbd;

        let format_for = |key: &str, os: OperatingSystem| -> String {
            let host = KeyHost { os, browser: true };
            let strokes = host.keystrokes(key).expect("keystroke parses");
            assert_eq!(strokes.len(), 1);
            Kbd::format_for_os(&strokes[0], os)
        };

        assert_eq!(format_for("secondary-o", OperatingSystem::Mac), "⌘ O");
        assert_eq!(format_for("secondary-p", OperatingSystem::Mac), "⌘ P");
        assert_eq!(
            format_for("secondary-shift-z", OperatingSystem::Mac),
            "⇧ ⌘ Z"
        );
        assert_eq!(
            format_for("secondary-shift-z", OperatingSystem::Windows),
            "Ctrl+Shift+Z"
        );
        assert_eq!(format_for("secondary-o", OperatingSystem::Linux), "Ctrl+O");
        assert_eq!(format_for("secondary-p", OperatingSystem::Linux), "Ctrl+P");
        assert_eq!(
            format_for("secondary-o", OperatingSystem::Windows),
            "Ctrl+O"
        );
        assert_eq!(
            format_for("secondary-p", OperatingSystem::Windows),
            "Ctrl+P"
        );
        assert_eq!(format_for("secondary-]", OperatingSystem::Mac), "⌘ ]");
        assert_eq!(format_for("secondary-[", OperatingSystem::Mac), "⌘ [");
        assert_eq!(
            format_for("secondary-]", OperatingSystem::Windows),
            "Ctrl+]"
        );
        assert_eq!(
            format_for("secondary-[", OperatingSystem::Windows),
            "Ctrl+["
        );
        assert_eq!(format_for("ctrl-m", OperatingSystem::Mac), "⌃ M");
        assert_eq!(format_for("ctrl-shift-m", OperatingSystem::Mac), "⌃ ⇧ M");
        assert_eq!(format_for("ctrl-m", OperatingSystem::Windows), "Ctrl+M");
        assert_eq!(
            format_for("ctrl-shift-m", OperatingSystem::Windows),
            "Ctrl+Shift+M"
        );
    }
}
