//! The clipboard router: the formats of a copy on the platform's clipboard, and the formats of
//! the clipboard back to the edit session for a paste.
//!
//! A copy of the edit session gives three formats ([`Fragment`]): the internal fragment (the
//! copied paragraphs as OOXML), sanitized HTML and plain text whose lines end with LF, each empty
//! when the copy lacks it. The clipboard takes the plain text with its lines ended by CR LF, as
//! Word writes it. A paste gives the session every format that the clipboard holds, and the
//! session pastes the first one that it can read, in that order; a paste without formatting takes
//! the plain text. A clipboard that holds a picture and no text of its own pastes the picture
//! ([`pastes_picture`]).
//!
//! - On the desktop, GPUI's clipboard holds one text and the app's own metadata: the plain text,
//!   and the internal fragment as the metadata, which other apps do not read. GPUI hands other
//!   apps no HTML, so the desktop clipboard carries no HTML.
//! - In the browser, a copy writes the three formats in the browser's own copy event, the
//!   internal fragment under its own type ([`FRAGMENT_TYPE`]), and a paste reads them from the
//!   browser's paste event, which reaches the editor because its paste keys stay unbound.

#[cfg(target_family = "wasm")]
pub(crate) mod web;

use gpui::{App, ClipboardEntry, ClipboardItem};

use crate::contract::{EditorCommand, Fragment};

/// The type of the internal fragment on the browser's clipboard.
pub const FRAGMENT_TYPE: &str = "application/x-f-office-fragment";
/// The type of HTML on the browser's clipboard.
pub const HTML_TYPE: &str = "text/html";
/// The type of plain text on the browser's clipboard.
pub const TEXT_TYPE: &str = "text/plain";

/// How a paste takes the formats of the clipboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteKind {
    /// Paste (Ctrl+V): the internal fragment, else the sanitized HTML, else the plain text, each
    /// with its own formatting.
    Formatted,
    /// Paste without formatting (Ctrl+Shift+V): the plain text, with the formatting at the caret.
    TextOnly,
}

impl PasteKind {
    /// The edit session's command that pastes `payload` this way.
    #[must_use]
    pub fn command(self, payload: Fragment) -> EditorCommand {
        match self {
            PasteKind::Formatted => EditorCommand::Paste(payload),
            PasteKind::TextOnly => EditorCommand::PasteTextOnly(payload),
        }
    }
}

/// The desktop clipboard's item of a copy: its plain text, with the internal fragment as the
/// app's metadata when the copy has one.
#[must_use]
pub fn desktop_item(payload: &Fragment) -> ClipboardItem {
    if payload.ooxml.is_empty() {
        ClipboardItem::new_string(payload.plain_text.clone())
    } else {
        ClipboardItem::new_string_with_metadata(payload.plain_text.clone(), payload.ooxml.clone())
    }
}

/// The formats of a clipboard item of GPUI: its text, and the internal fragment from its
/// metadata, which the session does not take when it does not read as a fragment.
#[must_use]
pub fn payload_of_item(item: &ClipboardItem) -> Fragment {
    Fragment::new(
        item.metadata().cloned().unwrap_or_default(),
        String::new(),
        item.text().unwrap_or_default(),
    )
}

/// The file of the first picture that a clipboard item of GPUI holds, such as a screenshot or a
/// picture that another app copied.
#[must_use]
pub fn picture_of_item(item: &ClipboardItem) -> Option<Vec<u8>> {
    item.entries().iter().find_map(|entry| {
        if let ClipboardEntry::Image(image) = entry {
            Some(image.bytes().to_vec())
        } else {
            None
        }
    })
}

/// Whether a paste `kind`'s way of a clipboard whose formats are `payload`, and which also holds
/// a picture, pastes the picture: Word pastes the picture of a clipboard that holds no text of
/// its own, such as a copied picture, a screenshot, or a picture copied from a web page, whose
/// HTML holds no text. That is a paste with formatting of a clipboard without an internal
/// fragment and without plain text; a paste without formatting pastes no picture.
#[must_use]
pub fn pastes_picture(payload: &Fragment, kind: PasteKind) -> bool {
    kind == PasteKind::Formatted && payload.ooxml.is_empty() && payload.plain_text.is_empty()
}

/// The formats of a copy by their types on the browser's clipboard, the plain text last; a
/// format that the copy lacks is left out.
#[must_use]
pub fn typed_formats(payload: &Fragment) -> Vec<(&'static str, &str)> {
    let mut formats = Vec::with_capacity(3);
    if !payload.ooxml.is_empty() {
        formats.push((FRAGMENT_TYPE, payload.ooxml.as_str()));
    }
    if !payload.html.is_empty() {
        formats.push((HTML_TYPE, payload.html.as_str()));
    }
    formats.push((TEXT_TYPE, payload.plain_text.as_str()));
    formats
}

/// The formats that `format_of` gives for each type of the browser's clipboard, empty for a type
/// that it gives none of; the browser gives an empty text for a type that the clipboard lacks.
#[must_use]
pub fn payload_of_types(format_of: impl Fn(&str) -> Option<String>) -> Fragment {
    let format = |kind: &str| format_of(kind).unwrap_or_default();
    Fragment::new(format(FRAGMENT_TYPE), format(HTML_TYPE), format(TEXT_TYPE))
}

/// Whether the clipboard held no format at all.
#[must_use]
pub fn is_empty(payload: &Fragment) -> bool {
    payload.ooxml.is_empty() && payload.html.is_empty() && payload.plain_text.is_empty()
}

/// `text` with each line end, LF or CR LF, written as CR LF, as Word writes plain text on the
/// clipboard.
#[must_use]
pub fn clipboard_text(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\n', "\r\n")
}

/// Writes the formats of a copy to the platform's clipboard in one write: in the browser through
/// its copy event, and else, or when the browser refuses the copy event, through GPUI's
/// clipboard. The plain text goes with its lines ended by CR LF.
pub(crate) fn write(payload: &Fragment, cx: &mut App) {
    let payload = Fragment::new(
        payload.ooxml.clone(),
        payload.html.clone(),
        clipboard_text(&payload.plain_text),
    );
    #[cfg(target_family = "wasm")]
    if web::write(&payload) {
        return;
    }
    cx.write_to_clipboard(desktop_item(&payload));
}

#[cfg(test)]
mod tests {
    use super::{
        FRAGMENT_TYPE, HTML_TYPE, PasteKind, TEXT_TYPE, clipboard_text, desktop_item, is_empty,
        payload_of_item, payload_of_types, typed_formats,
    };
    use crate::contract::{EditorCommand, Fragment};

    fn copy() -> Fragment {
        Fragment::new(
            "<w:p><w:r><w:t>one</w:t></w:r></w:p>".to_owned(),
            "<p>one</p>".to_owned(),
            "one\r\ntwo".to_owned(),
        )
    }

    #[test]
    fn the_desktop_item_keeps_the_text_and_the_fragment() {
        let item = desktop_item(&copy());
        assert_eq!(item.text().as_deref(), Some("one\r\ntwo"));
        let back = payload_of_item(&item);
        assert_eq!(back.ooxml, copy().ooxml);
        assert_eq!(back.html, "", "the desktop clipboard carries no HTML");
        assert_eq!(back.plain_text, "one\r\ntwo");
    }

    #[test]
    fn the_clipboard_text_ends_each_line_with_cr_lf() {
        assert_eq!(
            clipboard_text("one\ntwo\r\nthree\n"),
            "one\r\ntwo\r\nthree\r\n"
        );
    }

    #[test]
    fn plain_text_from_another_app_has_no_fragment() {
        let back = payload_of_item(&gpui::ClipboardItem::new_string("a\tb".to_owned()));
        assert_eq!(back.ooxml, "");
        assert_eq!(back.plain_text, "a\tb");
    }

    #[test]
    fn the_browser_formats_go_and_come_back_by_type() {
        let payload = copy();
        let formats = typed_formats(&payload);
        assert_eq!(
            formats.iter().map(|(kind, _)| *kind).collect::<Vec<_>>(),
            [FRAGMENT_TYPE, HTML_TYPE, TEXT_TYPE]
        );
        let back = payload_of_types(|kind| {
            formats
                .iter()
                .find(|(found, _)| *found == kind)
                .map(|(_, text)| (*text).to_owned())
        });
        assert_eq!(back, payload);
    }

    #[test]
    fn an_empty_browser_format_counts_as_none() {
        let back =
            payload_of_types(|kind| Some(if kind == TEXT_TYPE { "text" } else { "" }.to_owned()));
        assert_eq!(back.ooxml, "");
        assert_eq!(back.html, "");
        assert_eq!(back.plain_text, "text");
        assert!(is_empty(&payload_of_types(|_| None)));
    }

    #[test]
    fn the_paste_kind_picks_the_command() {
        let payload = copy();
        assert_eq!(
            PasteKind::Formatted.command(payload.clone()),
            EditorCommand::Paste(payload.clone())
        );
        assert_eq!(
            PasteKind::TextOnly.command(payload.clone()),
            EditorCommand::PasteTextOnly(payload)
        );
    }
}
