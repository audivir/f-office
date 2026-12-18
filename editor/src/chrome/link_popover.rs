//! The link popover: Ctrl+K, Insert > Link and the toolbar's link button open it below the
//! selection, with two fields, Text and Link.
//!
//! With nothing selected, the popover first selects the link that holds the caret, or else the
//! word around the caret, as Word does. Text starts with the selection's text, and Link with the
//! address of the link at the caret, so that on a link the popover edits that link and keeps its
//! tooltip. Apply is off until Link has text. Enter applies, and Escape or a press outside the
//! popover cancels; a press in the popover keeps it open. Apply makes one undo step.

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Entity, Focusable as _,
    InteractiveElement as _, IntoElement, MouseDownEvent, ParentElement as _, Pixels, Styled as _,
    Subscription, Window, anchored, deferred, div, point, px,
};
use gpui_base::actions::{Cancel, Confirm};
use gpui_component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Escape, Input, InputEvent, InputState},
};

use super::{ChromeState, EditorShell, dialogs, surface, tagged};
use crate::contract::{
    Affinity, EditPosition, EditorCommand, EditorSession, Selection, SourceHost,
};
use crate::i18n::{MessageKey, t};
use crate::theme::ChromeTheme;

/// The width of the popover.
const WIDTH: f32 = 360.0;

/// The popover's fields.
pub(super) struct LinkPopoverState {
    text: Entity<InputState>,
    url: Entity<InputState>,
    /// The text that the Text field started with.
    initial_text: String,
    /// The caret before opening auto-selected a word or link, restored on Escape/Cancel.
    restore_selection: Option<Selection>,
    _events: [Subscription; 2],
}

impl LinkPopoverState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<EditorShell>) -> LinkPopoverState {
        let text_ph = t(cx, MessageKey::EditorLinkTextLabel);
        let url_ph = t(cx, MessageKey::EditorLinkUrlPlaceholder);
        let text = cx.new(|cx| InputState::new(window, cx).placeholder(text_ph));
        let url = cx.new(|cx| InputState::new(window, cx).placeholder(url_ph));
        // Enter in a field reaches the popover's binding of Enter, which applies the link.
        let redraw = |_: &mut EditorShell,
                      _: &Entity<InputState>,
                      event: &InputEvent,
                      _: &mut Window,
                      cx: &mut Context<EditorShell>| {
            if let InputEvent::Change = event {
                cx.notify();
            }
        };
        let text_events = cx.subscribe_in(&text, window, redraw);
        let url_events = cx.subscribe_in(&url, window, redraw);
        LinkPopoverState {
            text,
            url,
            initial_text: String::new(),
            restore_selection: None,
            _events: [text_events, url_events],
        }
    }

    /// Refreshes the input placeholders from the active UI locale catalog.
    pub(super) fn refresh_locale(&self, window: &mut Window, cx: &mut App) {
        let text_ph = t(cx, MessageKey::EditorLinkTextLabel);
        let url_ph = t(cx, MessageKey::EditorLinkUrlPlaceholder);
        self.text
            .update(cx, |input, cx| input.set_placeholder(text_ph, window, cx));
        self.url
            .update(cx, |input, cx| input.set_placeholder(url_ph, window, cx));
    }

    /// Whether one of the popover's fields has the focus.
    pub(super) fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.text.focus_handle(cx).contains_focused(window, cx)
            || self.url.focus_handle(cx).contains_focused(window, cx)
    }
}

/// What the link command carries as the link's text, from the Text field: nothing keeps the
/// selected text or the text of the link at the caret; a new text replaces it. With no selection
/// and no text, the address becomes the text, as in Word.
pub fn link_text(
    typed: &str,
    initial: &str,
    url: &str,
    has_selection: bool,
    on_link: bool,
) -> Option<String> {
    let typed = typed.trim();
    if typed.is_empty() {
        return (!has_selection && !on_link).then(|| url.to_owned());
    }
    if typed == initial.trim() && (has_selection || on_link) {
        return None;
    }
    Some(typed.to_owned())
}

/// What the link popover links when nothing is selected, as Word does: the link that holds the
/// caret, or else the word around the caret. None when text is selected or the caret is in no
/// link and no word.
#[must_use]
pub fn caret_link_range<H: SourceHost>(session: &EditorSession<H>) -> Option<Selection> {
    let selection = session.selection();
    if !selection.is_collapsed() {
        return None;
    }
    let caret = selection.focus;
    let source = session.source();
    if let Some(link) = source.link_range(caret) {
        return Some(Selection::of(link));
    }
    let text = source.text(caret.paragraph).ok()?;
    let (start, end) = word_span(text.text(), caret.offset, &session.link_text())?;
    let at = |offset, affinity| EditPosition::new(caret.paragraph, offset, affinity);
    Some(Selection::new(
        at(start, Affinity::After),
        at(end, Affinity::Before),
    ))
}

/// The start and end of `word`, the word around `offset`, in the paragraph's `text`.
fn word_span(text: &str, offset: usize, word: &str) -> Option<(usize, usize)> {
    if word.is_empty() {
        return None;
    }
    text.match_indices(word)
        .map(|(start, _)| (start, start + word.len()))
        .find(|(start, end)| (*start..=*end).contains(&offset))
}

/// Places a part of the chrome below a box in the window, such as the selection's, or at the top
/// of the document view when the view gives no box.
pub(super) fn below_box(bounds: Option<Bounds<Pixels>>, part: impl IntoElement) -> AnyElement {
    match bounds {
        Some(bounds) => deferred(
            anchored()
                .position(point(bounds.origin.x, bounds.bottom() + px(8.0)))
                .snap_to_window_with_margin(px(8.0))
                .child(div().occlude().child(part)),
        )
        .into_any_element(),
        None => div()
            .absolute()
            .top(px(16.0))
            .left_0()
            .right_0()
            .flex()
            .flex_row()
            .justify_center()
            .child(div().occlude().child(part))
            .into_any_element(),
    }
}

impl EditorShell {
    /// Selects the link or the word at the caret when nothing is selected, fills the fields from
    /// the selection and the link at the caret, and puts the focus in the field that needs
    /// typing.
    pub(super) fn open_link_popover(
        &mut self,
        state: &ChromeState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.link_popover.restore_selection = None;
        let prior = state.selection;
        let selected = state
            .link_range
            .and_then(|range| self.run_editor(EditorCommand::SetSelection(range), window, cx))
            .map(|_| {
                self.link_popover.restore_selection = prior;
                self.state(cx)
            });
        let state = selected.as_ref().unwrap_or(state);
        let text = state.link_text.clone();
        let url = state.format.active_link_url.clone().unwrap_or_default();
        self.link_popover.initial_text = text.clone();
        let focus_url = !text.trim().is_empty();
        let text_ph = t(cx, MessageKey::EditorLinkTextLabel);
        let url_ph = t(cx, MessageKey::EditorLinkUrlPlaceholder);
        self.link_popover.text.update(cx, |input, cx| {
            input.set_placeholder(text_ph, window, cx);
            input.set_value(text, window, cx);
        });
        self.link_popover.url.update(cx, |input, cx| {
            input.set_placeholder(url_ph, window, cx);
            input.set_value(url, window, cx);
        });
        let field = if focus_url {
            &self.link_popover.url
        } else {
            &self.link_popover.text
        };
        field.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
    }

    /// Cancels the link popover and restores the prior caret when opening auto-selected a word.
    fn cancel_link_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(selection) = self.link_popover.restore_selection.take() {
            self.run_editor(EditorCommand::SetSelection(selection), window, cx);
        }
        self.close_dialog(window, cx);
    }

    /// Writes the link and closes the popover; a refused link keeps it open, and the toast says
    /// why.
    fn apply_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.link_popover.url.read(cx).value().trim().to_owned();
        if url.is_empty() {
            return;
        }
        let state = self.state(cx);
        let typed = self.link_popover.text.read(cx).value();
        let text = link_text(
            &typed,
            &self.link_popover.initial_text,
            &url,
            state.has_selection,
            state.format.active_link_url.is_some(),
        );
        let command = EditorCommand::ApplyLink {
            url,
            text,
            tooltip: state.format.link_tooltip,
        };
        if self.run_editor(command, window, cx).is_some() {
            self.link_popover.restore_selection = None;
            self.close_dialog(window, cx);
        }
    }

    pub(super) fn render_link_popover(
        &mut self,
        state: &ChromeState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        let has_url = !self.link_popover.url.read(cx).value().trim().is_empty();
        let label = |text: gpui::SharedString| {
            div()
                .w(px(56.0))
                .flex_none()
                .text_color(palette.muted_foreground.hsla())
                .child(text)
        };
        let popover = surface(cx)
            .id("link-popover")
            .debug_selector(|| "link-popover".to_owned())
            .key_context(dialogs::CONTEXT)
            .on_action(cx.listener(|shell, _: &Escape, window, cx| {
                shell.cancel_link_popover(window, cx);
            }))
            .on_action(cx.listener(|shell, _: &Cancel, window, cx| {
                shell.cancel_link_popover(window, cx);
            }))
            .on_action(cx.listener(|shell, _: &Confirm, window, cx| {
                shell.apply_link(window, cx);
            }))
            // A press anywhere outside the popover's box cancels it, and then goes on to what
            // lies there, such as the document, which puts the caret there.
            .on_mouse_down_out(cx.listener(|shell, _: &MouseDownEvent, window, cx| {
                shell.link_popover.restore_selection = None;
                shell.close_dialog(window, cx);
            }))
            .w(px(WIDTH))
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .text_color(palette.foreground.hsla())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(label(t(cx, MessageKey::EditorLinkTextLabel)))
                    .child(
                        div()
                            .id("link-text")
                            .debug_selector(|| "link-text".to_owned())
                            .flex_1()
                            .child(Input::new(&self.link_popover.text).small()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(label(t(cx, MessageKey::EditorLinkUrlLabel)))
                    .child(
                        div()
                            .id("link-url")
                            .debug_selector(|| "link-url".to_owned())
                            .flex_1()
                            .child(Input::new(&self.link_popover.url).small()),
                    ),
            )
            .child(
                div().flex().flex_row().justify_end().child(tagged(
                    "link-apply",
                    Button::new("link-apply")
                        .primary()
                        .small()
                        .label(t(cx, MessageKey::CommonApply))
                        .disabled(!has_url)
                        .on_click(cx.listener(|shell, _, window, cx| shell.apply_link(window, cx))),
                )),
            );
        below_box(state.selection_bounds, popover)
    }
}

#[cfg(test)]
mod tests {
    use super::link_text;

    #[test]
    fn the_text_field_keeps_or_replaces_the_link_text() {
        let url = "https://example.com/";
        assert_eq!(link_text("plan", "plan", url, true, false), None);
        assert_eq!(
            link_text("new plan", "plan", url, true, false).as_deref(),
            Some("new plan")
        );
        assert_eq!(link_text("", "", url, false, false).as_deref(), Some(url));
        assert_eq!(link_text("", "", url, false, true), None);
        assert_eq!(link_text("  ", "", url, true, false), None);
        assert_eq!(
            link_text("see this", "", url, false, false).as_deref(),
            Some("see this")
        );
    }
}
