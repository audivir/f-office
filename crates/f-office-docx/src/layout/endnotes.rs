//! Endnotes, which follow the text at the end of a section (`w:pos="sectEnd"`) or at the end
//! of the document (`w:pos="docEnd"`).

use f_office_units::Length;

use crate::body::{Block, NoteId, NoteMark, Paragraph, ParagraphId};
use crate::note_setup::{NoteLabel, NotePosition};
use crate::numbering::ListCounters;

use super::notes::NumberedNote;
use super::output::PassOutput;
use super::{Layout, Story, StoryKind, StoryNumbers, decisions};

#[cfg(test)]
mod tests;

/// State of the listed endnote `continuationNotice` while laying out endnotes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct EndnoteNotice {
    /// Required bottom-of-page room of the listed endnote continuation notice (`Length::ZERO`
    /// when no listed continuation notice exists).
    pub(super) active: Length,
    /// Room reserved on the current page (`active` when remaining endnotes overflow the
    /// current page, `Length::ZERO` on the final endnote page).
    pub(super) room: Length,
    /// Index in `output.endnotes` of the endnote currently being laid out.
    pub(super) index: usize,
    /// Whether at least one endnote line has been placed on the current page.
    pub(super) has_line: bool,
    /// Set when a page break happens so the next endnote re-evaluates whether the remaining
    /// notes fit on the new page without a continuation notice.
    pub(super) recheck_next: bool,
}

impl Layout<'_> {
    /// The label of an endnote: of the referenced one, numbered at its first reference as the
    /// endnotes of the current section are numbered, or of the endnote being laid out. A mark
    /// outside an endnote shows 1 in the settings' format.
    pub(super) fn endnote_label(&mut self, reference: Option<(NoteId, NoteMark)>) -> NoteLabel {
        let Some((id, mark)) = reference else {
            return self.endnote.unwrap_or(NoteLabel {
                value: 1,
                format: self.settings.notes.endnotes.format,
            });
        };
        if let Some(note) = self.output.endnotes.iter().find(|note| note.id == id) {
            return note.label;
        }
        let setup = self.section_layout(self.section_index).notes.endnotes;
        let before = (self.output.endnotes.as_slice(), &*self.context.endnotes);
        let note = self.numbered_note((id, mark), before, setup, None);
        let label = note.label;
        self.output.endnotes.push(note);
        label
    }

    /// Required bottom-of-page room of the endnote `continuationNotice` story when `endnotes.xml`
    /// defines one and `word/settings.xml` lists its ID under `<w:endnotePr>`.
    fn active_endnote_notice_room(&self) -> Length {
        let Some(id) = self.context.endnotes.continuation_notice_id else {
            return Length::ZERO;
        };
        let blocks = &self.context.endnotes.continuation_notice;
        if blocks.is_empty() || !self.settings.listed_endnotes.contains(id) {
            return Length::ZERO;
        }
        self.measure_endnote_notice(blocks)
    }

    /// Whether all `remaining` endnotes fit on the current page from `self.y` without reserving
    /// continuation-notice room.
    pub(super) fn endnotes_fit_on_page(&self, remaining: &[NumberedNote]) -> bool {
        let limit = self.page_bottom() - self.notes_height();
        let mut section = self.section;
        section.line_numbers = None;
        section.right_to_left = false;
        section.top = self.y;
        section.height = super::pages::ENDLESS_STORY_HEIGHT;
        section.bottom = Length::ZERO;
        let mut layout = Layout::story(
            (self.stories, self.stories),
            &section,
            0,
            self.shaper.fork(),
            self.numbering
                .with_counters(self.numbering.counters().clone()),
        );
        layout.output = PassOutput::for_story();
        layout.previous.clone_from(&self.previous);
        layout.after_break = self.after_break;
        layout.y_rest = self.y_rest;
        for (offset, note) in remaining.iter().enumerate() {
            let Some(blocks) = self.context.endnotes.by_id.get(&note.id) else {
                continue;
            };
            layout.start_endnote(note);
            layout.blocks(blocks);
            let is_last = offset + 1 == remaining.len();
            let end = if is_last && matches!(blocks.last(), Some(Block::Paragraph(_))) {
                layout.last_line_text_end
            } else {
                layout.y
            };
            if end > limit {
                return false;
            }
        }
        true
    }

    /// Whether any referenced endnotes are waiting to be placed.
    pub(super) fn has_pending_endnotes(&self) -> bool {
        self.output.flushed_endnotes < self.output.endnotes.len()
    }

    /// Referenced endnotes not yet flushed at an earlier section end.
    pub(super) fn pending_endnotes(&self) -> &[NumberedNote] {
        self.output
            .endnotes
            .get(self.output.flushed_endnotes..)
            .unwrap_or(&[])
    }

    /// Whether section `index` flushes pending endnotes at its end: always for the final
    /// section (even with `<w:noEndnote/>`), and for earlier sections when `word/settings.xml`
    /// sets `w:endnotePr/w:pos="sectEnd"` and the section does not set `<w:noEndnote/>`.
    pub(super) fn flushes_section_endnotes(&self, index: usize, final_section: bool) -> bool {
        if final_section {
            return true;
        }
        self.settings.notes.endnotes.position == NotePosition::SectionEnd
            && !self.sections.get(index).is_some_and(|s| s.no_endnote)
    }

    /// Refreshes the reserved continuation-notice room on the current page for the remaining
    /// endnotes starting at `start` within the current pending endnote batch.
    pub(super) fn refresh_endnote_notice_room(&mut self, start: usize) {
        if self.endnote_notice.active == Length::ZERO {
            self.endnote_notice.room = Length::ZERO;
            return;
        }
        let notes = self.pending_endnotes().to_vec();
        let remaining = notes.get(start..).unwrap_or(&[]);
        self.endnote_notice.room = if self.endnotes_fit_on_page(remaining) {
            Length::ZERO
        } else {
            self.endnote_notice.active
        };
    }

    /// Places the listed endnote `continuationNotice` at the foot of a continuing endnote page.
    pub(super) fn place_endnote_continuation_notice(&mut self) {
        if self.endnote.is_none()
            || !self.endnote_notice.has_line
            || self.endnote_notice.room == Length::ZERO
        {
            return;
        }
        let own = if self.columns.len() > 1 {
            Length::ZERO
        } else {
            self.own_space_before
        };
        let trailing_after = self.previous.as_ref().map_or(Length::ZERO, |p| p.after);
        let top = self.y - own + trailing_after;
        let blocks = self.context.endnotes.continuation_notice.clone();
        let section = self.section;
        let story = Story {
            kind: StoryKind::EndnoteContinuationNotice,
            numbers: StoryNumbers::PAGE_ONE,
            list_start: None,
        };
        let (items, _, lines) = self.placed_story(&section, &blocks, top, story);
        self.items.extend(items);
        self.output.placed.extend(lines);
    }

    /// Whether the first endnote may start below the separator that ends at `below`: where the
    /// target keeps the separator with the first endnote ([`decisions::kept_note_start`]),
    /// whether the lines of its first paragraph that may stand at the foot of a page fit there,
    /// and otherwise always. An endnote that starts with a table is not checked.
    fn first_endnote_fits(&mut self, below: Length) -> bool {
        let context = self.context;
        let Some(note) = self.pending_endnotes().first().cloned() else {
            return true;
        };
        let start = context
            .endnotes
            .by_id
            .get(&note.id)
            .and_then(|blocks| match blocks.first() {
                Some(Block::Paragraph(paragraph)) => Some(paragraph),
                _ => None,
            });
        let Some(paragraph) = start.and_then(|p| decisions::kept_note_start(&context.quirks, p))
        else {
            return true;
        };
        // The check resolves the paragraph once more, so the list counters go back after it.
        let numbering = self.numbering.clone();
        self.start_endnote(&note);
        let resolved = self.resolve(paragraph);
        let fits = self.first_lines_fit(paragraph, &resolved, below);
        self.endnote = None;
        self.numbering = numbering;
        fits
    }

    /// Splits off a trailing empty section-end paragraph before a non-continuous section break
    /// when the section may flush endnotes at its end: if the section produces pending endnotes,
    /// Word omits that empty paragraph's height above the endnote separator (while preserving its
    /// `after` spacing for the following section's `before` collapse) and suppresses a trailing
    /// explicit page break on the paragraph directly before it.
    pub(super) fn section_end_split(
        part: &[Block],
        flushes_endnotes: bool,
        final_section: bool,
        continuous: bool,
    ) -> (&[Block], Option<&Paragraph>, Option<ParagraphId>) {
        if !final_section
            && flushes_endnotes
            && !continuous
            && part.len() >= 2
            && let Some((Block::Paragraph(last), prefix)) = part.split_last()
            && last.props.section_end == Some(true)
        {
            let suppress_break = match prefix.last() {
                Some(Block::Paragraph(prev)) => Some(prev.id),
                _ => None,
            };
            return (prefix, Some(last), suppress_break);
        }
        (part, None, None)
    }

    /// Flushes pending endnotes at the end of a non-final section (`w:pos="sectEnd"`).
    ///
    /// Before a non-continuous section break, the following section's `space_before` collapses
    /// against this section's last body paragraph (including a skipped empty section-end
    /// paragraph) rather than against the last endnote. Before a continuous section break on the
    /// same page, the last endnote's trailing `after` spacing stays above the continuous section
    /// without collapsing with the next section's `before` spacing.
    pub(super) fn endnotes_flow_section(
        &mut self,
        continuous: bool,
        trailing_empty_end: Option<&Paragraph>,
    ) {
        let body_previous = if let Some(end_para) = trailing_empty_end {
            let numbering = self.numbering.clone();
            let resolved = self.resolve(end_para);
            self.numbering = numbering;
            Some(super::Previous::of(&resolved.props))
        } else {
            self.previous.clone()
        };
        self.endnotes_flow();
        if continuous {
            if let Some(previous) = self.previous.take() {
                self.advance_space(previous.after);
            }
        } else {
            self.previous = body_previous;
        }
    }

    /// Finalizes a section's endnotes or its deferred trailing empty section-end paragraph and
    /// optional continuous section-end spacing after the section's main blocks have laid out.
    pub(super) fn finish_section_tail(
        &mut self,
        part: &[Block],
        tail_offset: usize,
        trailing_empty_end: Option<&Paragraph>,
        (flushes_endnotes, final_section, continuous, next_is_para): (bool, bool, bool, bool),
    ) {
        self.suppress_trailing_page_break = None;
        if !final_section && flushes_endnotes && self.has_pending_endnotes() {
            self.endnotes_flow_section(continuous, trailing_empty_end);
            return;
        }
        if trailing_empty_end.is_some()
            && let Some(tail) = part.get(tail_offset..)
        {
            self.blocks(tail);
        }
        if continuous && next_is_para {
            self.hidden_section_end(part);
        }
    }

    /// Lays out the separator and then each referenced endnote after the text.
    ///
    /// Paragraph spacing does not collapse across the body-to-separator or
    /// separator-to-endnotes boundaries: the trailing space after the last body paragraph stays
    /// above the separator, the separator's leading space before is dropped from Word 2013 on
    /// (and kept in earlier modes), and the separator's trailing space after stays above the
    /// first endnote's space before.
    ///
    /// In compatibility mode 15+ after a multi-column final section, the body columns are
    /// balanced above the endnotes, the separator starts in column 0 below the longest balanced
    /// body column (or on a new page when the separator and first endnote do not fit), and the
    /// endnote paragraphs balance across the section's columns below the separator.
    pub(super) fn endnotes_flow(&mut self) {
        if !self.has_pending_endnotes() {
            return;
        }
        let balance_columns = self.uses_modern_floating_layout() && self.columns.len() > 1;
        self.section_previous = None;
        if let Some(previous) = self.previous.take() {
            self.advance_space(previous.after);
        }
        self.output.story_parts.current = super::StoryPart::Endnotes;
        self.place_endnote_separator(balance_columns);
        let active = self.active_endnote_notice_room();
        self.endnote_notice = EndnoteNotice {
            active,
            ..EndnoteNotice::default()
        };
        let notes = self.pending_endnotes().to_vec();
        let body_lists = self.numbering.counters().clone();
        if balance_columns {
            self.balanced_endnotes(&notes);
        } else {
            self.flow_endnotes_from(&notes, (0, super::columns::BlockStart::default()));
        }
        self.count_lists_from(&body_lists);
        self.output.flushed_endnotes = self.output.endnotes.len();
        self.endnote = None;
        self.endnote_notice = EndnoteNotice::default();
        self.output.story_parts.current = super::StoryPart::Own;
    }

    /// Places the endnote separator (resetting columns below balanced body columns when
    /// `balance_columns` is set) and prepares column tops for the endnote paragraphs below it.
    fn place_endnote_separator(&mut self, balance_columns: bool) {
        if balance_columns {
            self.paint_column_separators();
            self.clip_column_pictures();
            self.first_column();
        }
        let separator = self.context.endnotes.separator.clone();
        let drop_before = self.after_break || self.drops_leading_break_space();
        if !separator.is_empty() && !self.page_has_no_line() {
            let height = self.measure_endnote_separator(&separator, drop_before);
            let below = self.y + height;
            if below > self.body_end() || !self.first_endnote_fits(below) {
                if balance_columns {
                    self.new_page();
                } else {
                    self.next_column();
                }
            }
        }
        self.after_break = drop_before;
        let saved_grid = (
            self.section.line_pitch.take(),
            self.section.spacing_line_pitch.take(),
            self.section.char_pitch.take(),
            self.section.indent_char_space.take(),
            self.section.char_cells.take(),
        );
        self.blocks(&separator);
        (
            self.section.line_pitch,
            self.section.spacing_line_pitch,
            self.section.char_pitch,
            self.section.indent_char_space,
            self.section.char_cells,
        ) = saved_grid;
        if let Some(previous) = self.previous.take() {
            self.advance_space(previous.after);
        }
        self.after_break = false;
        if balance_columns {
            self.first_column();
        }
    }

    /// Starts the endnote `note`: its mark shows its label, and its lists count through the
    /// endnotes before it, apart from the body.
    fn start_endnote(&mut self, note: &NumberedNote) {
        self.endnote = Some(note.label);
        self.count_lists_from(&note.list_start);
    }

    /// Lets the lists of the text that comes now start with the counters of `start`.
    fn count_lists_from(&mut self, start: &ListCounters) {
        let counters = self.numbering.counters().with_lists_of(start);
        self.numbering.restore_counters(&counters);
    }

    /// Lays out `notes` starting at `(start_note, first_block)`.
    pub(super) fn flow_endnotes_from(
        &mut self,
        notes: &[super::notes::NumberedNote],
        start: (usize, super::columns::BlockStart),
    ) {
        let (start_note, first_block) = start;
        self.endnote_notice.recheck_next = false;
        self.refresh_endnote_notice_room(start_note);
        for (index, note) in notes.iter().enumerate().skip(start_note) {
            let Some(blocks) = self.context.endnotes.by_id.get(&note.id).cloned() else {
                continue;
            };
            self.endnote_notice.index = index;
            if self.endnote_notice.recheck_next {
                self.endnote_notice.recheck_next = false;
                self.refresh_endnote_notice_room(index);
            }
            self.note_endnote_index(index);
            let block_start = if index == start_note {
                first_block
            } else {
                super::columns::BlockStart::default()
            };
            if block_start == super::columns::BlockStart::default() {
                self.start_endnote(note);
            } else {
                self.endnote = Some(note.label);
            }
            self.blocks_from(&blocks, block_start);
        }
        self.endnote = None;
    }
}
