//! The find bar: Ctrl+F opens it at the top right of the document view with the focus in the
//! Find field, and Ctrl+H opens it with the Replace row too.
//!
//! The bar searches as the user types and shows "N of M" or "No results". Enter and Shift+Enter
//! in the Find field go to the next and the previous match, wrapping with no question; Enter in the
//! Replace field replaces the current match. Match case
//! and Find whole words only are off at first, as in Word. Replace changes the current match and
//! goes to the next one; Replace all is one undo step and says how many it replaced. Escape and
//! the close button close the bar and keep the current match selected. The view draws the matches
//! on the pages.

use gpui::{
    App, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Styled as _, Subscription, Window, actions, div, px,
};
use gpui_base::actions::Cancel;
use gpui_component::{
    Disableable as _, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Escape, Input, InputEvent, InputState},
};

use super::icons::Icon;
use super::{ChromeState, EditorShell, FindStatus, icon_button, surface, tagged};
use crate::contract::{CommandOutcome, EditorCommand, FindQuery};
use crate::i18n::{Arg, MessageKey, is_rtl, t, t_fmt};
use crate::theme::{ChromeTheme, size};

/// The width of the find bar.
const WIDTH: f32 = 420.0;

/// The key context of the find bar, where Enter and Shift+Enter step through the matches.
pub const CONTEXT: &str = "FindBar";

actions!(
    find_bar,
    [
        /// Enter in the find bar: the next match, or in the Replace field Replace.
        NextMatch,
        /// Shift+Enter in the find bar: the previous match.
        PreviousMatch
    ]
);

/// The find bar's fields and options.
pub(super) struct FindBarState {
    find: Entity<InputState>,
    replace: Entity<InputState>,
    match_case: bool,
    whole_word: bool,
    /// How many matches the last Replace all replaced, shown until the search changes.
    replaced: Option<usize>,
    _events: Subscription,
}

impl FindBarState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<EditorShell>) -> FindBarState {
        let find_ph = t(cx, MessageKey::CommonFindInDocument);
        let replace_ph = t(cx, MessageKey::EditorFindReplacePlaceholder);
        let find = cx.new(|cx| InputState::new(window, cx).placeholder(find_ph));
        let replace = cx.new(|cx| InputState::new(window, cx).placeholder(replace_ph));
        // Enter in a field passes on to the bar's own keys (`NextMatch`, `PreviousMatch`).
        let events = cx.subscribe_in(
            &find,
            window,
            |shell: &mut EditorShell, _, event: &InputEvent, window, cx| {
                if let InputEvent::Change = event {
                    shell.search(window, cx);
                }
            },
        );
        FindBarState {
            find,
            replace,
            match_case: false,
            whole_word: false,
            replaced: None,
            _events: events,
        }
    }

    /// The search that the fields and options describe.
    pub(super) fn query(&self, cx: &App) -> FindQuery {
        let mut query = FindQuery::new(self.find.read(cx).value().to_string());
        query.match_case = self.match_case;
        query.whole_word = self.whole_word;
        query
    }

    /// Refreshes the input placeholders from the active UI locale catalog.
    pub(super) fn refresh_locale(&self, window: &mut Window, cx: &mut App) {
        let find_ph = t(cx, MessageKey::CommonFindInDocument);
        let replace_ph = t(cx, MessageKey::EditorFindReplacePlaceholder);
        self.find
            .update(cx, |input, cx| input.set_placeholder(find_ph, window, cx));
        self.replace.update(cx, |input, cx| {
            input.set_placeholder(replace_ph, window, cx)
        });
    }

    /// Whether one of the bar's fields has the focus.
    pub(super) fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.find.focus_handle(cx).contains_focused(window, cx)
            || self.replace.focus_handle(cx).contains_focused(window, cx)
    }
}

/// What the count shows: "N of M" matches, "No results", or nothing before the user types.
pub fn count_text(needle: &str, find: FindStatus) -> Option<SharedString> {
    if needle.is_empty() {
        return None;
    }
    if find.matches == 0 {
        return Some("No results".into());
    }
    let current = find.current.map_or(0, |index| index + 1);
    Some(format!("{current} of {}", find.matches).into())
}

/// Localized version of [`count_text`].
#[must_use]
pub fn count_text_for(needle: &str, find: FindStatus, cx: &App) -> Option<SharedString> {
    if needle.is_empty() {
        return None;
    }
    if find.matches == 0 {
        return Some(t(cx, MessageKey::CommonNoResults));
    }
    let current = find.current.map_or(0, |index| index + 1);
    Some(t_fmt(
        cx,
        MessageKey::CommonMatchOfTotal,
        &[
            ("current", Arg::Uint(current)),
            ("total", Arg::Uint(find.matches)),
        ],
    ))
}

impl EditorShell {
    /// What the find bar shows beside the Find field: "N of M", "No results" or "Replaced N".
    pub fn find_note(&self, cx: &App) -> Option<SharedString> {
        match self.find_bar.replaced {
            Some(count) => Some(t_fmt(
                cx,
                MessageKey::EditorFindReplacedCount,
                &[("count", Arg::Uint(count))],
            )),
            None => count_text_for(&self.find_bar.query(cx).needle, self.state(cx).find, cx),
        }
    }

    /// Opens the find bar: prefills from a single-line selection when freshly opened, focuses the
    /// Find field (or Replace field when expanding from Find into Find & Replace), and searches.
    pub(super) fn open_find_bar(
        &mut self,
        state: &ChromeState,
        replace: bool,
        was_find: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let find_ph = t(cx, MessageKey::CommonFindInDocument);
        let replace_ph = t(cx, MessageKey::EditorFindReplacePlaceholder);
        self.find_bar
            .find
            .update(cx, |input, cx| input.set_placeholder(find_ph, window, cx));
        self.find_bar.replace.update(cx, |input, cx| {
            input.set_placeholder(replace_ph, window, cx)
        });
        if !was_find && let Some(seed) = state.find_seed.as_deref() {
            self.find_bar
                .find
                .update(cx, |input, cx| input.set_value(seed, window, cx));
        }
        let target = if was_find && replace {
            &self.find_bar.replace
        } else {
            &self.find_bar.find
        };
        target.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        if !self.find_bar.query(cx).needle.is_empty() {
            self.search(window, cx);
        }
    }

    fn search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find_bar.replaced = None;
        let query = self.find_bar.query(cx);
        self.run_editor(EditorCommand::SetFindQuery(query), window, cx);
    }

    /// Enter in the bar: Replace in the Replace field, else the next match.
    fn next_match_or_replace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .find_bar
            .replace
            .focus_handle(cx)
            .contains_focused(window, cx)
        {
            self.replace_current(window, cx);
        } else {
            self.step_match(true, window, cx);
        }
    }

    fn step_match(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let command = if forward {
            EditorCommand::FindNext
        } else {
            EditorCommand::FindPrevious
        };
        self.run_editor(command, window, cx);
    }

    fn replace_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.find_bar.replace.read(cx).value().to_string();
        self.run_editor(EditorCommand::ReplaceCurrent(text), window, cx);
    }

    fn replace_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.find_bar.replace.read(cx).value().to_string();
        if let Some(CommandOutcome::Replaced { count }) =
            self.run_editor(EditorCommand::ReplaceAll(text), window, cx)
        {
            self.find_bar.replaced = Some(count);
            cx.notify();
        }
    }

    fn close_find_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_editor(EditorCommand::CloseFind, window, cx);
        self.focus_document(window, cx);
    }

    fn toggle_match_case(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find_bar.match_case = !self.find_bar.match_case;
        self.search(window, cx);
    }

    fn toggle_whole_word(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find_bar.whole_word = !self.find_bar.whole_word;
        self.search(window, cx);
    }

    pub(super) fn render_find_bar(
        &mut self,
        state: &ChromeState,
        replace: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = ChromeTheme::palette(cx);
        let fg = palette.foreground.hsla();
        let any = state.find.matches > 0;
        let note = self.find_note(cx);
        let find_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .child(Icon::Search.element(16.0, palette.muted_foreground.hsla()))
            .child(
                div()
                    .id("find-field")
                    .debug_selector(|| "find-field".to_owned())
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.find_bar.find).small().appearance(false)),
            )
            .children(note.map(|note| {
                div()
                    .id("find-count")
                    .debug_selector(|| "find-count".to_owned())
                    .flex_none()
                    .text_color(palette.muted_foreground.hsla())
                    .text_size(px(12.0))
                    .child(note)
            }))
            .child(
                icon_button(
                    "find-previous",
                    Icon::ChevronUp,
                    t(cx, MessageKey::CommonPrevious),
                    any,
                    cx,
                )
                .on_click(cx.listener(|shell, _, window, cx| shell.step_match(false, window, cx))),
            )
            .child(
                icon_button(
                    "find-next",
                    Icon::ChevronDown,
                    t(cx, MessageKey::CommonNext),
                    any,
                    cx,
                )
                .on_click(cx.listener(|shell, _, window, cx| shell.step_match(true, window, cx))),
            )
            .child(tagged(
                "find-match-case",
                Button::new("find-match-case")
                    .ghost()
                    .small()
                    .label("Aa")
                    .tooltip(t(cx, MessageKey::EditorFindMatchCase))
                    .selected(self.find_bar.match_case)
                    .on_click(cx.listener(|shell, _, window, cx| {
                        shell.toggle_match_case(window, cx);
                    })),
            ))
            .child(tagged(
                "find-whole-word",
                Button::new("find-whole-word")
                    .ghost()
                    .small()
                    .label("W")
                    .tooltip(t(cx, MessageKey::EditorFindWholeWords))
                    .selected(self.find_bar.whole_word)
                    .on_click(cx.listener(|shell, _, window, cx| {
                        shell.toggle_whole_word(window, cx);
                    })),
            ))
            .children((!replace).then(|| {
                tagged(
                    "find-open-replace",
                    Button::new("find-open-replace")
                        .ghost()
                        .small()
                        .label(t(cx, MessageKey::CommonReplace))
                        .tooltip(t(cx, MessageKey::EditorCmdFindAndReplace))
                        .on_click(cx.listener(|shell, _, window, cx| {
                            shell.run_editor(EditorCommand::OpenReplace, window, cx);
                        })),
                )
            }))
            .child(
                icon_button(
                    "find-close",
                    Icon::Close,
                    t(cx, MessageKey::CommonClose),
                    true,
                    cx,
                )
                .on_click(cx.listener(|shell, _, window, cx| shell.close_find_bar(window, cx))),
            );
        let rtl = is_rtl(cx);
        let bar = surface(cx)
            .id("find-bar")
            .debug_selector(|| "find-bar".to_owned())
            .key_context(CONTEXT)
            .on_action(cx.listener(|shell, _: &NextMatch, window, cx| {
                shell.next_match_or_replace(window, cx);
            }))
            .on_action(cx.listener(|shell, _: &PreviousMatch, window, cx| {
                shell.step_match(false, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &Escape, window, cx| {
                shell.close_find_bar(window, cx);
            }))
            .on_action(cx.listener(|shell, _: &Cancel, window, cx| {
                shell.close_find_bar(window, cx);
            }))
            .absolute()
            .top(px(8.0));
        let mut bar = if rtl {
            bar.left(px(16.0))
        } else {
            bar.right(px(16.0))
        }
        .w(px(WIDTH))
        .p_2()
        .flex()
        .flex_col()
        .gap_2()
        .text_color(fg)
        .child(find_row);
        if replace {
            bar = bar.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .id("replace-field")
                            .debug_selector(|| "replace-field".to_owned())
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.find_bar.replace).small()),
                    )
                    .child(tagged(
                        "replace-one",
                        Button::new("replace-one")
                            .outline()
                            .small()
                            .label(t(cx, MessageKey::CommonReplace))
                            .disabled(!any)
                            .on_click(cx.listener(|shell, _, window, cx| {
                                shell.replace_current(window, cx);
                            })),
                    ))
                    .child(tagged(
                        "replace-all",
                        Button::new("replace-all")
                            .outline()
                            .small()
                            .label(t(cx, MessageKey::EditorFindReplaceAll))
                            .disabled(!any)
                            .on_click(cx.listener(|shell, _, window, cx| {
                                shell.replace_all(window, cx);
                            })),
                    ))
                    .h(px(size::BUTTON)),
            );
        }
        bar
    }
}

#[cfg(test)]
mod tests {
    use super::{FindStatus, count_text};

    #[test]
    fn the_count_says_n_of_m_or_no_results() {
        let none = FindStatus::default();
        assert_eq!(count_text("", none), None);
        assert_eq!(count_text("plan", none).as_deref(), Some("No results"));
        let three = FindStatus {
            matches: 3,
            current: Some(1),
        };
        assert_eq!(count_text("plan", three).as_deref(), Some("2 of 3"));
        let after_replace = FindStatus {
            matches: 3,
            current: None,
        };
        assert_eq!(count_text("plan", after_replace).as_deref(), Some("0 of 3"));
    }
}
