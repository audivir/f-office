//! The Word count dialog: Word's counts of pages, words, characters without and with spaces,
//! paragraphs and lines, for the selection when text is selected, and the check that shows or
//! hides the word count pill.

use gpui::{Context, IntoElement as _, ParentElement as _, Styled as _, div, px};
use gpui_component::checkbox::Checkbox;

use crate::chrome::command::Command;
use crate::chrome::word_count_pill::grouped;
use crate::chrome::{ChromeState, EditorShell, tagged};
use crate::contract::{EditorCommand, WordCount};
use crate::i18n::{MessageKey, t};
use crate::theme::ChromeTheme;

/// The rows of the dialog: Word's localized names of the counts and their values.
fn localized_count_rows(count: WordCount, cx: &gpui::App) -> [(gpui::SharedString, usize); 6] {
    [
        (t(cx, MessageKey::EditorDialogWordCountPages), count.pages),
        (t(cx, MessageKey::EditorDialogWordCountWords), count.words),
        (
            t(cx, MessageKey::EditorDialogWordCountCharactersNoSpaces),
            count.chars_no_spaces,
        ),
        (
            t(cx, MessageKey::EditorDialogWordCountCharactersWithSpaces),
            count.chars_with_spaces,
        ),
        (
            t(cx, MessageKey::EditorDialogWordCountParagraphs),
            count.paragraphs,
        ),
        (t(cx, MessageKey::EditorDialogWordCountLines), count.lines),
    ]
}

impl EditorShell {
    pub(super) fn render_word_count(
        &mut self,
        state: &ChromeState,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let palette = ChromeTheme::palette(cx);
        let count = state.words.selection.unwrap_or(state.words.document);
        let toggle = Command::Editor(EditorCommand::ToggleWordCountPill);
        let mut body = div().flex().flex_col().gap_2();
        for (label, value) in localized_count_rows(count, cx) {
            body = body.child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .child(
                        div()
                            .text_color(palette.muted_foreground.hsla())
                            .child(label),
                    )
                    .child(div().child(grouped(value))),
            );
        }
        if self.available(&toggle, cx) {
            body = body.child(
                div().pt(px(8.0)).child(tagged(
                    "word-count-check",
                    Checkbox::new("word-count-check")
                        .label(t(cx, MessageKey::EditorDialogWordCountShowWhileTyping))
                        .checked(state.view.show_word_count_pill)
                        .on_click(cx.listener(move |shell, _: &bool, window, cx| {
                            shell.run(toggle.clone(), window, cx);
                        })),
                )),
            );
        }
        body.into_any_element()
    }
}
