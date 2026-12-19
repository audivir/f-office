//! The word count pill at the bottom left of the document view: "N words", or "M of N words" with
//! a selection, as Word's status bar says it. A click opens the Word count dialog.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};

use super::command::Command;
use super::{ChromeState, EditorShell, WordCountStatus};
use crate::contract::EditorCommand;
use crate::i18n::{Arg, MessageKey, is_rtl, t_fmt};
use crate::theme::{ChromeTheme, size};

/// A count with a comma between each group of three digits, as Word writes counts in English.
pub fn grouped(count: usize) -> String {
    let digits = count.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// The pill's English text.
#[cfg(test)]
pub fn pill_text(words: WordCountStatus) -> SharedString {
    let total = words.document.words;
    let noun = if total == 1 { "word" } else { "words" };
    match words.selection {
        Some(selection) => format!("{} of {} {noun}", grouped(selection.words), grouped(total)),
        None => format!("{} {noun}", grouped(total)),
    }
    .into()
}

/// The pill's localized text.
#[must_use]
pub fn pill_text_for(words: WordCountStatus, cx: &gpui::App) -> SharedString {
    let total = words.document.words;
    match words.selection {
        Some(selection) => t_fmt(
            cx,
            MessageKey::EditorPillWordsSelected,
            &[
                ("selected", Arg::Uint(selection.words)),
                ("total", Arg::Uint(total)),
            ],
        ),
        None => t_fmt(
            cx,
            MessageKey::EditorPillWords,
            &[("count", Arg::Uint(total))],
        ),
    }
}

impl EditorShell {
    pub(super) fn render_word_count_pill(
        &self,
        state: &ChromeState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        let rtl = is_rtl(cx);
        let open = Command::Editor(EditorCommand::OpenWordCount);
        let clickable = self.available(&open, cx);
        let pill = div()
            .id("word-count-pill")
            .debug_selector(|| "word-count-pill".to_owned())
            .absolute()
            .bottom(px(16.0));
        let mut pill = if rtl {
            pill.right(px(16.0))
        } else {
            pill.left(px(16.0))
        }
        .px_3()
        .py_1()
        .rounded_full()
        .border_1()
        .border_color(palette.border.hsla())
        .bg(palette.card.hsla())
        .shadow_sm()
        .whitespace_nowrap()
        .text_size(px(size::TEXT - 1.0))
        .child(pill_text_for(state.words, cx));
        if clickable {
            pill = pill
                .cursor_pointer()
                .hover(|style| style.bg(palette.accent.hsla()))
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.run(open.clone(), window, cx);
                }));
        }
        pill.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{WordCountStatus, grouped, pill_text};
    use crate::contract::WordCount;

    #[test]
    fn counts_group_their_digits_in_threes() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1000), "1,000");
        assert_eq!(grouped(1_234_567), "1,234,567");
    }

    #[test]
    fn the_pill_says_words_or_m_of_n_words() {
        let count = |words| {
            let mut count = WordCount::default();
            count.words = words;
            count
        };
        let document = WordCountStatus {
            document: count(1204),
            selection: None,
        };
        assert_eq!(pill_text(document).as_ref(), "1,204 words");
        let one = WordCountStatus {
            document: count(1),
            selection: None,
        };
        assert_eq!(pill_text(one).as_ref(), "1 word");
        let selected = WordCountStatus {
            document: count(1204),
            selection: Some(count(12)),
        };
        assert_eq!(pill_text(selected).as_ref(), "12 of 1,204 words");
    }
}
