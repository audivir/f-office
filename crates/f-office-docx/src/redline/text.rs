//! The text of the `w:t` and `w:delText` elements of a redline's parts, as the layout reads it,
//! and the markup of a piece of it. The story tree compares this text, the run plans and the
//! writers cut it, and the comment anchors count its characters, so that every pass reads the
//! text that the page shows: without the white space that the reader trims at the ends of an
//! element without `xml:space="preserve"`, and with its tabs and line ends read as spaces.

use std::ops::Range;

use f_office_xml::{NodeId, XmlPart};

use crate::body::{ElementText, read_text_element};
use crate::text_source::inherited_preserve;
use crate::transaction::lower::revisions::text_tag;

/// The text of the `w:t` or `w:delText` element `node` of the part as read, as the layout
/// reads it, with the `xml:space` of the element or of its nearest ancestor that has one in
/// the current version of `part`.
pub(super) fn read(part: &XmlPart, node: NodeId) -> ElementText {
    let inherited = inherited_preserve(part, part.key(node));
    read_text_element(part.original(), node, inherited)
}

/// The markup of the bytes `range` of the read text `elem` as a new text element `tag` (`t` or
/// `delText`) of the prefix `w`, as the engine writes a piece of a text element: the element's
/// own text when it keeps its white space, so that its line ends and marks stay as written, and
/// else the text as it reads, each with `xml:space="preserve"` when the piece needs it to read
/// as it is ([`text_tag`]).
pub(super) fn piece(w: &str, tag: &str, elem: &ElementText, range: Range<usize>) -> String {
    let text = if elem.preserve {
        (elem.trimmed).get(elem.raw_offset(range.start)..elem.raw_offset(range.end))
    } else {
        elem.text.get(range)
    };
    text_tag(w, tag, text.unwrap_or_default())
}
