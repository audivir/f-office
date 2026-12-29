//! Shared multi-pass layout convergence state machine used by both synchronous
//! [`crate::layout_lines`] and resumable [`crate::IncrementalLayout`].

use f_office_units::count_factor;

use crate::body::{self, Body, Sections};
use crate::layout::{EarlierPass, HeaderStyles, Pass, SectionLayout};
use crate::text::FontNotes;
use crate::{params, stories_refer_to_styles};

/// Decision returned by [`PassLoop::advance`] after a layout pass completes.
pub(crate) enum PassDecision {
    /// Another pass is required with the updated [`EarlierPass`] context.
    Continue(Box<EarlierPass>),
    /// Layout has converged and no further passes are needed.
    Done,
}

/// Convergence state across the layout passes of one document.
///
/// Pass 1 counts pages and collects page-anchored drawing wraps, bookmarks, `STYLEREF` header
/// text, footnote places, deferred anchors, and the page moves of centered and bottom-aligned
/// pages, which the next pass lays out at their moved tops. Subsequent passes refine until convergence (up to
/// `params::FURTHER_PASSES`), followed by an optional final pass to resolve `REF` fields when a
/// document mixes page and paragraph-number references.
pub(crate) struct PassLoop {
    pass_number: u8,
    further_remaining: usize,
    stored_refs: bool,
    final_stored_refs_pass: bool,
    font_notes: FontNotes,
}

impl PassLoop {
    /// Starts a new convergence loop before Pass 1.
    #[must_use]
    pub(crate) fn new() -> Self {
        Self {
            pass_number: 1,
            further_remaining: params::FURTHER_PASSES,
            stored_refs: false,
            final_stored_refs_pass: false,
            font_notes: FontNotes::default(),
        }
    }

    /// One-based number of the active pass (or the final pass once [`PassDecision::Done`] is
    /// returned).
    #[must_use]
    pub(crate) const fn pass_number(&self) -> u8 {
        self.pass_number
    }

    /// Evaluates `pass` against `earlier` and decides whether another layout pass is needed.
    ///
    /// When [`PassDecision::Continue`] is returned, `pass_number` is incremented for the upcoming
    /// pass and `pass.font_notes` is folded into the accumulated cross-pass notes.
    pub(crate) fn advance(
        &mut self,
        body: &Body,
        sections: &Sections<SectionLayout>,
        mut earlier: EarlierPass,
        pass: &mut Pass,
    ) -> PassDecision {
        if self.pass_number == 1 {
            let counts = body::refers_to_pages(&body.blocks);
            // Headers and footers with `STYLEREF` fields take the height of their page's text.
            let header_fields = stories_refer_to_styles(sections);
            if !counts
                && pass.wraps.is_empty()
                && !header_fields
                && pass.note_places.is_empty()
                && pass.later_anchors.is_empty()
                && !pass.notes_missed
                && pass.page_moves.is_empty()
            {
                return PassDecision::Done;
            }
            let page_count = count_factor(pass.list.pages().len());
            self.stored_refs = body::refers_to_pages_and_numbers(&body.blocks);
            self.font_notes.add(std::mem::take(&mut pass.font_notes));
            self.pass_number = self.pass_number.saturating_add(1);
            return PassDecision::Continue(Box::new(EarlierPass {
                page_count: counts.then_some(page_count),
                wraps: std::mem::take(&mut pass.wraps),
                bookmarks: Some(std::mem::take(&mut pass.bookmarks)),
                bookmark_numbers: std::mem::take(&mut pass.bookmark_numbers),
                stored_number_refs: self.stored_refs,
                header_styles: if header_fields {
                    std::mem::take(&mut pass.styles)
                } else {
                    HeaderStyles::default()
                },
                note_places: std::mem::take(&mut pass.note_places),
                later_anchors: std::mem::take(&mut pass.later_anchors),
                note_heights: std::mem::take(&mut pass.note_heights),
                page_moves: std::mem::take(&mut pass.page_moves),
            }));
        }

        if self.final_stored_refs_pass {
            return PassDecision::Done;
        }

        if self.further_remaining > 0 {
            let moved = earlier.wraps.after(&pass.wraps);
            let grew = earlier.later_anchors.join(&pass.later_anchors);
            let converged = moved.is_none()
                && earlier.bookmarks.as_ref() == Some(&pass.bookmarks)
                && pass.bookmark_numbers == earlier.bookmark_numbers
                && pass.note_places == earlier.note_places
                && pass.page_moves == earlier.page_moves
                && !grew
                && !pass.notes_missed;
            if !converged {
                self.further_remaining -= 1;
                if let Some(wraps) = moved {
                    earlier.wraps = wraps;
                }
                earlier.bookmarks = Some(std::mem::take(&mut pass.bookmarks));
                earlier.bookmark_numbers = std::mem::take(&mut pass.bookmark_numbers);
                earlier.note_places = std::mem::take(&mut pass.note_places);
                earlier.note_heights = std::mem::take(&mut pass.note_heights);
                earlier.page_moves = std::mem::take(&mut pass.page_moves);
                self.font_notes.add(std::mem::take(&mut pass.font_notes));
                self.pass_number = self.pass_number.saturating_add(1);
                return PassDecision::Continue(Box::new(earlier));
            }
        }

        if self.stored_refs {
            self.final_stored_refs_pass = true;
            earlier.bookmarks = Some(std::mem::take(&mut pass.bookmarks));
            earlier.stored_number_refs = false;
            self.font_notes.add(std::mem::take(&mut pass.font_notes));
            self.pass_number = self.pass_number.saturating_add(1);
            return PassDecision::Continue(Box::new(earlier));
        }

        PassDecision::Done
    }

    /// Merges the final pass's font notes with any font notes accumulated from earlier passes and
    /// stores the combined result back into `pass.font_notes`.
    pub(crate) fn merge_final_font_notes(&mut self, pass: &mut Pass) {
        let final_notes = std::mem::take(&mut pass.font_notes);
        self.font_notes.add(final_notes);
        pass.font_notes = std::mem::take(&mut self.font_notes);
    }
}
