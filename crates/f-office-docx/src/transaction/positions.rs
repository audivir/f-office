//! Where each place of the text of a version lies after a transaction (**Position map**): the
//! steps of the transaction in order, each a replacement of text in a paragraph, a move of the
//! text of a paragraph from a byte on into another paragraph, or a change of the text of a
//! group of paragraphs read as one text.

use f_office_xml::NodeKey;

use super::{EditPosition, EditRange};
use crate::text_source::Affinity;

/// Where each place of the text of the version before a transaction lies in the version after
/// it (**Position map**).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct PositionMap {
    steps: Vec<Step>,
}

/// One step of a transaction, as it moves the places of the text.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    /// The bytes `start..end` of the text of `paragraph` gave way to `inserted` bytes.
    Text {
        paragraph: NodeKey,
        start: usize,
        end: usize,
        inserted: usize,
    },
    /// The text of `paragraph` from the byte `from` on moved into `to`, to start at its byte
    /// `at`. A place at `from` on the side before it stays when `keeps_before`, as the end of
    /// the paragraph that a split ends.
    Move {
        paragraph: NodeKey,
        from: usize,
        to: NodeKey,
        at: usize,
        keeps_before: bool,
    },
    /// The text of the paragraphs `old`, each with the bytes of its text, read one after the
    /// other, gave way to the text of the paragraphs `new` read so; the first `kept.0` bytes
    /// and the last `kept.1` bytes of that text stayed.
    Group {
        old: Vec<(NodeKey, usize)>,
        new: Vec<(NodeKey, usize)>,
        kept: (usize, usize),
    },
}

impl PositionMap {
    /// The place in the version after the transaction of the place `position` of the version
    /// before it.
    #[must_use]
    pub fn map(&self, position: EditPosition) -> EditPosition {
        self.steps
            .iter()
            .fold(position, |position, step| step.map(position))
    }

    /// The range in the version after the transaction of the range `range` of the version
    /// before it.
    #[must_use]
    pub fn map_range(&self, range: EditRange) -> EditRange {
        EditRange::new(self.map(range.start), self.map(range.end))
    }

    /// Records that the bytes `start..end` of the text of `paragraph` gave way to `inserted`
    /// bytes.
    pub(super) fn replaced(
        &mut self,
        paragraph: NodeKey,
        range: std::ops::Range<usize>,
        inserted: usize,
    ) {
        if range.is_empty() && inserted == 0 {
            return;
        }
        self.steps.push(Step::Text {
            paragraph,
            start: range.start,
            end: range.end,
            inserted,
        });
    }

    /// Records that the text of `paragraph` from the byte `from` on moved into `to` at its byte
    /// `at`; a place at `from` on the side before it stays when `keeps_before`.
    pub(super) fn moved(
        &mut self,
        (paragraph, from): (NodeKey, usize),
        (to, at): (NodeKey, usize),
        keeps_before: bool,
    ) {
        self.steps.push(Step::Move {
            paragraph,
            from,
            to,
            at,
            keeps_before,
        });
    }

    /// Records that the text of the paragraphs `old`, each with the bytes of its text, read one
    /// after the other, gave way to the text of the paragraphs `new` read so, of which the
    /// first `kept.0` bytes and the last `kept.1` bytes stayed. A paragraph may be in both.
    pub(super) fn regrouped(
        &mut self,
        old: Vec<(NodeKey, usize)>,
        new: Vec<(NodeKey, usize)>,
        kept: (usize, usize),
    ) {
        self.steps.push(Step::Group { old, new, kept });
    }

    /// Adds the steps of `later`, a transaction after this one.
    pub(super) fn then(&mut self, later: &Self) {
        self.steps.extend(later.steps.iter().cloned());
    }

    /// The map that undoes this one, as far as the steps can be undone: a replaced text maps
    /// back to the span that it replaced, and a move back to where it came from.
    #[must_use]
    pub(super) fn inverse(&self) -> Self {
        Self {
            steps: self.steps.iter().rev().map(Step::inverse).collect(),
        }
    }
}

impl Step {
    fn map(&self, position: EditPosition) -> EditPosition {
        match *self {
            Self::Text {
                paragraph,
                start,
                end,
                inserted,
            } if position.paragraph == paragraph => EditPosition {
                offset: replaced_offset(position, start..end, inserted),
                ..position
            },
            Self::Move {
                paragraph,
                from,
                to,
                at,
                keeps_before,
            } if position.paragraph == paragraph && moves(position, from, keeps_before) => {
                EditPosition {
                    paragraph: to,
                    offset: position.offset - from + at,
                    ..position
                }
            }
            Self::Group {
                ref old,
                ref new,
                kept,
            } => grouped_place(position, (old, new), kept),
            Self::Text { .. } | Self::Move { .. } => position,
        }
    }

    fn inverse(&self) -> Self {
        match *self {
            Self::Text {
                paragraph,
                start,
                end,
                inserted,
            } => Self::Text {
                paragraph,
                start,
                end: start + inserted,
                inserted: end - start,
            },
            Self::Move {
                paragraph,
                from,
                to,
                at,
                keeps_before,
            } => Self::Move {
                paragraph: to,
                from: at,
                to: paragraph,
                at: from,
                keeps_before: !keeps_before,
            },
            Self::Group {
                ref old,
                ref new,
                kept,
            } => Self::Group {
                old: new.clone(),
                new: old.clone(),
                kept,
            },
        }
    }
}

/// The paragraphs of a group, each with the bytes of its text, in the order of the text.
type Group = [(NodeKey, usize)];

/// Where the place `position` lies once the text of the paragraphs `old`, read as one text,
/// gave way to the text of the paragraphs `new` with its first and last bytes `kept`: a place
/// in no paragraph of `old` stays, and another goes to the same place of that text, in the
/// paragraph of `new` that holds it on the side of its affinity.
fn grouped_place(
    position: EditPosition,
    (old, new): (&Group, &Group),
    (prefix, suffix): (usize, usize),
) -> EditPosition {
    let Some(start) = group_start(old, position.paragraph) else {
        return position;
    };
    let length: usize = old.iter().map(|(_, length)| length).sum();
    let new_length: usize = new.iter().map(|(_, length)| length).sum();
    let read = EditPosition {
        offset: start + position.offset,
        ..position
    };
    let changed = prefix..length.saturating_sub(suffix).max(prefix);
    let inserted = new_length.saturating_sub(prefix + suffix);
    let offset = replaced_offset(read, changed, inserted);
    group_place(new, offset, position.affinity).unwrap_or(position)
}

/// Where the text of the paragraph `paragraph` starts in the text of the paragraphs `group`
/// read one after the other; `None` when the group lacks it.
fn group_start(group: &Group, paragraph: NodeKey) -> Option<usize> {
    let index = group.iter().position(|(key, _)| *key == paragraph)?;
    Some(group.iter().take(index).map(|(_, length)| length).sum())
}

/// The place at the byte `offset` of the text of the paragraphs `group` read one after the
/// other: in the first paragraph that holds it for the affinity before, else in the last.
fn group_place(group: &Group, offset: usize, affinity: Affinity) -> Option<EditPosition> {
    let mut start = 0;
    let mut found = None;
    for (paragraph, length) in group {
        if start <= offset && offset <= start + length {
            found = Some(EditPosition::new(*paragraph, offset - start, affinity));
            if affinity == Affinity::Before {
                break;
            }
        }
        start += length;
    }
    found
}

/// The byte where the place `position` lies once the bytes `range` gave way to `inserted`
/// bytes: a place before the range stays, a place after it moves with the text after it, and a
/// place inside it goes to the side of the new text that its affinity takes.
fn replaced_offset(
    position: EditPosition,
    range: std::ops::Range<usize>,
    inserted: usize,
) -> usize {
    let offset = position.offset;
    if offset < range.start || (offset == range.start && offset < range.end) {
        return offset;
    }
    if offset > range.end || (offset == range.end && range.start < range.end) {
        return offset - range.len() + inserted;
    }
    match position.affinity {
        Affinity::Before => range.start,
        Affinity::After => range.start + inserted,
    }
}

/// Whether a place moves with the text from the byte `from` on.
fn moves(position: EditPosition, from: usize, keeps_before: bool) -> bool {
    position.offset > from
        || (position.offset == from && !(keeps_before && position.affinity == Affinity::Before))
}
