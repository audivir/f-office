//! The places of a page's balloons, from the top down: each balloon starts at the top of its
//! anchor's line or below the balloon above it, and the text of the last one ends at the page's
//! bottom margin at the lowest. A stack that would end lower moves up, each balloon as far as
//! the ones below it push it; a stack that does not fit between the page's margins even so
//! starts at the top margin, and keeps of each balloon from the top down as many of its lines
//! as leave the balloons below it their first line each, one line at the least.

use f_office_units::Length;

/// One balloon of a page: the top of its anchor's line, and the bottom of each of its lines of
/// text below the top of its first line, from the top down.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Need {
    pub(super) anchor: Length,
    pub(super) lines: Vec<Length>,
}

impl Need {
    /// The height of the text of the first `lines` lines.
    fn text(&self, lines: usize) -> Length {
        lines
            .checked_sub(1)
            .and_then(|last| self.lines.get(last))
            .copied()
            .unwrap_or(Length::ZERO)
    }

    /// The number of lines that a balloon keeps at the least: its first line, or none for a
    /// balloon without lines.
    fn fewest(&self) -> usize {
        self.lines.len().min(1)
    }
}

/// The room of a page's balloons: the highest top of a balloon, at the page's top margin, the
/// lowest bottom of their text, at its bottom margin, the room from a balloon's top to the top
/// of its text and from the bottom of its text to its own bottom, and the room from a balloon's
/// bottom to the top of the balloon below it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Room {
    pub(super) top: Length,
    pub(super) bottom: Length,
    pub(super) above: Length,
    pub(super) below: Length,
    pub(super) gap: Length,
}

impl Room {
    /// The height of a balloon whose text is `text` high.
    fn height(self, text: Length) -> Length {
        self.above + text + self.below
    }
}

/// Where a balloon goes: its top, and the number of its lines that it shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Place {
    pub(super) top: Length,
    pub(super) lines: usize,
}

/// The places of the balloons `needs` of a page, from the top down, in `room`.
pub(super) fn stack(needs: &[Need], room: Room) -> Vec<Place> {
    let mut tops = Vec::with_capacity(needs.len());
    let mut end: Option<Length> = None;
    for need in needs {
        let top = end.map_or(need.anchor, |end| need.anchor.max(end + room.gap));
        end = Some(top + room.height(need.text(need.lines.len())));
        tops.push(top);
    }
    let whole = |tops: &[Length]| {
        (tops.iter().zip(needs))
            .map(|(&top, need)| Place {
                top,
                lines: need.lines.len(),
            })
            .collect()
    };
    let fits = (tops.last().zip(needs.last()))
        .is_none_or(|(&top, need)| top + room.above + need.text(need.lines.len()) <= room.bottom);
    if fits {
        return whole(&tops);
    }
    // The stack moves up from the bottom margin, each balloon as far as the one below it
    // pushes it.
    let mut below: Option<Length> = None;
    for (top, need) in tops.iter_mut().zip(needs).rev() {
        let text_bottom = below.map_or(room.bottom, |below| below - room.gap - room.below);
        *top = (*top).min(text_bottom - need.text(need.lines.len()) - room.above);
        below = Some(*top);
    }
    if tops.first().is_none_or(|&top| top >= room.top) {
        return whole(&tops);
    }
    cut(needs, room)
}

/// The places of the balloons `needs` that do not fit between the margins of `room` whole:
/// from its top margin down, each balloon with as many of its lines as leave each balloon below
/// it its first line, and one line at the least.
fn cut(needs: &[Need], room: Room) -> Vec<Place> {
    // The room that the balloons below each one take at the least.
    let mut rest = vec![Length::ZERO; needs.len()];
    let mut taken = Length::ZERO;
    for (slot, need) in rest.iter_mut().zip(needs).rev() {
        *slot = taken;
        taken += room.gap + room.height(need.text(need.fewest()));
    }
    let mut top = room.top;
    let mut places = Vec::with_capacity(needs.len());
    for (need, &rest) in needs.iter().zip(&rest) {
        let lowest = room.bottom - rest;
        let fitting = (need.lines.iter())
            .take_while(|&&bottom| top + room.above + bottom <= lowest)
            .count();
        let lines = fitting.max(need.fewest());
        places.push(Place { top, lines });
        top += room.height(need.text(lines)) + room.gap;
    }
    places
}

#[cfg(test)]
mod tests {
    use f_office_units::Length;

    use super::{Need, Place, Room, stack};

    /// The length of one point.
    const POINT: i64 = 25_400;

    fn pt(points: i64) -> Length {
        Length::from_units(points * POINT)
    }

    /// A page whose balloons may lie from 72 pt to 720 pt, 2 pt from a balloon's top or bottom
    /// to its text, 1 pt apart.
    fn room() -> Room {
        Room {
            top: pt(72),
            bottom: pt(720),
            above: pt(2),
            below: pt(2),
            gap: pt(1),
        }
    }

    /// A balloon anchored at `anchor` pt with `lines` lines of 10 pt.
    fn need(anchor: i64, lines: i64) -> Need {
        Need {
            anchor: pt(anchor),
            lines: (1..=lines).map(|line| pt(10 * line)).collect(),
        }
    }

    fn places(found: &[Place]) -> Vec<(i64, usize)> {
        found
            .iter()
            .map(|place| (place.top.units() / POINT, place.lines))
            .collect()
    }

    #[test]
    fn a_stack_that_fits_starts_each_balloon_at_its_anchor_or_below_the_one_above() {
        let found = stack(&[need(100, 3), need(110, 2), need(400, 1)], room());
        assert_eq!(places(&found), [(100, 3), (135, 2), (400, 1)]);
    }

    #[test]
    fn a_stack_that_ends_below_the_bottom_margin_moves_up_as_far_as_it_is_pushed() {
        // Without the rule the last two balloons end at 734 and 789 pt. With it the last text
        // ends at the bottom margin, the balloon above it moves up 1 pt above it, and the
        // first balloon stays at its anchor.
        let found = stack(&[need(100, 1), need(700, 3), need(710, 5)], room());
        assert_eq!(places(&found), [(100, 1), (633, 3), (668, 5)]);
    }

    #[test]
    fn a_stack_taller_than_the_page_keeps_whole_balloons_from_the_top_and_cuts_the_rest() {
        // 20 balloons of 5 lines, 55 pt each with the gap, need 1,100 pt; the 648 pt between
        // the margins hold 8 whole ones, then one of 4 lines, then 11 of one line each.
        let needs: Vec<Need> = (0..20).map(|index| need(72 + 13 * index, 5)).collect();
        let found = places(&stack(&needs, room()));
        assert_eq!(found.iter().filter(|(_, lines)| *lines == 5).count(), 8);
        assert_eq!(found.get(8), Some(&(512, 4)));
        assert!(found.iter().skip(9).all(|&(_, lines)| lines == 1));
        let (top, lines) = *found.last().unwrap();
        assert_eq!(lines, 1);
        assert!(top + 2 + 10 <= 720, "{found:?}");
    }

    #[test]
    fn one_balloon_taller_than_the_page_keeps_the_lines_above_the_bottom_margin() {
        let found = stack(&[need(72, 80)], room());
        assert_eq!(places(&found), [(72, 64)]);
    }

    #[test]
    fn a_page_without_balloons_has_no_places() {
        assert_eq!(stack(&[], room()), []);
    }
}
