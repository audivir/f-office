//! Table cell diagonal borders (`w:tl2br` and `w:tr2bl`).
//!
//! Each cell diagonal connects the inner corners of the cell's border box: from top-left to
//! bottom-right for `w:tl2br` and from top-right to bottom-left for `w:tr2bl`, painted after the
//! cell's shading, text, and surrounding borders (`tl2br` before `tr2bl`). Visually merged
//! regions (`w:vMerge`) draw the starting cell's diagonals across the full merged region and
//! ignore diagonals set on continuation cells. Under `w:bidiVisual`, `tl2br` and `tr2bl` keep
//! their visual directions rather than mirroring.
//!
//! Word draws dashed diagonals with a fixed cosmetic stroke width
//! (`params::DIAGONAL_DASH_WIDTH_EMU`) regardless of `w:sz`, `double` diagonals as a solid stroke
//! three times the snapped line width (`params::DOUBLE_BORDER_PARTS`), and all other solid or
//! compound styles as a single stroke at the snapped line width.

use f_office_paint::stroke::{self, StrokeCap};
use f_office_paint::{FillRule, Item, PathItem, Point};
use f_office_units::{Edges, Length};

use super::super::merges::Open;
use super::super::{Diagonals, MergeAbove, Shape, Slot, width};
use super::{CellSide, LinePart, RowTop, ShadedBox};
use crate::layout::paragraph::box_corners::Band;
use crate::layout::{Layout, decisions};
use crate::params;
use crate::props::{Border, BorderStyle, DashStyle, LineStyle};

impl Layout<'_> {
    /// The device-snapped `(left, right)` inner horizontal edges of `slot`'s cell border box,
    /// handling spaced tables, borderless cells, and right-to-left (`w:bidiVisual`) tables.
    pub(in crate::layout::table) fn cell_horizontal_inner(&self, slot: &Slot) -> (Length, Length) {
        if let Some(gaps) = slot.gaps {
            let room = self.cell_box_place(slot, gaps, (Length::ZERO, Length::ZERO));
            let own_differs = slot.box_lines != slot.borders;
            let place = if own_differs {
                self.drawn_box(slot, gaps, Length::ZERO, &room)
            } else {
                room
            };
            let b = self.shaded_box(&slot.box_lines, ShadedBox::Cell);
            let (left, right) = if decisions::spaced_box_corner_squares(&self.context.quirks) {
                let snapped = place.snapped(&self.device);
                let bands = self.cell_box_bands(slot, gaps, &place, &snapped, &b, own_differs);
                (
                    bands[1].as_ref().map_or(snapped.left, Band::inner_edge),
                    bands[3].as_ref().map_or(snapped.right, Band::inner_edge),
                )
            } else {
                (place.left + width(b.left), place.right - width(b.right))
            };
            return (left.min(right), left.max(right));
        }
        let (left_side, left_center, right_side, right_center) = if slot.left <= slot.right {
            (
                CellSide::Left,
                slot.sides.centers().0,
                CellSide::Right,
                slot.sides.centers().1,
            )
        } else {
            (
                CellSide::Right,
                slot.sides.centers().1,
                CellSide::Left,
                slot.sides.centers().0,
            )
        };
        let left = slot
            .sides
            .parts(left_side)
            .iter()
            .copied()
            .map(LinePart::end)
            .max()
            .unwrap_or(left_center);
        let right = slot
            .sides
            .parts(right_side)
            .iter()
            .map(|part| part.start)
            .min()
            .unwrap_or(right_center);
        (left.min(right), left.max(right))
    }

    /// The inner corner box of `slot`'s cell in a row with top `top`, inner top `inner` (below
    /// the row's top border band), and bottom `bottom`: the rectangle whose opposite corners
    /// `w:tl2br` and `w:tr2bl` connect.
    pub(in crate::layout::table) fn cell_diagonal_box(
        &self,
        slot: &Slot,
        top: RowTop,
        inner: Length,
        bottom: Length,
    ) -> Edges<Length> {
        let (left, right) = self.cell_horizontal_inner(slot);
        let (top_y, bottom_y) = if let Some(gaps) = slot.gaps {
            let room = self.cell_box_place(slot, gaps, (top.at, bottom));
            let own_differs = slot.box_lines != slot.borders;
            let place = if own_differs {
                self.drawn_box(slot, gaps, top.at, &room)
            } else {
                room
            };
            let b = self.shaded_box(&slot.box_lines, ShadedBox::Cell);
            if decisions::spaced_box_corner_squares(&self.context.quirks) {
                let snapped = place.snapped(&self.device);
                let bands = self.cell_box_bands(slot, gaps, &place, &snapped, &b, own_differs);
                (
                    bands[0].as_ref().map_or(snapped.top, Band::inner_edge),
                    bands[2].as_ref().map_or(snapped.bottom, Band::inner_edge),
                )
            } else {
                (place.top + width(b.top), place.bottom - width(b.bottom))
            }
        } else {
            (
                self.top_line_dot(top, inner - top.at),
                self.device.snap(bottom),
            )
        };
        Edges {
            left,
            right,
            top: top_y.min(bottom_y),
            bottom: top_y.max(bottom_y),
        }
    }

    /// Draws the diagonal borders of all unmerged cells in `slots` and of all vertically merged
    /// regions in `closed` that end in this row.
    pub(in crate::layout::table) fn row_diagonals(
        &mut self,
        slots: &[Slot],
        (top, inner, bottom): (RowTop, Length, Length),
        closed: &[Open],
    ) {
        for slot in slots {
            if slot.diagonals.is_empty()
                || slot.merged_below
                || slot.merge_above != MergeAbove::Unmerged
            {
                continue;
            }
            let edges = self.cell_diagonal_box(slot, top, inner, bottom);
            self.draw_diagonals(slot.diagonals, edges);
        }
        for open in closed {
            let Some(diag) = open.diagonal else {
                continue;
            };
            let bottom_y = slots
                .iter()
                .find(|slot| slot.first == open.first)
                .map_or_else(
                    || self.device.snap(bottom),
                    |slot| self.cell_diagonal_box(slot, top, inner, bottom).bottom,
                );
            let edges = Edges {
                left: diag.left,
                right: diag.right,
                top: diag.top.min(bottom_y),
                bottom: diag.top.max(bottom_y),
            };
            self.draw_diagonals(diag.diagonals, edges);
        }
    }

    /// Draws the diagonal borders of all unmerged cells in `slots` of a split-row part or nested
    /// row part spanning `(top, bottom)`.
    pub(in crate::layout::table) fn part_diagonals(
        &mut self,
        slots: &[Slot],
        (top, bottom): (RowTop, Length),
    ) {
        let inner = top.at + Shape::top_part(slots);
        self.row_diagonals(slots, (top, inner, bottom), &[]);
    }

    /// Draws `diagonals` across the opposite corners of `edges` (`tl2br` before `tr2bl`).
    fn draw_diagonals(&mut self, diagonals: Diagonals, edges: Edges<Length>) {
        if edges.width() <= Length::ZERO || edges.height() <= Length::ZERO {
            return;
        }
        if let Some(border) = diagonals.tl2br {
            self.stroke_diagonal(
                border,
                Point {
                    x: edges.left,
                    y: edges.top,
                },
                Point {
                    x: edges.right,
                    y: edges.bottom,
                },
            );
        }
        if let Some(border) = diagonals.tr2bl {
            self.stroke_diagonal(
                border,
                Point {
                    x: edges.right,
                    y: edges.top,
                },
                Point {
                    x: edges.left,
                    y: edges.bottom,
                },
            );
        }
    }

    /// Emits one diagonal border stroke from `from` to `to` as a filled path outline.
    fn stroke_diagonal(&mut self, border: Border, from: Point, to: Point) {
        let points = [from, to];
        let commands = if let Some(dash) = border.dash {
            let unit = Length::from_emus(params::DIAGONAL_DASH_WIDTH_EMU).unwrap_or(Length::ZERO);
            let half = unit.div_toward_zero(2);
            let units = match dash {
                DashStyle::SmallGap => DashStyle::Dashed.pattern(),
                other => other.pattern(),
            };
            let pattern: Vec<Length> = units.iter().map(|&n| unit * n).collect();
            stroke::dashes(
                &points,
                half,
                &pattern,
                StrokeCap::Flat,
                params::MAX_DASHED_PAGE_ITEMS,
            )
            .unwrap_or_else(|| stroke::flat_line(&points, half))
        } else {
            let line = self.device.table_line_thickness(border.line_width());
            let thick = if matches!(border.style(), BorderStyle::Lines(LineStyle::Double)) {
                line * params::DOUBLE_BORDER_PARTS
            } else {
                line
            };
            stroke::flat_line(&points, thick.div_toward_zero(2))
        };
        if !commands.is_empty() {
            self.items.push(Item::Path(PathItem {
                commands,
                color: border.color.drawn(),
                fill_rule: FillRule::NonZero,
            }));
        }
    }
}
