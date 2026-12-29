//! The device's decisions on where the last glyph of a justified line, a line number and the
//! right edge of a right-to-left line land on the device's dots.

use f_office_units::Length;

use super::{ColumnEdges, Device};
use crate::quirks::{AlignedEnds, DeviceAdvance, SpacedLastGlyph};

impl Device {
    /// The last visible glyph of a filled justified line, `last`, when the device can move it
    /// from its steps' place: under `AlignedEnds::OnDots` or
    /// `SpacedLastGlyph::EdgeLimit`. `None` when neither rule moves it.
    #[must_use]
    pub fn last_glyph_to_move<T>(self, last: Option<T>) -> Option<T> {
        // quirk: AlignedEnds::OnDots (src/quirks.rs)
        // quirk: SpacedLastGlyph::EdgeLimit (src/quirks.rs)
        let moves = self.quirks.aligned_ends == AlignedEnds::OnDots
            || self.quirks.spaced_last_glyph == SpacedLastGlyph::EdgeLimit;
        last.filter(|_| moves)
    }

    /// How far the device draws the last visible glyph of a filled justified line, under
    /// `AlignedEnds::OnDots` after a glyph or `SpacedLastGlyph::EdgeLimit` after stretched
    /// spaces (`after_stretched`), by the place `at` that the steps give the space after it and
    /// the line's right edge `end`, which lies past the dot `edge` that the line counts its
    /// start from ([`Self::justified_end_move`]). Zero under the other variants.
    #[must_use]
    pub fn trailing_space_move(
        self,
        at: impl FnOnce() -> Length,
        (end, edge): (Length, Length),
        after_stretched: bool,
    ) -> Length {
        // quirk: AlignedEnds::OnDots (src/quirks.rs)
        // quirk: SpacedLastGlyph::EdgeLimit (src/quirks.rs)
        let active = if after_stretched {
            self.quirks.spaced_last_glyph == SpacedLastGlyph::EdgeLimit
        } else {
            self.quirks.aligned_ends == AlignedEnds::OnDots
        };
        if !active {
            return Length::ZERO;
        }
        self.justified_end_move(at(), end, edge)
    }

    /// Where a line number starts, `width` wide at the distance `distance` left of a column whose
    /// left edge lies on the dot `left`, and whether its glyphs step alone: under
    /// `DeviceAdvance::ExactAdvances`, at its exact width left of that distance; under
    /// `ExtrasOnTheirOwn`, at the width that its glyphs step on their own left of the column's dot
    /// less the distance rounded to a dot, from `steps`, which gives that dot and that width.
    #[must_use]
    pub fn line_number_start(
        self,
        left: Length,
        (distance, width): (Length, Length),
        steps: impl FnOnce() -> (Length, Length),
    ) -> (Length, bool) {
        // quirk: DeviceAdvance (src/quirks.rs), whose variant the device carries.
        match self.quirks.device_advance {
            DeviceAdvance::ExactAdvances => (left - distance - width, false),
            DeviceAdvance::ExtrasOnTheirOwn => {
                let (column, alone) = steps();
                (column - self.snap(distance) - alone, true)
            }
        }
    }

    /// Snaps `right` and `inset` on their own under `RightToLeftLineEdge::FromColumnRight`.
    fn right_to_left_snapped(self, right: Length, inset: Length) -> (Length, Length) {
        // quirk: RightToLeftLineEdge::FromColumnRight (src/quirks.rs)
        (
            self.snap(self.line_start(right)),
            self.snap(self.line_start(inset)),
        )
    }

    /// The dot of the right edge of the space of a start-aligned right-to-left line whose start
    /// at its indent lies on the dot `start`, in a space `width` wide, in a column whose exact
    /// left edge is `column_left`: under `RightToLeftLineEdge::FromColumnRight`, the dot of the
    /// `column`'s right edge less the dot of the space's distance from it; else, and without a
    /// column, the edge of a right-aligned line ([`Self::aligned_edge`]).
    #[must_use]
    pub fn right_to_left_edge(
        self,
        (start, width): (Length, Length),
        column: Option<ColumnEdges>,
        column_left: Length,
    ) -> Length {
        if let Some(column) = column {
            let (right, inset) =
                self.right_to_left_snapped(column_left + column.width, column.inset);
            return right - inset;
        }
        self.aligned_edge((start, width), column)
    }

    /// The dot of the far (visual left) edge of the space of a justified right-to-left line whose
    /// start at its indent lies on the dot `start`, in a space `width` wide, in a column whose
    /// exact left edge is `column_left`: under `RightToLeftLineEdge::FromColumnRight`, the dot of
    /// the `column`'s right edge less the dot of the far edge's distance from it
    /// (`column.inset + width`); else, and without a column, `start`.
    #[must_use]
    pub fn right_to_left_far_edge(
        self,
        (start, width): (Length, Length),
        column: Option<ColumnEdges>,
        column_left: Length,
    ) -> Length {
        if let Some(column) = column {
            let (right, reach) =
                self.right_to_left_snapped(column_left + column.width, column.inset + width);
            return right - reach;
        }
        start
    }

    /// The dot of a tab stop at the visual right edge of a right-to-left stretch whose exact
    /// shifted place is `read`, given `anchor = Some((column_right, x_shift))` where `column_right`
    /// is the column's exact right edge and `x_shift` is how far the line's drawn start `origin.x`
    /// moved from its unshifted exact start (`column_left + origin.start + offset`). Under
    /// `RightToLeftLineEdge::FromColumnRight`, snaps `column_right` and the tab stop's exact
    /// distance from it (`column_right - (read - x_shift)`) independently as line starts; falls
    /// back to `self.snap(read)` otherwise.
    #[must_use]
    pub fn right_to_left_tab_stop(self, read: Length, anchor: Option<(Length, Length)>) -> Length {
        if let Some((column_right, x_shift)) = anchor {
            let (right, tab_inset) =
                self.right_to_left_snapped(column_right, column_right - (read - x_shift));
            return right - tab_inset;
        }
        self.snap(read)
    }

    /// How far a last right-to-left line's exact start shifts when its `inset` from the column's
    /// right edge snaps on its own under `RightToLeftLineEdge::FromColumnRight`.
    #[must_use]
    pub fn right_to_left_inset_shift(self, inset: Length) -> Length {
        let (_, snapped) = self.right_to_left_snapped(Length::ZERO, inset);
        inset - snapped
    }
}

#[cfg(test)]
mod tests {
    use f_office_units::Length;

    use crate::grid::Device;
    use crate::quirks::{LineStartHalves, RightToLeftLineEdge};

    #[test]
    fn snaps_right_to_left_last_line_inset_under_from_column_right() {
        let mut device = Device::per_inch(600).unwrap();
        device.quirks.right_to_left_line_edge = RightToLeftLineEdge::FromColumnRight;
        device.quirks.line_start_halves = LineStartHalves::FixedPoint;
        let dot = device.dots(1);

        // Zero inset produces zero shift.
        assert_eq!(device.right_to_left_inset_shift(Length::ZERO), Length::ZERO);
        // 721 twips = 300.417 dots -> snaps down to 300 dots, shifting +0.417 dots right.
        let inset_721 = Length::from_twips(721).unwrap();
        assert_eq!(
            device.right_to_left_inset_shift(inset_721),
            inset_721 - dot * 300
        );
        // 726 twips = 302.5 dots -> fixed-point points snap to 303 dots, shifting -0.5 dots.
        let inset_726 = Length::from_twips(726).unwrap();
        assert_eq!(
            device.right_to_left_inset_shift(inset_726),
            inset_726 - dot * 303
        );
    }

    #[test]
    fn right_to_left_far_edge_snaps_from_column_right() {
        use crate::grid::ColumnEdges;

        let mut device = Device::per_inch(600).unwrap();
        device.quirks.right_to_left_line_edge = RightToLeftLineEdge::FromColumnRight;
        device.quirks.line_start_halves = LineStartHalves::FixedPoint;
        let dot = device.dots(1);
        let ml = Length::from_twips(1440).unwrap();

        // A4 (colW = 9026 twips, colR = 10466 -> 4361d), ind_l = 0, ind_r = 241:
        // snap(ml + ind_r) = 700d, whereas snap(colR) - snap(colW - ind_r) = 4361 - 3660 = 701d.
        let col_a4 = ColumnEdges {
            left: device.snap(ml),
            width: Length::from_twips(9026).unwrap(),
            inset: Length::ZERO,
        };
        let w_a4 = Length::from_twips(9026 - 241).unwrap();
        let start_a4 = device.snap(ml + Length::from_twips(241).unwrap());
        assert_eq!(start_a4, dot * 700);
        assert_eq!(
            device.right_to_left_far_edge((start_a4, w_a4), Some(col_a4), ml),
            dot * 701
        );

        // pgW = 11907 (colW = 9027 twips, colR = 10467 -> 4361d), ind_l = 0, ind_r = 244:
        // snap(ml + ind_r) = 702d, whereas snap(colR) - snap(colW - ind_r) = 4361 - 3660 = 701d.
        let col_11907 = ColumnEdges {
            left: device.snap(ml),
            width: Length::from_twips(9027).unwrap(),
            inset: Length::ZERO,
        };
        let w_11907 = Length::from_twips(9027 - 244).unwrap();
        let start_11907 = device.snap(ml + Length::from_twips(244).unwrap());
        assert_eq!(start_11907, dot * 702);
        assert_eq!(
            device.right_to_left_far_edge((start_11907, w_11907), Some(col_11907), ml),
            dot * 701
        );
    }

    #[test]
    fn right_to_left_tab_stop_snaps_from_column_right_and_ignores_x_shift() {
        let mut device = Device::per_inch(600).unwrap();
        device.quirks.right_to_left_line_edge = RightToLeftLineEdge::FromColumnRight;
        device.quirks.line_start_halves = LineStartHalves::FixedPoint;
        let dot = device.dots(1);

        // A4 column right = 10,466 twips (4,360.833d -> 4,361d); tab stop 721 twips from right
        // (300.417d -> 300d): independent snaps give 4,361 - 300 = 4,061d, whereas single snap of
        // 10,466 - 721 = 9,745 twips (4,060.417d) gives 4,060d.
        let col_right = Length::from_twips(10_466).unwrap();
        let exact_tab = col_right - Length::from_twips(721).unwrap();
        assert_eq!(device.snap(exact_tab), dot * 4060);
        // Any `aligned_start` x_shift (+1d, -1d, +0.5d) cancels out before snapping from col_right.
        for x_shift in [Length::ZERO, dot, -dot, Length::from_units(dot.units() / 2)] {
            assert_eq!(
                device.right_to_left_tab_stop(exact_tab + x_shift, Some((col_right, x_shift))),
                dot * 4061
            );
        }
        // Without an anchor, falls back to `device.snap(read)`.
        assert_eq!(device.right_to_left_tab_stop(exact_tab, None), dot * 4060);
    }
}
