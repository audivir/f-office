//! A footnote that goes on to the next page: when a footnote has no room whole on the page
//! of its reference, its lines up to an allowed break stay there, the body of the page ends
//! at the line of the reference, and the rest stands at the foot of the next page. Below mode
//! 15 (`NOTES_OF_LINE_TOGETHER_MODE`) a later footnote of the line may keep none of its lines,
//! and the footnotes of the line after it go on whole.

use f_office_units::Length;

use crate::body::{Block, Paragraph};
use crate::lines::{Line, NoteNumber};
use crate::params::WIDOW_LINES;
use crate::props::ParaProps;
use crate::text::FaceIndex;

use super::super::line::height::LineBox;
use super::super::{Layout, PlacedLine};
use super::Separator;

/// The first lines of a footnote that stay on the page of its reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) struct Part {
    /// The footnote's number.
    pub(super) number: NoteNumber,
    /// How many of its lines stay: none for a footnote that goes on whole, below mode 15.
    pub(super) lines: usize,
    /// The height of the kept lines on this page (including trailing paragraph `after` at a
    /// paragraph boundary).
    pub(super) kept: Length,
    /// The height of the rest.
    pub(super) rest: Length,
    /// The trailing space after of the last kept paragraph on this page that a bringing line
    /// below `NOTE_WHOLE_ROOM_MODE` may overlap (zero from that mode or on a mid-paragraph split).
    pub(in super::super) slack: Length,
    /// How many lines of the body paragraph still stay on the page below the line of the
    /// reference, because widow control binds them to it.
    pub(super) bound: usize,
    /// How many footnotes of the line after it go on to the next page whole, below its rest:
    /// none from mode 15.
    pub(super) carried: usize,
}

/// The footnotes among the footnotes `page` of a page that go on to the next page whole with
/// the rest of `part`: the footnotes after it that it carries.
pub(super) fn carried_with(page: &[NoteNumber], part: Part) -> &[NoteNumber] {
    following(page, part.number, part.carried)
}

/// The `count` footnotes after the footnote `number` among the footnotes `page`, or as many as
/// there are; none when `page` does not hold `number`.
pub(super) fn following(page: &[NoteNumber], number: NoteNumber, count: usize) -> &[NoteNumber] {
    let start = page
        .iter()
        .position(|n| *n == number)
        .map_or(page.len(), |at| at + 1);
    let end = start.saturating_add(count).min(page.len());
    page.get(start..end).unwrap_or_default()
}

/// The room that the lines after a line with a reference need on its page, when widow
/// control binds them to that line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Reserve {
    /// The index of the line with the reference in its paragraph.
    index: usize,
    /// The number of lines bound to it.
    lines: usize,
    /// Their height.
    height: Length,
}

/// A place where a footnote may break between two pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Break {
    /// The lines before it.
    pub(super) lines: usize,
    /// Their height, including the last kept paragraph's space after at a paragraph boundary.
    pub(super) height: Length,
    /// The trailing space after included in `height` at a paragraph boundary (zero mid-paragraph).
    pub(super) after: Length,
    /// The height of the lines after it.
    pub(super) rest: Length,
}

/// What a line does at the foot of its page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum Foot {
    /// It has room, with its footnotes whole.
    Stays,
    /// It stays with a part of one of its footnotes, which makes the footnotes of the line this
    /// high: of its last footnote, or below mode 15 of the first without room whole, whose
    /// part may have no line, and after which the footnotes of the line go on whole.
    Splits(Length, Part),
    /// It goes to the next column or page.
    Leaves,
}

/// The places where a footnote with the line records `lines` may break: after each line but
/// the last, respecting `keepLines` and widow control (`paras` holds `(widow_control,
/// keep_lines, after)` per paragraph). A break at a paragraph boundary retains that paragraph's
/// `after` spacing in `Break::height`. `total` is the footnote's height.
fn breaks_of(lines: &[PlacedLine], paras: &[(bool, bool, Length)], total: Length) -> Vec<Break> {
    let mut out = Vec::new();
    let mut paragraph = 0;
    for (at, pair) in lines.windows(2).enumerate() {
        let [line, next] = pair else { continue };
        if line.index == 0 && at > 0 {
            paragraph += 1;
        }
        let after = lines.get(at + 1..).unwrap_or_default();
        let left = after.iter().position(|l| l.last).map_or(0, |i| i + 1);
        let kept = line.index + 1;
        let (widow, keep_lines, para_after) =
            paras
                .get(paragraph)
                .copied()
                .unwrap_or((true, false, Length::ZERO));
        if line.last || (!keep_lines && (!widow || (kept >= WIDOW_LINES && left >= WIDOW_LINES))) {
            let boundary_after = if line.last { para_after } else { Length::ZERO };
            out.push(Break {
                lines: at + 1,
                height: line.top + line.height + boundary_after,
                after: boundary_after,
                rest: total - next.top,
            });
        }
    }
    out
}

impl Layout<'_> {
    /// Paragraph-level split properties `(widow_control, keep_lines, space_after)` of a
    /// footnote paragraph.
    fn note_para_break(&self, paragraph: &Paragraph) -> (bool, bool, Length) {
        let mut props = self
            .styles
            .paragraph_properties_without_list_level(&paragraph.props, None);
        props.html_auto_spacing = Some(super::super::decisions::html_auto_spacing(
            self.settings,
            &self.context.quirks,
        ));
        let flags = props.flags();
        (flags.widow_control, flags.keep_lines, props.space_after())
    }

    /// The places where the footnote `number` may break between two pages: none for a
    /// footnote that holds a table.
    pub(super) fn note_breaks(&mut self, number: NoteNumber) -> Vec<Break> {
        let Some(story) = self.note_story(number) else {
            return Vec::new();
        };
        let paras: Option<Vec<(bool, bool, Length)>> = story
            .blocks
            .iter()
            .map(|block| match block {
                Block::Paragraph(paragraph) => Some(self.note_para_break(paragraph)),
                Block::Table(_) => None,
            })
            .collect();
        let section = self.note_section();
        let (_, _, lines) = self.placed_note(&section, story, Length::ZERO, number);
        let paragraphs = lines.iter().filter(|line| line.index == 0).count();
        match paras {
            Some(paras) if paras.len() == paragraphs => {
                breaks_of(&lines, &paras, self.note_size(number).0)
            }
            _ => Vec::new(),
        }
    }

    /// Whether a footnote may break on the page being filled. Text columns keep their
    /// footnotes whole, and so does a page that starts with the rest of a footnote.
    fn may_split(&self) -> bool {
        self.column.cell.is_none() && self.may_split_page()
    }

    /// Page-level eligibility for splitting a footnote (shared by body lines and cells of a
    /// splitting or whole table row).
    pub(in super::super) fn may_split_page(&self) -> bool {
        self.columns.len() <= 1
            && self.balance.is_none()
            && self.page_notes.part.is_none()
            && self.page_notes.rest.is_none()
    }

    /// Whether a line at `y` with the box `size` lacks room above footnotes of the height
    /// `room` of which the last goes on to the next page. The part of that footnote stands
    /// below the whole height of the line in every compatibility mode, although below mode
    /// 15 a line above whole footnotes needs only the room of its text. The space `after`
    /// counts where it counts above whole footnotes.
    fn part_lacks_room(&self, y: Length, (size, after): (&LineBox, Length), room: Length) -> bool {
        let notes = self.notes_height() + room;
        let after = if self.fitted_notes(notes) > Length::ZERO {
            after
        } else {
            Length::ZERO
        };
        y + size.height + after > self.page_bottom() - notes
    }

    /// Whether a line at `index` (`last` = last line of its paragraph) in a paragraph with
    /// `widow_control` may defer its first overflowing footnote whole to the next page (a
    /// zero-line continuation split) when the page already holds an earlier footnote and the
    /// compatibility mode takes a line's footnotes in turn (below mode 15).
    pub(in super::super) fn may_defer_first_note(
        &self,
        index: usize,
        last: bool,
        widow_control: bool,
    ) -> bool {
        !self.page_notes.page.is_empty() && (index == 0 || (widow_control && last))
    }

    /// The part of a footnote of `numbers`, the new footnotes of a line, whose kept height
    /// satisfies `fits` (called with the added footnote room after subtracting trailing slack),
    /// and whose rest, with the footnotes that go on whole after it, fits on one page; and the
    /// height that the footnotes of the line then add to the page. From mode 15, the footnote
    /// is the last of `numbers`, below the others whole. Below mode 15, the footnotes take the
    /// room in turn: it is the first without room whole below those before it, its part may
    /// have no line when it is not the first or when `defer_first` allows deferring the first
    /// overflowing footnote, and the footnotes after it go on whole.
    fn split_part_matching(
        &mut self,
        numbers: &[NoteNumber],
        fits: impl Fn(&Self, Length) -> bool,
        defer_first: bool,
    ) -> Option<(Length, Part)> {
        let in_turn = !self.settings.mode_rules.keeps_notes_of_line_together();
        let last_at = numbers.len().checked_sub(1)?;
        let at = if in_turn {
            self.first_without_room(numbers, &fits).unwrap_or(last_at)
        } else {
            last_at
        };
        let (whole, tail) = numbers.split_at(at);
        let (&number, carried) = tail.split_first()?;
        let last = self.page_notes.page.last().copied();
        let space = self.note_after(number, None);
        let separator = if self.page_notes.page.is_empty() {
            self.separator_height(Separator::Normal)
        } else {
            Length::ZERO
        };
        let with = numbers.get(..=at).unwrap_or_default();
        let before = separator + self.notes_span(last, with) - self.note_size(number).0 - space;
        let page = self.page_bottom() - self.page_top(self.output.pages.len());
        let limit = page
            - self.separator_height(Separator::Continuation)
            - space
            - self.notes_span(Some(number), carried);
        let carried = carried.len();
        let notice = self.footnote_notice_height();
        let part = self
            .note_breaks(number)
            .into_iter()
            .rev()
            .filter(|at| at.rest <= limit)
            .find(|at| {
                let slack = self.split_after_slack(at.after, notice);
                fits(self, before + at.height - slack + notice)
            })
            .map(|at| {
                let part = Part {
                    number,
                    lines: at.lines,
                    kept: at.height,
                    rest: at.rest,
                    slack: self.split_after_slack(at.after, notice),
                    bound: 0,
                    carried,
                };
                (before + at.height + notice, part)
            });
        if part.is_some() || !in_turn || (whole.is_empty() && !defer_first) {
            return part;
        }
        let rest = self.note_size(number).0;
        let height = separator + self.notes_span(last, whole) + notice;
        let slack = if notice > Length::ZERO {
            Length::ZERO
        } else {
            self.note_trailing_slack(whole)
        };
        (rest <= limit && fits(self, height - slack)).then_some((
            height,
            Part {
                number,
                lines: 0,
                kept: Length::ZERO,
                rest,
                slack,
                bound: 0,
                carried,
            },
        ))
    }

    /// Trailing `after` slack at a footnote split: zero when a continuation notice follows the
    /// kept footnote lines at the bottom of the page.
    fn split_after_slack(&self, after: Length, notice: Length) -> Length {
        if notice > Length::ZERO {
            Length::ZERO
        } else {
            self.note_after_slack(after)
        }
    }

    /// The index of the first of the footnotes `numbers` of a line that has no room whole
    /// below those before it, which `fits` checks with the height that they add to the page.
    fn first_without_room(
        &mut self,
        numbers: &[NoteNumber],
        fits: &impl Fn(&Self, Length) -> bool,
    ) -> Option<usize> {
        let last = self.page_notes.page.last().copied();
        let separator = if self.page_notes.page.is_empty() {
            self.separator_height(Separator::Normal)
        } else {
            Length::ZERO
        };
        (0..numbers.len()).find(|&at| {
            let with = numbers.get(..=at).unwrap_or_default();
            let height = separator + self.notes_span(last, with) - self.note_trailing_slack(with);
            !fits(self, height)
        })
    }

    /// The largest part of the last footnote of `numbers`, the new footnotes of a line at `y`
    /// with the box `size` and the space `after`, that leaves the line its room, and the
    /// height that the footnotes of the line then add to the page. The lines bound to the
    /// line need `reserve` below it. The rest of the footnote must have room on one page.
    pub(in super::super) fn split_part(
        &mut self,
        numbers: &[NoteNumber],
        (y, size, after): (Length, &LineBox, Length),
        reserve: Length,
        defer_first: bool,
    ) -> Option<(Length, Part)> {
        if !self.may_split() {
            return None;
        }
        self.split_part_matching(
            numbers,
            |layout, room| !layout.part_lacks_room(y + reserve, (size, after), room),
            defer_first,
        )
    }

    /// Like [`Self::split_part`] for a line in a cell of a splitting or whole table row whose
    /// bottom limit is `cur_limit` (already reduced by earlier footnotes on the part/page).
    pub(in super::super) fn split_part_for_limit(
        &mut self,
        numbers: &[NoteNumber],
        line_bottom: Length,
        cur_limit: Length,
        defer_first: bool,
    ) -> Option<(Length, Part)> {
        if !self.may_split_page() {
            return None;
        }
        self.split_part_matching(
            numbers,
            |_, room| line_bottom + room <= cur_limit,
            defer_first,
        )
    }

    /// What a line at the current position does at the foot of its page. `numbers` are its
    /// new footnotes and `room` their height; `index` is the line's index in its paragraph.
    /// Below a footnote that goes on to the next page, only the lines that widow control
    /// binds to the line of the reference stay.
    pub(in super::super) fn foot(
        &mut self,
        (numbers, room): (&[NoteNumber], Length),
        (size, after): (&LineBox, Length),
        index: usize,
        defer_first: bool,
    ) -> Foot {
        if let Some(part) = self.page_notes.part {
            return if part.bound > 0 {
                Foot::Stays
            } else {
                Foot::Leaves
            };
        }
        let slack = self.note_trailing_slack(numbers);
        let reserve = self.reserve_at(index);
        let height = reserve.map_or(Length::ZERO, |r| r.height);
        if !self.lacks_room_at(self.y + height, size, after, room, slack) {
            return Foot::Stays;
        }
        match self.split_part(numbers, (self.y, size, after), height, defer_first) {
            Some((room, part)) => {
                let bound = reserve.map_or(0, |r| r.lines);
                Foot::Splits(room, Part { bound, ..part })
            }
            None => Foot::Leaves,
        }
    }

    /// Records the part of a footnote that stays on the page being filled.
    pub(in super::super) fn keep_part(&mut self, part: Part) {
        self.page_notes.part = Some(part);
    }

    /// Counts a line that stays below a footnote that goes on to the next page.
    pub(in super::super) fn count_bound_line(&mut self) {
        if let Some(part) = self.page_notes.part.as_mut() {
            part.bound = part.bound.saturating_sub(1);
        }
    }

    /// Whether the body of the page being filled has ended at a line whose footnote goes on
    /// to the next page.
    pub(in super::super) fn body_has_ended(&self) -> bool {
        self.page_notes.part.is_some_and(|part| part.bound == 0)
    }

    /// Whether the forecast of a paragraph's lines recorded a footnote that goes on to the
    /// next page, on a page that had none in its footnotes `before` the forecast.
    pub(in super::super) const fn forecast_splits(&self, before: &super::PageNotes) -> bool {
        before.part.is_none() && self.page_notes.part.is_some()
    }

    /// Forgets the lines that the paragraph before bound to a line with a reference.
    pub(in super::super) fn clear_reserve(&mut self) {
        self.page_notes.reserve = None;
    }

    /// The room reserved for the lines that widow control binds to the line `index` of the
    /// paragraph.
    fn reserve_at(&self, index: usize) -> Option<Reserve> {
        self.page_notes.reserve.filter(|r| r.index == index)
    }

    /// The height of the lines that widow control binds to the line `index` of the paragraph.
    pub(in super::super) fn bound_height(&self, index: usize) -> Length {
        self.reserve_at(index).map_or(Length::ZERO, |r| r.height)
    }

    /// The last line of `lines` that brings a new footnote to the page.
    pub(in super::super) fn last_with_note(&mut self, lines: &[Line]) -> Option<usize> {
        lines
            .iter()
            .rposition(|line| !self.new_notes(line).0.is_empty())
    }

    /// Reserves room for the lines that widow control binds to the line with a reference
    /// whose footnote goes on to the next page. `from` is the first line after it among `lines`,
    /// which start at the line `start` of the paragraph, and `first` is the first line without
    /// room. A first line does not stay alone, so the second line stays
    /// with it; a last line does not go alone, so it stays too.
    pub(in super::super) fn reserve_bound_lines(
        &mut self,
        lines: &[Line],
        (props, mark): (&ParaProps, Option<FaceIndex>),
        (start, from, first): (usize, usize, usize),
    ) {
        let count = lines.len();
        let mut end = first;
        if end < WIDOW_LINES {
            end = WIDOW_LINES.min(count);
        }
        if end + 1 == count {
            end = count;
        }
        let bound = lines.get(from..end).unwrap_or_default();
        let height = bound
            .iter()
            .enumerate()
            .map(|(offset, line)| {
                let last = from + offset + 1 == count;
                self.line_box_of(line, (mark, last), props).height
            })
            .sum();
        self.page_notes.reserve = from.checked_sub(1).map(|index| Reserve {
            index: start + index,
            lines: bound.len(),
            height,
        });
    }

    /// Makes the rest of a footnote the first footnote of the next page, below the
    /// continuation separator, and the footnotes `carried` that go on whole with it the next
    /// ones.
    pub(in super::super) fn carry_note_rest(&mut self, part: Part, carried: &[NoteNumber]) {
        let height = self.separator_height(Separator::Continuation)
            + part.rest
            + self.note_after(part.number, None)
            + self.notes_span(Some(part.number), carried);
        let mut page = vec![part.number];
        page.extend_from_slice(carried);
        self.page_notes.page = page;
        self.page_notes.rest = Some(super::Rest {
            number: part.number,
            from: part.lines,
            carried: carried.len(),
        });
        self.page_notes.height = height;
    }

    /// Whether the rest of a footnote waits for a page.
    pub(in super::super) fn rest_waits(&self) -> bool {
        self.page_notes.rest.is_some()
    }
}
