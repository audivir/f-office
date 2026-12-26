//! The characters of a binary Word file's text at which Word starts a text object when it lays
//! the file out: the first character of each character run (`ChpxFkp`) whose sprms are not those
//! of the touching run before it in strictly rising order of their numbers, the first character
//! of each piece after the first, and the first character of each page part that starts a text
//! buffer.
//!
//! A page part is the text of one piece that lies in one page of the piece table's offsets. Those
//! offsets count the bytes of UTF-16 text and twice the bytes of 8-bit text (`FcCompressed`),
//! so a page holds 512 bytes of the `WordDocument` stream in UTF-16 text and 256 bytes
//! in 8-bit text, 256 characters in both. Word gathers the page parts of the whole text in text
//! buffers in their order, from the first character of the main document through the footnotes,
//! the headers and footers and the other stories, with no new buffer and no end of a part where
//! a story starts, and a part that does not fit in the rest of a buffer starts a new buffer; the
//! caller of [`TextObjects::find`] says which parts start one.

use crate::fib::StoryCounts;
use crate::fkp::ChpxTable;
use crate::piece::{PieceChar, PieceTable};

/// The size of a page of the piece table's offsets.
const OFFSET_PAGE: u32 = 512;

/// How far the piece table's offset moves for each character, in both encodings.
const OFFSET_STEP: u32 = 2;

/// The characters after the first of the text at which Word starts a text object besides the
/// starts of character runs, in order.
#[derive(Clone, Debug, Default)]
pub(crate) struct TextObjects {
    starts: Vec<u32>,
}

/// One page part: its first character, its length in characters, and whether it starts a piece
/// after the first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PagePart {
    first: u32,
    characters: u32,
    starts_piece: bool,
}

impl TextObjects {
    /// The starts of the text of the stories of `stories`, which `pieces` place: `buffer_starts`
    /// takes the lengths in characters of the page parts of the whole text, in order, and says
    /// for each whether it starts a text buffer.
    pub(crate) fn find(
        pieces: &PieceTable,
        stories: StoryCounts,
        buffer_starts: &dyn Fn(&[usize]) -> Vec<bool>,
    ) -> Self {
        let parts = page_parts(pieces, 0, stories.end());
        let lengths: Vec<usize> = parts
            .iter()
            .map(|part| usize::try_from(part.characters).unwrap_or(usize::MAX))
            .collect();
        let buffers = buffer_starts(&lengths);
        let starts = parts
            .iter()
            .enumerate()
            .filter(|(index, part)| {
                part.starts_piece || buffers.get(*index).copied().unwrap_or(false)
            })
            .map(|(_, part)| part.first)
            .collect();
        Self { starts }
    }

    /// Whether Word starts a text object at the character `at`, whose character runs `chpx`
    /// gives.
    pub(crate) fn starts_at(&self, chpx: &ChpxTable, at: PieceChar) -> bool {
        chpx.starts_text_object(at.fc) || self.starts.binary_search(&at.cp).is_ok()
    }
}

/// The page parts of the characters `first..end` in their order.
fn page_parts(pieces: &PieceTable, first: u32, end: u32) -> Vec<PagePart> {
    let mut parts = Vec::new();
    for piece in &pieces.pieces {
        let from = piece.cp_start.max(first);
        let to = piece.cp_end.min(end);
        if from >= to {
            continue;
        }
        let first_offset = if piece.compressed {
            piece.fc_start.saturating_mul(2)
        } else {
            piece.fc_start
        };
        let mut at = from;
        while at < to {
            let offset =
                first_offset.saturating_add((at - piece.cp_start).saturating_mul(OFFSET_STEP));
            let page_end = (offset / OFFSET_PAGE + 1).saturating_mul(OFFSET_PAGE);
            let in_page = (page_end - offset).div_ceil(OFFSET_STEP).max(1);
            let next = at.saturating_add(in_page).min(to);
            parts.push(PagePart {
                first: at,
                characters: next - at,
                starts_piece: at == piece.cp_start && at > first,
            });
            at = next;
        }
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::{PagePart, TextObjects, page_parts};
    use crate::fib::StoryCounts;
    use crate::piece::{Piece, PieceTable};

    fn table(pieces: &[(u32, u32, u32, bool)]) -> PieceTable {
        PieceTable {
            prcs: Vec::new(),
            pieces: pieces
                .iter()
                .map(|&(cp_start, cp_end, fc_start, compressed)| Piece {
                    cp_start,
                    cp_end,
                    fc_start,
                    compressed,
                    prm: 0,
                })
                .collect(),
        }
    }

    fn part(first: u32, characters: u32, starts_piece: bool) -> PagePart {
        PagePart {
            first,
            characters,
            starts_piece,
        }
    }

    #[test]
    fn cuts_each_piece_at_the_pages_of_the_offsets() {
        // 8-bit text from 0x680 fills the rest of its 256 bytes, 128 characters, then pages of
        // 256 characters.
        assert_eq!(
            page_parts(&table(&[(0, 1000, 0x680, true)]), 0, 1000),
            [
                part(0, 128, false),
                part(128, 256, false),
                part(384, 256, false),
                part(640, 256, false),
                part(896, 104, false)
            ]
        );
        // 8-bit text from 0x900, 256 bytes past a page of the stream, starts a page there.
        assert_eq!(
            page_parts(&table(&[(0, 600, 0x900, true)]), 0, 600),
            [
                part(0, 256, false),
                part(256, 256, false),
                part(512, 88, false)
            ]
        );
        // UTF-16 text holds 256 characters in a page; a second piece starts a part of its own.
        assert_eq!(
            page_parts(
                &table(&[(0, 300, 0x800, true), (300, 600, 0x1100, false)]),
                0,
                600
            ),
            [
                part(0, 256, false),
                part(256, 44, false),
                part(300, 128, true),
                part(428, 172, false)
            ]
        );
    }

    #[test]
    fn starts_objects_at_the_pieces_and_the_parts_that_start_buffers() {
        let pieces = table(&[(0, 700, 0x800, true), (700, 1500, 0x1000, false)]);
        let stories = StoryCounts {
            text: 1500,
            ..StoryCounts::default()
        };
        // A buffer of 512 characters: the parts are 256, 256, 188, 256, 256, 256 and 32 long.
        let buffers = |lengths: &[usize]| {
            let mut held = 0;
            lengths
                .iter()
                .enumerate()
                .map(|(index, &length)| {
                    let full = index > 0 && held + length > 512;
                    held = if full { length } else { held + length };
                    full
                })
                .collect()
        };
        let objects = TextObjects::find(&pieces, stories, &buffers);
        assert_eq!(objects.starts, [512, 700, 956, 1468]);
    }

    #[test]
    fn runs_one_buffer_through_the_stories() {
        // 8-bit text from 0x880 with a main text of 473 characters and a footnote story of 527:
        // the parts are 128, 256, 256, 256 and 104 long, also across the start of the footnotes,
        // so the part from 384 and the part from 896 start buffers.
        let pieces = table(&[(0, 1000, 0x880, true)]);
        let stories = StoryCounts {
            text: 473,
            ftn: 527,
            ..StoryCounts::default()
        };
        let buffers = |lengths: &[usize]| {
            let mut held = 0;
            lengths
                .iter()
                .enumerate()
                .map(|(index, &length)| {
                    let full = index > 0 && held + length > 512;
                    held = if full { length } else { held + length };
                    full
                })
                .collect()
        };
        let objects = TextObjects::find(&pieces, stories, &buffers);
        assert_eq!(objects.starts, [384, 896]);
    }

    #[test]
    fn starts_a_buffer_inside_a_stream_page_of_8_bit_text() {
        // A page of UTF-16 text, one of 8-bit text and UTF-16 text again: the first half of the
        // 8-bit page fills the buffer, and its second half starts a new one at 512.
        let pieces = table(&[
            (0, 256, 0x800, false),
            (256, 768, 0xA00, true),
            (768, 1500, 0xC00, false),
        ]);
        let stories = StoryCounts {
            text: 1500,
            ..StoryCounts::default()
        };
        let buffers = |lengths: &[usize]| {
            let mut held = 0;
            lengths
                .iter()
                .enumerate()
                .map(|(index, &length)| {
                    let full = index > 0 && held + length > 512;
                    held = if full { length } else { held + length };
                    full
                })
                .collect()
        };
        let objects = TextObjects::find(&pieces, stories, &buffers);
        assert_eq!(objects.starts, [256, 512, 768, 1024]);
    }
}
