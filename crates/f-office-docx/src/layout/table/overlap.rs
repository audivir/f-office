//! Floating tables of the body that move off the earlier floating tables of their page, where
//! one of two tables may not overlap the other (`w:tblOverlap w:val="never"`).

use f_office_units::Length;

use super::{Shape, TableGrid};
use crate::layout::Layout;
use crate::layout::floating::{BodyTable, Square, SquareKind};
use crate::params::FLOATING_TABLE_LEAST_DISTANCE;
use crate::props::{Align, Anchor};
use crate::table::TablePlacement;

/// A floating table's box with its distances from the text, on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Bounds {
    left: Length,
    right: Length,
    top: Length,
    bottom: Length,
}

impl Bounds {
    /// The box of a wrap.
    const fn of(square: &Square) -> Self {
        Self {
            left: square.left,
            right: square.right,
            top: square.top,
            bottom: square.bottom,
        }
    }

    /// Whether the two boxes overlap.
    fn overlaps(self, other: Self) -> bool {
        self.across(other) && self.top < other.bottom && other.top < self.bottom
    }

    /// Whether the two boxes overlap across the page.
    fn across(self, other: Self) -> bool {
        self.left < other.right && other.left < self.right
    }

    /// The same box with its left edge at `left`.
    fn at_left(self, left: Length) -> Self {
        Self {
            left,
            right: left + self.right - self.left,
            ..self
        }
    }

    /// The same box with its top edge at `top`.
    fn at_top(self, top: Length) -> Self {
        Self {
            top,
            bottom: top + self.bottom - self.top,
            ..self
        }
    }
}

/// What a table that moves off the earlier tables needs of its own: its place, the left grid
/// line `x` of the box `start` and its width between the outer grid lines.
#[derive(Clone, Copy)]
struct Moving {
    place: TablePlacement,
    x: Length,
    start: Bounds,
    total: Length,
}

impl Moving {
    /// The left grid line of the table in the box `placed`.
    fn x_of(self, placed: Bounds) -> Length {
        self.x + placed.left - self.start.left
    }
}

/// The box of `square` where it is the wrap of a floating table of the body before `own` on its
/// page and one of the two tables may not overlap the other.
fn kept_off(own: BodyTable, square: &Square) -> Option<Bounds> {
    let SquareKind::Table(Some(earlier)) = square.kind else {
        return None;
    };
    (earlier.number < own.number && (own.never || earlier.never)).then(|| Bounds::of(square))
}

/// The box `placed` moved right past the boxes `earlier` that it overlaps, again past each that
/// it then overlaps, or `None` where it would then end right of `end`.
fn past_right(earlier: &[Bounds], mut placed: Bounds, end: Length) -> Option<Bounds> {
    for _ in 0..=earlier.len() {
        let hit = earlier
            .iter()
            .filter(|b| b.overlaps(placed))
            .map(|b| b.right);
        let Some(right) = hit.max() else {
            return Some(placed);
        };
        placed = placed.at_left(right);
        if placed.right > end {
            return None;
        }
    }
    None
}

/// The box `placed` moved left past the boxes `earlier` that it overlaps, again past each that
/// it then overlaps, or `None` where it would then start left of `start`.
fn past_left(earlier: &[Bounds], mut placed: Bounds, start: Length) -> Option<Bounds> {
    for _ in 0..=earlier.len() {
        let hit = earlier
            .iter()
            .filter(|b| b.overlaps(placed))
            .map(|b| b.left);
        let Some(left) = hit.min() else {
            return Some(placed);
        };
        placed = placed.at_left(left - (placed.right - placed.left));
        if placed.left < start {
            return None;
        }
    }
    None
}

/// The box `placed` moved down below the lowest bottom edge of the boxes `earlier` that it
/// overlaps.
fn below(earlier: &[Bounds], placed: Bounds) -> Bounds {
    let lowest = earlier
        .iter()
        .filter(|b| b.overlaps(placed))
        .map(|b| b.bottom)
        .max();
    lowest.map_or(placed, |bottom| placed.at_top(bottom))
}

impl Layout<'_> {
    /// Where the floating table of the body `own`, placed by `place` with its left grid line at
    /// `x` and its top at `top`, its box with distances from the text across the page at `span`
    /// and its outer grid lines `total` apart, lies where its box overlaps the box of an earlier
    /// floating table of its page and one of the two may not overlap the other: right of the
    /// earlier tables that it overlaps, else left of them, else below them
    /// ([`Self::off_earlier_bounds`]). A table that moves across takes `shape` and the column
    /// of its new place. Returns the left grid line and the top.
    pub(super) fn off_earlier_tables(
        &mut self,
        shape: &mut Shape,
        (own, place): (BodyTable, TablePlacement),
        (x, top): (Length, Length),
        (span, total): ((Length, Length), Length),
    ) -> (Length, Length) {
        let earlier: Vec<Bounds> = self
            .squares
            .iter()
            .filter_map(|square| kept_off(own, square))
            .collect();
        if earlier.is_empty() {
            return (x, top);
        }
        let (above, below) = (place.distance.top, place.distance.bottom);
        let height = self.whole_height(shape);
        let start = Bounds {
            left: span.0,
            right: span.1,
            top: top - above,
            bottom: top + height + below,
        };
        let moving = Moving {
            place,
            x,
            start,
            total,
        };
        let placed = self.off_earlier_bounds(&shape.grid, &earlier, moving);
        let moved = moving.x_of(placed);
        if moved != x {
            self.column.left += moved - x;
            let (table, style) = (shape.grid.table, shape.grid.style.clone());
            let least = self.least_widths_for(table, &style);
            *shape = Shape::new(table, style, &self.column, &self.shape_context(), &least);
        }
        (moved, placed.top + above)
    }

    /// The box of the table `moving` with `grid`, which keeps off the boxes `earlier`: moved
    /// right past them where it then ends inside the right margin; else left past them where it
    /// then starts inside the left margin, from the mode of
    /// [`crate::mode::ModeRules::moves_overlapping_tables_left`] or where the table is aligned
    /// right; else below them, inside the margins from that mode ([`Self::inside_margins`]),
    /// and from there again.
    fn off_earlier_bounds(&self, grid: &TableGrid, earlier: &[Bounds], moving: Moving) -> Bounds {
        let (left, width) = self.floating_table_frame(Anchor::Margin, &self.column);
        let any_side = self.settings.mode_rules.moves_overlapping_tables_left();
        let leftward = any_side || self.align_across(moving.place) == Some(Align::End);
        let mut placed = moving.start;
        for _ in 0..=earlier.len() {
            if !earlier.iter().any(|b| b.overlaps(placed)) {
                break;
            }
            if let Some(moved) = past_right(earlier, placed, left + width) {
                return moved;
            }
            if let Some(moved) = past_left(earlier, placed, left).filter(|_| leftward) {
                return moved;
            }
            placed = below(earlier, placed);
            if any_side {
                placed = self.inside_margins(grid, moving, placed);
            }
        }
        placed
    }

    /// The box `placed` of the table `moving` with `grid`, which moved down, moved across where
    /// it passes a margin: to where the same table aligned on that margin lies, moved in by its
    /// distance on that side, at least `FLOATING_TABLE_LEAST_DISTANCE`.
    fn inside_margins(&self, grid: &TableGrid, moving: Moving, placed: Bounds) -> Bounds {
        let margins = self.floating_table_frame(Anchor::Margin, &self.column);
        let rules = self.settings.mode_rules;
        let aligned = |align: Align| {
            let place = TablePlacement {
                horizontal: Anchor::Margin,
                x_align: Some(align),
                ..moving.place
            };
            self.floating_table_x(grid, place, (margins.0, margins.1, moving.total), rules)
        };
        let distance = moving.place.distance;
        let kept = |distance: Length| distance.max(FLOATING_TABLE_LEAST_DISTANCE);
        let rightmost = aligned(Align::End) - kept(distance.right);
        let leftmost = aligned(Align::Start) + kept(distance.left);
        let x = moving.x_of(placed);
        let moved = if x > rightmost {
            rightmost
        } else if x < leftmost {
            leftmost
        } else {
            return placed;
        };
        placed.at_left(placed.left + moved - x)
    }
}
