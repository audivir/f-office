//! The edges of the fills and lines of runs that meet inside a split cluster: a cluster whose
//! characters lie in more than one run, which the run of its first character draws.
//!
//! On the device, the cluster's width is its whole dots from the place of its glyph furthest
//! left to the place of the glyph right after it, so an edge inside the cluster is known only
//! once the line has placed that glyph. Until then, the runs whose fills and lines end inside
//! the cluster wait, in their order from the left, and the edge keeps the count of the
//! cluster's characters before it.
//!
//! quirk: `LetterJoins::DrawingDifferences` (src/quirks.rs)

use f_office_units::Length;

use super::RunBuilder;
use crate::grid::{Device, Rounding};
use crate::text::{Glyph, ShapedBreak, SplitGlyph, SplitPart};

/// An edge of a run's fills and lines that lies inside a split cluster.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SplitEdge {
    /// The edge after the cluster's first characters, in the order of reading, of this count,
    /// while the cluster's width on the device is not known.
    After(u16),
    /// The edge's place.
    At(Length),
}

impl SplitEdge {
    /// The place of `edge`, or `or` when there is no edge or its place is not known.
    pub(super) const fn or(edge: Option<Self>, or: Length) -> Length {
        match edge {
            Some(Self::At(at)) => at,
            Some(Self::After(_)) | None => or,
        }
    }

    /// The left and the right edge of a run that holds the characters `part` of a split
    /// cluster and no glyph of it: the edges before its first and after its last character of
    /// the cluster, the first on the left on text that reads from the left.
    const fn of_part(part: SplitPart, right_to_left: bool) -> (Option<Self>, Option<Self>) {
        let (before, after) = (Self::After(part.from), Self::After(part.to));
        if right_to_left {
            (Some(after), Some(before))
        } else {
            (Some(before), Some(after))
        }
    }
}

/// The whole dots, of `width` dots of a cluster of `chars` characters on the device, that its
/// first `before` characters take: each character takes the width divided by the count of
/// characters, rounded down, and the first character also takes what the division leaves.
fn dots_before(chars: u16, width: i64, before: u16) -> i64 {
    let (chars, before) = (i64::from(chars.max(1)), i64::from(before.min(chars)));
    let width = width.max(0);
    if before == 0 {
        0
    } else {
        before * (width / chars) + width % chars
    }
}

/// The cluster that a line draws now, from its glyph furthest left.
#[derive(Clone, Copy, Debug)]
struct Cluster {
    /// The place of its glyph furthest left.
    at: Length,
    /// The right end, on the device, of its glyphs.
    end: Length,
    /// The count of its characters and whether it reads from the right, when it is a split
    /// cluster.
    split: Option<(u16, bool)>,
}

/// What the drawing of a line keeps of the split clusters that it draws.
#[derive(Default)]
pub(super) struct SplitRuns {
    /// The cluster that the line draws now.
    cluster: Option<Cluster>,
    /// Whether the glyph placed last, other than one that only carries its run's fills and
    /// lines, lies in text that reads from the right, and whether it starts its cluster in the
    /// order of reading.
    last: Option<(bool, bool)>,
    /// The characters of a split cluster that the run of the glyph placed last holds.
    last_part: Option<SplitPart>,
    /// The runs, from the left, that wait until the place after the split cluster is known.
    held: Vec<RunBuilder>,
    /// The left edge of the run that comes next, where its border with the run before lies
    /// inside a split cluster.
    next_left: Option<SplitEdge>,
}

impl SplitRuns {
    /// Ends `run` before `glyph`, which lies in text that reads from the right when
    /// `right_to_left`, and gives it back to be drawn, unless it waits: where the run border
    /// lies inside a split cluster, the run's right edge and the next run's left edge lie after
    /// the cluster's characters up to the border; and a run with an edge whose place is not
    /// known, or a run after one that waits, waits.
    pub(super) fn end(
        &mut self,
        mut run: RunBuilder,
        (glyph, right_to_left): (&Glyph, bool),
    ) -> Option<RunBuilder> {
        // The run earlier in the order of reading holds the cluster's first characters.
        let earlier = match self.last {
            Some((true, _)) if right_to_left => glyph.split.map(SplitGlyph::part),
            Some((false, _)) if !right_to_left => self.last_part,
            _ => None,
        };
        if let Some(part) = earlier.filter(|part| part.goes_on()) {
            run.split.1 = Some(SplitEdge::After(part.to));
            self.next_left = Some(SplitEdge::After(part.to));
        }
        if run.waits() || !self.held.is_empty() {
            self.held.push(run);
            None
        } else {
            Some(run)
        }
    }

    /// The left edge of a run that starts now, where it starts inside a split cluster.
    pub(super) const fn take_left(&mut self) -> Option<SplitEdge> {
        self.next_left.take()
    }

    /// Notes `glyph`, which lies in text that reads from the right when `right_to_left`, at
    /// its place `at` with its advance `advance`, where `run` is the run that it joins: when
    /// the glyph lies right after a split cluster, the edges inside the cluster take their
    /// places, and the runs that waited come back to be drawn. A glyph that only carries the
    /// fills and lines of a run inside a split cluster gives the run its edges there.
    pub(super) fn placed(
        &mut self,
        device: &Device,
        (glyph, right_to_left): (&Glyph, bool),
        (at, advance): (Length, Length),
        run: Option<&mut RunBuilder>,
    ) -> Vec<RunBuilder> {
        self.last_part = glyph.split.map(SplitGlyph::part);
        if let Some(SplitGlyph::MarksOnly(part)) = glyph.split {
            if let Some(run) = run {
                run.split = SplitEdge::of_part(part, right_to_left);
            }
            return Vec::new();
        }
        let starts = glyph.shaped_break != ShapedBreak::Continuation;
        let begins = self.begins_cluster(right_to_left, starts);
        self.last = Some((right_to_left, starts));
        let drawn = if begins {
            let drawn = self.settle(device, at, run);
            self.cluster = Some(Cluster {
                at,
                end: at + advance,
                split: None,
            });
            drawn
        } else {
            if let Some(cluster) = &mut self.cluster {
                cluster.end = cluster.end.max(at + advance);
            }
            Vec::new()
        };
        if let (Some(cluster), Some(part)) = (&mut self.cluster, self.last_part) {
            cluster.split = Some((part.chars, right_to_left));
        }
        drawn
    }

    /// Whether the glyph placed now, which lies in text that reads from the right when
    /// `right_to_left` and starts its cluster in the order of reading when `starts`, is the
    /// glyph furthest left of its cluster: on text that reads from the left, the glyph that
    /// starts the cluster or the first glyph after text that reads from the right; on text that
    /// reads from the right, whose clusters lie from the right, the first glyph after a glyph
    /// that starts its cluster or after text that reads from the left.
    const fn begins_cluster(&self, right_to_left: bool, starts: bool) -> bool {
        match (right_to_left, self.last) {
            (true, None) | (false, Some((true, _))) => true,
            (true, Some((rtl, started))) => !rtl || started,
            (false, _) => starts,
        }
    }

    /// Ends the line's split clusters where the line or its text ends, before `run`: the edges
    /// inside the cluster drawn last take their places from the cluster's end on the device,
    /// and the runs that waited come back to be drawn.
    pub(super) fn end_text(
        &mut self,
        device: &Device,
        run: Option<&mut RunBuilder>,
    ) -> Vec<RunBuilder> {
        let after = self.cluster.map(|cluster| device.snap(cluster.end));
        let drawn = after.map_or_else(Vec::new, |after| self.settle(device, after, run));
        *self = Self {
            held: drawn,
            ..Self::default()
        };
        std::mem::take(&mut self.held)
    }

    /// Gives the edges inside the cluster drawn now their places, where `after` is the place
    /// after the cluster, when it is a split cluster, in the runs that wait, in `run` and in
    /// the next run's left edge, and gives back the runs that waited.
    fn settle(
        &mut self,
        device: &Device,
        after: Length,
        run: Option<&mut RunBuilder>,
    ) -> Vec<RunBuilder> {
        let Some(Cluster {
            at,
            split: Some((chars, right_to_left)),
            ..
        }) = self.cluster
        else {
            return Vec::new();
        };
        let width = device.count(after - at, Rounding::HalfUp);
        let place = |edge: SplitEdge| match edge {
            SplitEdge::After(before) => {
                let dots = device.dots(dots_before(chars, width, before));
                SplitEdge::At(if right_to_left {
                    after - dots
                } else {
                    at + dots
                })
            }
            SplitEdge::At(_) => edge,
        };
        for held in self.held.iter_mut().chain(run) {
            held.split = (held.split.0.map(place), held.split.1.map(place));
        }
        self.next_left = self.next_left.map(place);
        std::mem::take(&mut self.held)
    }
}

#[cfg(test)]
mod tests {
    use super::dots_before;

    #[test]
    fn the_first_character_of_a_cluster_takes_the_dots_that_the_division_leaves() {
        // 73 dots over 3 characters: 25, 24 and 24.
        assert_eq!(
            [0, 1, 2, 3].map(|before| dots_before(3, 73, before)),
            [0, 25, 49, 73]
        );
        // 56 dots over 3 characters: 20, 18 and 18.
        assert_eq!(
            [0, 1, 2, 3].map(|before| dots_before(3, 56, before)),
            [0, 20, 38, 56]
        );
        assert_eq!(dots_before(2, 101, 1), 51);
    }
}
