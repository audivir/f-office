//! The content controls of a redline's paragraphs that only the original holds.
//!
//! Word's comparison of two documents holds the content controls of the revised document
//! (`w:sdt` around runs of a paragraph) and none that only the original holds, and no change
//! mark stands for a content control that one document lacks. A change inside a content control
//! stands inside it, and a change across its edge splits at the edge, each part on its side.
//! The comparison of two paragraphs finds the original's content controls whose edges align
//! with none of the revised paragraph's; they go before the comparison runs again, their
//! content kept.

use std::cmp::Reverse;
use std::ops::Range;

use f_office_xml::{Error as XmlError, NodeKey, XmlPart};

use super::W_NS;
use super::markup::{place, replace_node};

/// Takes each content control of `part` whose markup the part as read holds at a span of
/// `dropped` out of the part, and leaves the elements of its content in its place, each with a
/// declaration of a prefix that it uses and that binds another namespace there, or none
/// ([`XmlPart::move_node`]). A content control inside another one of `dropped` stays in the
/// content, for the next comparison to take out.
///
/// # Errors
///
/// Returns [`XmlError`] when the part as read holds no element at a span of `dropped`, or when
/// an edit cannot be made ([`XmlPart::move_node`], [`XmlPart::replace_children`]).
pub(super) fn unwrap(part: &mut XmlPart, mut dropped: Vec<Range<usize>>) -> Result<(), XmlError> {
    dropped.sort_by_key(|span| (span.start, Reverse(span.end)));
    let mut at = 0;
    for span in dropped {
        if span.start < at {
            continue;
        }
        at = span.end;
        let control = part.key_at(span.start).ok_or(XmlError::NoSuchNode)?;
        let content = (part.children(control)).find(|&child| part.is(child, W_NS, "sdtContent"));
        let elements: Vec<NodeKey> = content.map_or_else(Vec::new, |content| {
            (part.children(content))
                .filter(|&child| part.name(child).is_some())
                .collect()
        });
        let (parent, index) = place(part, control)?;
        for (offset, element) in elements.into_iter().enumerate() {
            part.move_node(element, parent, index + offset)?;
        }
        replace_node(part, control, "")?;
    }
    Ok(())
}
