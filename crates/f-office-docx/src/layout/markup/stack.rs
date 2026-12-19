//! The places of a page's balloons, from the top down: each balloon starts at the top of its
//! anchor's line or below the balloon above it, and the text of the last one ends at the page's
//! bottom margin at the lowest. A stack that would end lower moves up, each balloon as far as
//! the ones below it push it. A stack taller than the room between the page's margins shows only
//! a part of the text of some balloons: each balloon keeps at most the largest number of lines
//! at which all of them fit, and then, from the top down, each takes back as many of its other
//! lines as still fit.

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

    /// The height that a stack of balloons may take from the top of its first balloon to the
    /// bottom of its last one.
    fn span(self) -> Length {
        self.bottom + self.below - self.top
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
    let lines = shown_lines(needs, room);
    let mut tops = Vec::with_capacity(needs.len());
    let mut end: Option<Length> = None;
    for (need, &count) in needs.iter().zip(&lines) {
        let top = end.map_or(need.anchor, |end| need.anchor.max(end + room.gap));
        end = Some(top + room.height(need.text(count)));
        tops.push(top);
    }
    // A stack whose last text ends below the bottom margin moves up from it, each balloon as
    // far as the one below it pushes it.
    let mut below: Option<Length> = None;
    for ((top, need), &count) in tops.iter_mut().zip(needs).zip(&lines).rev() {
        let text_bottom = below.map_or(room.bottom, |below| below - room.gap - room.below);
        *top = (*top).min(text_bottom - need.text(count) - room.above);
        below = Some(*top);
    }
    (tops.into_iter().zip(lines))
        .map(|(top, lines)| Place { top, lines })
        .collect()
}

/// The number of lines that each of the balloons `needs` shows in `room`: all of them where
/// the whole balloons fit between the margins; else, at most the largest number of lines at
/// which all balloons fit, one at the least, and from the top down, as many more of each
/// balloon's lines as still fit.
fn shown_lines(needs: &[Need], room: Room) -> Vec<usize> {
    let whole: Vec<usize> = needs.iter().map(|need| need.lines.len()).collect();
    if height(needs.iter().zip(whole.iter().copied()), room) <= room.span() {
        return whole;
    }
    let capped = |cap: usize| {
        needs
            .iter()
            .map(move |need| (need, need.lines.len().min(cap)))
    };
    let most = whole.iter().copied().max().unwrap_or(0);
    let cap = (1..most)
        .rev()
        .find(|&cap| height(capped(cap), room) <= room.span())
        .unwrap_or(1);
    let mut lines: Vec<usize> = capped(cap).map(|(_, count)| count).collect();
    let mut spare = room.span() - height(capped(cap), room);
    for (count, need) in lines.iter_mut().zip(needs) {
        let shown = need.text(*count);
        let more = (*count..need.lines.len())
            .take_while(|&more| need.text(more + 1) - shown <= spare)
            .count();
        spare -= need.text(*count + more) - shown;
        *count += more;
    }
    lines
}

/// The height of a stack of balloons, each with the number of its lines that `counts` gives,
/// from the top of the first to the bottom of the last, in `room`.
fn height<'a>(counts: impl Iterator<Item = (&'a Need, usize)>, room: Room) -> Length {
    let mut height = Length::ZERO;
    let mut gap = Length::ZERO;
    for (need, count) in counts {
        height += gap + room.height(need.text(count));
        gap = room.gap;
    }
    height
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
    fn a_stack_taller_than_the_page_keeps_whole_balloons_from_the_top_over_the_rest_cut_alike() {
        // 20 balloons of 5 lines, 54 pt high each, need 1,099 pt with the gaps, and 650 pt
        // hold them from the top margin to the bottom of the last one. At 2 lines each they
        // take 499 pt; the 151 pt left give the first 5 balloons their other 3 lines each.
        let needs: Vec<Need> = (0..20).map(|index| need(72 + 13 * index, 5)).collect();
        let found = places(&stack(&needs, room()));
        let lines: Vec<usize> = found.iter().map(|&(_, lines)| lines).collect();
        assert_eq!(lines, [[5; 5].as_slice(), &[2; 15]].concat());
        assert_eq!(found.first(), Some(&(72, 5)));
        let (top, _) = *found.last().unwrap();
        assert_eq!(top + 2 + 20, 719, "{found:?}");
    }

    #[test]
    fn a_cut_stack_of_low_anchors_moves_up_to_end_at_the_bottom_margin() {
        // 16 balloons of 5 lines fit at 3 lines each in 559 pt; the 91 pt left give the first
        // 4 balloons their other 2 lines and the fifth 1 more. The stack starts at its first
        // anchor, 400 pt, and moves up until its last text ends at the bottom margin, so that
        // it starts below the top margin.
        let needs: Vec<Need> = (0..16).map(|index| need(400 + 13 * index, 5)).collect();
        let found = places(&stack(&needs, room()));
        let lines: Vec<usize> = found.iter().map(|&(_, lines)| lines).collect();
        assert_eq!(lines, [[5; 4].as_slice(), &[4], &[3; 11]].concat());
        assert_eq!(found.first(), Some(&(73, 5)));
        let (top, _) = *found.last().unwrap();
        assert_eq!(top + 2 + 30, 720, "{found:?}");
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
