//! The borders of the cells.

use std::collections::{HashMap, HashSet};

use f_office_paint::{Item, Point, Rect, Rgb};
use f_office_units::{Edges, Length};

use super::shape::ExtraDot;
use super::{ClosingStart, Gaps, Shape, Sides, Slot, TopPart, width};
use crate::body::PieceSide;
use crate::grid::{Device, LineRounding, Rounding};
use crate::layout::dashes::{Direction, along, drawn_piece, span};
use crate::layout::line::height::{BoxTop, SpaceBefore, row_line_dot};
use crate::layout::page_items::{LineMark, PageItems, painted};
use crate::layout::pages::Join as CornerJoin;
use crate::layout::paragraph::box_corners::{
    self, Band, bottom_shadow_items, depth_pieces, ordered, over_pieces, piece_colors,
};
use crate::layout::pattern_fills::shading_fill_item;
use crate::layout::{Layout, decisions, piece_borders};
use crate::props::{Border, Color, DashStyle, PieceStyle, ShadingFill};

mod diagonals;
mod joints;
mod plain_rows;

/// Where the table's own outline ends below a row of a table with cell spacing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OutlineEnd {
    /// The table goes on below the row on the same page.
    Row,
    /// The row is the table's last: the table's bottom line lies one more spacing below it.
    Table,
    /// A page's foot ends the table's part below the row, and the line that closes the part
    /// there, if any, lies right below it.
    Page(Option<Border>),
}

/// Which box of a table with cell spacing a line draws, which decides the shades of its lines
/// of the style `inset` and `outset` ([`Layout::shaded_box`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShadedBox {
    /// The table's own outline, which looks set in or out as its lines' style says.
    Outline,
    /// The own box of a cell, which looks the reverse of its lines' style.
    Cell,
}

/// When the table's outline of a table with cell spacing paints its lines across, beside its
/// side lines ([`Layout::outline_across`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AcrossOrder {
    /// Before the side lines, which then cover the corners; in the outline's head, before its
    /// right line only.
    BeforeSides,
    /// After the side lines, so that the lines across cover the corners.
    AfterSides,
}

/// The lines across of the table's outline beside a row of a table with cell spacing, where
/// [`Layout::outline_across`] draws them.
#[derive(Clone, Copy, Debug)]
struct OutlineAcross {
    /// The line above the row, where the outline's part draws it.
    top: Option<Border>,
    /// The line that closes the table or its part on the page below the row, if any.
    closing: Option<Border>,
    /// The left and the right end of the lines.
    ends: (Length, Length),
    /// The top of the line above and the top of the closing line.
    tops: (Length, Length),
    /// Whether the closing line is drawn up from the nearest dot of its foot.
    closing_on_dots: bool,
    /// When the lines are painted beside the side lines.
    order: AcrossOrder,
}

/// Which of the table's own lines beside a row, or beside a row's part on a page, of a table
/// with cell spacing [`Layout::table_outline`] draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OutlinePart {
    /// All of them, after the lines of the row's cells.
    Whole,
    /// Those that come before the lines of the row's cells: the line above the row and the left
    /// and right lines from the row's top down to the text top of the cell beside each.
    Head,
    /// Those that come after the lines of the row's cells: the left and right lines from those
    /// text tops down, the fills of the spacing and the line below.
    Rest,
}

impl OutlinePart {
    /// The part that a row draws before the lines of its cells, if any, and the part that it
    /// draws after them, as the target paints them
    /// ([`decisions::spaced_outline_top_first`]).
    pub(super) fn around_cells(quirks: &crate::quirks::Quirks) -> (Option<Self>, Self) {
        if decisions::spaced_outline_top_first(quirks) {
            (Some(Self::Head), Self::Rest)
        } else {
            (None, Self::Whole)
        }
    }
}

impl OutlineEnd {
    /// The end of the outline below the whole row `index`: the table's end below its last row.
    pub(super) fn of_row(shape: &Shape, index: usize) -> Self {
        if index + 1 == shape.grid.table.rows.len() {
            Self::Table
        } else {
            Self::Row
        }
    }
}

/// The top of a table row, `at`, with the cursor's twips rest there, `rest`, where the rows
/// carry one down the page from the table's top; a part of a row that a page break or a cell
/// starts has none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct RowTop {
    pub(super) at: Length,
    pub(super) rest: Option<i64>,
}

impl RowTop {
    /// The top `at` of a row part without a twips rest.
    pub(super) fn without_rest(at: Length) -> Self {
        Self { at, rest: None }
    }
}

/// A join of two parts of the line over a cell, where the vertical line between two cells
/// above meets them.
#[derive(Clone, Copy, Debug)]
enum Join {
    /// The part before ends at the vertical line's near edge, and the part after starts there
    /// and covers it.
    Covered,
    /// The vertical line runs on through the band of the part `as_wide`, which is exactly as
    /// wide as it, and both parts end at its edges.
    Cut { vertical: Border, as_wide: Border },
}

/// The join after each part of the line over a cell, where a vertical line between two cells
/// above meets the next part inside the cell between `low` and `high`. On
/// `TableJunctionSquares::Owned` (`owned`), when both parts carry the same dashed border
/// (`part.border == next.border && part.border.dash.is_some()`), the continuing horizontal line
/// owns the T-up joint (`Join::Covered`, split by [`cell_cuts`]) instead of the ending vertical
/// line above cutting through it.
fn joins(parts: &[TopPart], (low, high): (Length, Length), owned: bool) -> Vec<Option<Join>> {
    parts
        .iter()
        .zip(parts.iter().skip(1).map(Some).chain([None]))
        .map(|(part, next)| {
            let next = next?;
            let vertical = part
                .sides
                .1
                .filter(|_| low < part.right && part.right < high)?;
            let as_wide = (!owned || part.border != next.border || part.border.dash.is_none())
                .then(|| {
                    [part.border, next.border]
                        .into_iter()
                        .find(|border| border.width == vertical.width)
                })
                .flatten();
            Some(as_wide.map_or(Join::Covered, |as_wide| Join::Cut { vertical, as_wide }))
        })
        .collect()
}

/// A part of the line over a cell as a cell of its own, with the vertical lines of the cells
/// above at its ends. At the cell's own edges, it takes the cell's own vertical line where no
/// cell above gives one.
fn part_slot<'t>(device: &Device, slot: &Slot<'t>, part: &TopPart) -> Slot<'t> {
    let side = |line: Option<Border>, edge: Length, own: Option<Border>| {
        line.or(own.filter(|_| edge == slot.left || edge == slot.right))
    };
    let mut cell = Slot {
        left: part.left,
        right: part.right,
        borders: Sides {
            left: side(part.sides.0, part.left, slot.borders.left),
            right: side(part.sides.1, part.right, slot.borders.right),
            ..slot.borders
        },
        top_parts: Vec::new(),
        ..slot.clone()
    };
    cell.sides = SideLines::of(device, &cell);
    cell
}

/// The ends of a part, from its `cell`, in increasing order. Before a join, the part ends at
/// the near edge of the vertical line after it, cut or not. After a cut, it starts at the far
/// edge of the vertical line before it; after a join that does not cut, at its near edge, so
/// that it covers it.
fn part_ends(cell: &Slot, join_after: bool, after_cut: bool, forward: bool) -> (Length, Length) {
    let (a, b) = Layout::line_ends(cell);
    let (mut from, mut to) = (a.min(b), a.max(b));
    let near = |side| cell.sides.parts(side).iter().map(|line| line.start).min();
    let far = |side| {
        cell.sides
            .parts(side)
            .iter()
            .copied()
            .map(LinePart::end)
            .max()
    };
    if join_after {
        if forward {
            to = near(CellSide::Right).unwrap_or(to);
        } else {
            from = far(CellSide::Right).unwrap_or(from);
        }
    }
    if after_cut {
        if forward {
            from = far(CellSide::Left).unwrap_or(from);
        } else {
            to = near(CellSide::Left).unwrap_or(to);
        }
    }
    (from.min(to), from.max(to))
}

impl Layout<'_> {
    /// Draws the line over a cell below several cells above in its parts, between `low` and
    /// `high`. Each end lies on the dot of its own place.
    fn top_parts_lines(&mut self, slot: &Slot, top: RowTop, (low, high): (Length, Length)) {
        let device = self.device;
        let owned = decisions::owned_junction_squares(&self.context.quirks);
        let joins = joins(&slot.top_parts, (low, high), owned);
        let forward = slot.left <= slot.right;
        for (i, part) in slot.top_parts.iter().enumerate() {
            let cell = part_slot(&device, slot, part);
            let after = joins.get(i).copied().flatten();
            let after_cut = i
                .checked_sub(1)
                .and_then(|j| joins.get(j).copied().flatten())
                .is_some_and(|join| matches!(join, Join::Cut { .. }));
            if let Some(Join::Cut { vertical, as_wide }) = after {
                self.cut_vertical(&cell, (vertical, as_wide), top);
            }
            let (from, to) = part_ends(&cell, after.is_some(), after_cut, forward);
            let (from, to) = (from.max(low), to.min(high));
            if from < to {
                self.row_top_border(part.border, (device.snap(from), device.snap(to)), top);
            }
        }
    }

    /// Draws the vertical line on the right of a part's `cell` on through the band of the part
    /// `as_wide`, where the lines of the row meet it at a cut.
    fn cut_vertical(&mut self, cell: &Slot, (vertical, as_wide): (Border, Border), top: RowTop) {
        let line_top = self.top_line_dot(top, Length::ZERO);
        let height = self.top_line_end(as_wide, top) - line_top;
        let number = self.items.len();
        for (line, color) in cell
            .sides
            .parts(CellSide::Right)
            .iter()
            .zip(vertical.line_colors())
        {
            let at = Point {
                x: line.start,
                y: line_top,
            };
            self.push_line((vertical, number), line_rect(color, at, line.thick, height));
        }
    }

    /// Draws the borders of a cell. Each row draws its top border inside its own height, and
    /// the last row also draws its bottom border below it. The vertical lines are centered on
    /// the grid lines. The top border's lines and the vertical lines start at the dots of
    /// [`Self::top_line_dot`]; a vertical line ends at the nearest dot of the row's bottom, and
    /// a top line of the next row that starts a dot higher is drawn over its last dot.
    pub(super) fn cell_borders(
        &mut self,
        slot: &Slot,
        (top, bottom): (RowTop, Length),
        last: bool,
    ) {
        self.cell_borders_in_row(
            slot,
            (top, bottom),
            last,
            RowBorderContext {
                outer_left: true,
                outer_right: true,
                ..RowBorderContext::default()
            },
        );
    }

    /// Draws all collapsed and spaced borders of a row's `slots`, resolving stepped vertical
    /// row-top junctions ([`Self::stepped_top_ends`]) and shadowed/spaced horizontal T-junctions
    /// ([`Self::shadow_space_ends`]) across adjacent cells.
    pub(super) fn row_cell_borders(
        &mut self,
        slots: &[Slot],
        above_slots: Option<&[Slot]>,
        (top, bottom): (RowTop, Length),
        last: bool,
    ) {
        let meets_above = above_slots.is_some();
        let mut top_ends = self.stepped_top_ends(slots, above_slots, top);
        let top_junctions = self.shadow_space_ends(slots, &mut top_ends, true);
        let mut bottom_ends = vec![None; slots.len()];
        let bottom_junctions = if last {
            self.shadow_space_ends(slots, &mut bottom_ends, false)
        } else {
            Vec::new()
        };
        let row_min_x = slots.iter().map(|s| s.left.min(s.right)).min();
        let row_max_x = slots.iter().map(|s| s.left.max(s.right)).max();
        let row_end = bottom + Shape::bottoms(slots);
        for ((slot, t_ends), b_ends) in slots.iter().zip(top_ends).zip(bottom_ends) {
            let ctx = RowBorderContext {
                top_ends: t_ends,
                bottom_ends: b_ends,
                meets_above,
                outer_left: Some(slot.left.min(slot.right)) == row_min_x,
                outer_right: Some(slot.left.max(slot.right)) == row_max_x,
                row_end: Some(row_end),
            };
            self.cell_borders_in_row(slot, (top, bottom), last, ctx);
        }
        for junc in top_junctions {
            let band_top = self.top_line_dot(top, Length::ZERO);
            self.push_shadow_junction(junc, band_top);
        }
        for junc in bottom_junctions {
            let band_top = self.bottom_band_top(junc.border, bottom);
            self.push_shadow_junction(junc, band_top);
        }
    }

    /// Draws the borders of a cell using its row-level context (`RowBorderContext`).
    fn cell_borders_in_row(
        &mut self,
        slot: &Slot,
        (top, bottom): (RowTop, Length),
        last: bool,
        ctx: RowBorderContext,
    ) {
        if let Some(gaps) = slot.gaps {
            self.cell_box(slot, gaps, (top.at, bottom), ctx.row_end);
            return;
        }
        let b = &slot.borders;
        if slot.top_parts.is_empty() {
            if let Some(border) = b.top {
                let (x0, x1) = ctx
                    .top_ends
                    .unwrap_or_else(|| Self::across_ends(slot, border));
                self.row_top_border(border, (x0, x1), top);
            }
        } else {
            let (x0, x1) = Self::line_ends(slot);
            self.top_parts_lines(slot, top, (x0.min(x1), x0.max(x1)));
        }
        if last {
            self.bottom_line_with_ends(slot, bottom, ctx.bottom_ends, ctx.outer_right);
        }
        self.cell_vertical_borders(slot, (top, bottom), last, ctx);
    }

    /// Resolves horizontal `(x0, x1)` spans and T-across junction squares for shadowed or spaced
    /// horizontal borders (`w:shadow="1"` or `w:space > 0`) on `TableJunctionSquares::Owned`.
    /// When two adjacent collapsed cells share the same shadowed/spaced horizontal border across
    /// an interior column boundary `v_left`, Word ends the left segment at `v_left`, starts the
    /// right segment at `v_left + room`, and paints a `room`-wide junction square from the top of
    /// the border's band (`[black shadow, border lines, blank space]`). Also extends an outer
    /// right horizontal border across any extra `w:space` beyond the outer right side's `w:space`.
    fn shadow_space_ends(
        &self,
        slots: &[Slot],
        ends: &mut [Option<(Length, Length)>],
        is_top: bool,
    ) -> Vec<ShadowJunction> {
        if !decisions::owned_junction_squares(&self.context.quirks) {
            return Vec::new();
        }
        let mut order: Vec<(usize, Length)> = slots
            .iter()
            .enumerate()
            .filter(|(_, s)| s.gaps.is_none())
            .map(|(i, s)| (i, s.left.min(s.right)))
            .collect();
        order.sort_by_key(|&(_, x)| x);
        if let Some(&(last_i, _)) = order.last() {
            self.extend_outer_right_space(slots, ends, last_i, is_top);
        }
        let mut junctions = Vec::new();
        for pair in order.windows(2) {
            if let [(li, _), (ri, _)] = *pair
                && let Some(junc) = self.pair_shadow_junction(slots, ends, (li, ri), is_top)
            {
                junctions.push(junc);
            }
        }
        junctions
    }

    /// Extends an outer right horizontal border when its `w:space` exceeds the outer right side's.
    fn extend_outer_right_space(
        &self,
        slots: &[Slot],
        ends: &mut [Option<(Length, Length)>],
        last_i: usize,
        is_top: bool,
    ) {
        let Some(slot) = slots.get(last_i) else {
            return;
        };
        let Some(h) = horizontal_slot_border(slot, is_top).filter(|b| b.space > Length::ZERO)
        else {
            return;
        };
        let r_space = slot.borders.right.map_or(Length::ZERO, |rb| rb.space);
        if h.space <= r_space {
            return;
        }
        let extra = self.device.floor(h.space) - self.device.floor(r_space);
        let (x0, x1) = ends
            .get(last_i)
            .copied()
            .flatten()
            .unwrap_or_else(|| Self::across_ends(slot, h));
        if let Some(entry) = ends.get_mut(last_i) {
            *entry = Some((x0, x1 + extra));
        }
    }

    /// Resolves one adjacent pair `(li, ri)` sharing a shadowed/spaced horizontal border.
    fn pair_shadow_junction(
        &self,
        slots: &[Slot],
        ends: &mut [Option<(Length, Length)>],
        (li, ri): (usize, usize),
        is_top: bool,
    ) -> Option<ShadowJunction> {
        let (left_slot, right_slot) = (slots.get(li)?, slots.get(ri)?);
        let (lh, rh) = (
            horizontal_slot_border(left_slot, is_top)?,
            horizontal_slot_border(right_slot, is_top)?,
        );
        if lh != rh || !has_shadow_or_space(lh) {
            return None;
        }
        let v_left = right_slot
            .sides
            .edge(CellSide::Left, LineEdge::Outer)
            .or_else(|| left_slot.sides.edge(CellSide::Right, LineEdge::Inner))
            .unwrap_or(left_slot.right);
        let (lx0, _) = ends
            .get(li)
            .copied()
            .flatten()
            .unwrap_or_else(|| Self::across_ends(left_slot, lh));
        let (_, rx1) = ends
            .get(ri)
            .copied()
            .flatten()
            .unwrap_or_else(|| Self::across_ends(right_slot, rh));
        let room = table_band_width(&self.device, lh);
        let junc_right = (v_left + room).min(rx1);
        if let Some(entry) = ends.get_mut(li) {
            *entry = Some((lx0, v_left));
        }
        if let Some(entry) = ends.get_mut(ri) {
            *entry = Some((junc_right, rx1));
        }
        Some(ShadowJunction {
            border: lh,
            left: v_left,
            right: junc_right,
        })
    }

    /// Paints one horizontal T-across junction square for a shadowed/spaced border starting at
    /// `band_top`: solid black shadow (if `w:shadow="1"`), then the border's own lines, leaving
    /// any `w:space` blank below.
    fn push_shadow_junction(&mut self, junc: ShadowJunction, band_top: Length) {
        let width = junc.right - junc.left;
        if width <= Length::ZERO {
            return;
        }
        let device = self.device;
        let border = junc.border;
        let shadow_h = table_shadow_width(&device, border);
        if border.shadow && shadow_h > Length::ZERO {
            self.push_shadow_rect(line_rect(
                Rgb::BLACK,
                Point {
                    x: junc.left,
                    y: band_top,
                },
                width,
                shadow_h,
            ));
        }
        let parts = device
            .whole_table_border(&border)
            .unwrap_or_else(|| table_drawn_parts(&device, border));
        let number = self.items.len();
        for (part, color) in whole_parts(band_top + shadow_h, &parts)
            .into_iter()
            .zip(border.line_colors())
        {
            self.push_line(
                (border, number),
                line_rect(
                    color,
                    Point {
                        x: junc.left,
                        y: part.start,
                    },
                    width,
                    part.thick,
                ),
            );
        }
    }

    /// Top edge of a shadowed or spaced bottom border's full band below `bottom` on the device:
    /// the start of its first drawn stripe minus its snapped `w:space`.
    fn bottom_band_top(&self, border: Border, bottom: Length) -> Length {
        self.bottom_parts(border, bottom).first().map_or_else(
            || self.device.snap(bottom),
            |part| part.start - self.device.floor(border.space),
        )
    }

    /// Resolves horizontal `(x0, x1)` ends for each slot's top border on `TableJunctionSquares::Owned`
    /// where two different adjacent top borders meet a stepped interior vertical border (whose
    /// style or width changes between the meeting row above and this row). At each stepped
    /// boundary, the wider of the two vertical borders sets the junction span `[v_left, v_right]`,
    /// and the thicker (or darker on a tie) horizontal border owns it; when the left border owns
    /// the junction, it extends across `max(v_right - v_left, left_height)` from `v_left` while
    /// the right border starts at `v_right`.
    pub(super) fn stepped_top_ends(
        &self,
        slots: &[Slot],
        above_slots: Option<&[Slot]>,
        top: RowTop,
    ) -> Vec<Option<(Length, Length)>> {
        let mut out = vec![None; slots.len()];
        let Some(above_slots) = above_slots else {
            return out;
        };
        if !decisions::owned_junction_squares(&self.context.quirks)
            || slots.iter().any(|slot| slot.gaps.is_some())
            || slots.len() < 2
        {
            return out;
        }
        let mut order: Vec<(usize, Length)> = slots
            .iter()
            .enumerate()
            .map(|(i, slot)| (i, slot.left.min(slot.right)))
            .collect();
        order.sort_by_key(|&(_, left)| left);
        for pair in order.windows(2) {
            let [(li, _), (ri, _)] = *pair else {
                continue;
            };
            let (Some(left_slot), Some(right_slot)) = (slots.get(li), slots.get(ri)) else {
                continue;
            };
            let (Some(left_h), Some(right_h)) = (left_slot.borders.top, right_slot.borders.top)
            else {
                continue;
            };
            if !left_slot.top_parts.is_empty()
                || !right_slot.top_parts.is_empty()
                || has_shadow_or_space(left_h)
                || has_shadow_or_space(right_h)
                || left_h == right_h
            {
                continue;
            }
            let grid_x = left_slot.left.max(left_slot.right);
            if right_slot.left.min(right_slot.right) != grid_x {
                continue;
            }
            let bot_v = vertical_at_edge(left_slot, grid_x);
            let top_v = above_slots.iter().find_map(|s| vertical_at_edge(s, grid_x));
            let (Some((bot_b, bot_l, bot_r)), Some((top_b, top_l, top_r))) = (bot_v, top_v) else {
                continue;
            };
            if has_shadow_or_space(bot_b)
                || has_shadow_or_space(top_b)
                || (bot_b.style(), bot_b.width) == (top_b.style(), top_b.width)
            {
                continue;
            }
            let v_left = top_l.min(bot_l);
            let v_right = top_r.max(bot_r);
            let left_height = self.top_border_span(left_h, top);
            let right_height = self.top_border_span(right_h, top);
            let right_wins = right_height > left_height
                || (right_height == left_height
                    && decisions::darker(right_h.color.drawn(), left_h.color.drawn()));
            let left_cur = out.get(li).copied().flatten().unwrap_or_else(|| {
                let (a, b) = Self::across_ends(left_slot, left_h);
                (a.min(b), a.max(b))
            });
            let right_cur = out.get(ri).copied().flatten().unwrap_or_else(|| {
                let (a, b) = Self::across_ends(right_slot, right_h);
                (a.min(b), a.max(b))
            });
            let (new_left, new_right) = if right_wins {
                ((left_cur.0, v_left), (v_left, right_cur.1))
            } else {
                let reach = (v_right - v_left).max(left_height);
                let spill = (v_left + reach).min(right_cur.1);
                ((left_cur.0, spill), (v_right, right_cur.1))
            };
            if let Some(slot_out) = out.get_mut(li) {
                *slot_out = Some(new_left);
            }
            if let Some(slot_out) = out.get_mut(ri) {
                *slot_out = Some(new_right);
            }
        }
        out
    }

    /// Total drawn height of a row's top border `border` from its first line's top to its last
    /// line's bottom on the device grid.
    fn top_border_span(&self, border: Border, top: RowTop) -> Length {
        let parts = self.top_parts(border, top);
        let (Some(first), Some(last)) = (parts.first(), parts.last()) else {
            return Length::ZERO;
        };
        last.end() - first.start
    }

    /// Draws the left and right vertical borders (plus any shadow, `insideH` seam tick, and
    /// outer `w:space` corner connectors) of a collapsed cell.
    fn cell_vertical_borders(
        &mut self,
        slot: &Slot,
        (top, bottom): (RowTop, Length),
        last: bool,
        ctx: RowBorderContext,
    ) {
        let b = &slot.borders;
        let device = self.device;
        let owned = decisions::owned_junction_squares(&self.context.quirks);
        let default_top = match b.top {
            Some(border) if has_shadow_or_space(border) => {
                self.top_line_dot(top, width(Some(border)))
            }
            _ => self.top_line_dot(top, Length::ZERO),
        };
        let default_end = match b.bottom.filter(|_| last) {
            Some(border) if has_shadow_or_space(border) => self.bottom_band_top(border, bottom),
            Some(border) => self.bottom_end(border, bottom),
            None => device.snap(bottom),
        };
        for (border, side, is_outer) in [
            (b.left, CellSide::Left, ctx.outer_left),
            (b.right, CellSide::Right, ctx.outer_right),
        ] {
            let Some(border) = border else { continue };
            let (line_top, end) = if owned && has_shadow_or_space(border) {
                self.shadow_vertical_span(
                    slot,
                    (border, side),
                    (top, bottom, last),
                    (default_top, default_end),
                    ctx.meets_above,
                )
            } else {
                (default_top, default_end)
            };
            self.push_side_vertical(slot, (border, side), (line_top, end - line_top));
            if is_outer {
                self.side_space_corners(slot, (border, side), (top, bottom, last), (line_top, end));
            }
        }
    }

    /// Computes `(line_top, end)` for a shadowed or spaced vertical border, stopping at plain
    /// horizontal borders and emitting a shifted seam tick when continuing across a row seam.
    fn shadow_vertical_span(
        &mut self,
        slot: &Slot,
        (border, side): (Border, CellSide),
        (top, bottom, last): (RowTop, Length, bool),
        (default_top, default_end): (Length, Length),
        meets_above: bool,
    ) -> (Length, Length) {
        let line_top = match slot.borders.top {
            Some(tb) if !has_shadow_or_space(tb) => {
                let start = self.top_line_dot(top, Length::ZERO);
                let stop = self.top_line_dot(top, width(Some(tb)));
                if meets_above && stop > start {
                    self.push_shadow_seam_tick(slot, (border, side), (start, stop - start));
                }
                stop
            }
            _ => default_top,
        };
        let end = match slot.borders.bottom.filter(|_| last) {
            Some(bb) if !has_shadow_or_space(bb) => self.device.snap(bottom),
            _ => default_end,
        };
        (line_top, end)
    }

    /// Draws the shifted colored line(s) (without black shadow) of a shadowed/spaced vertical
    /// border across a plain horizontal row seam (`band_start + shadow`, i.e. shifted by
    /// `floor(space) - shadow` from its body position).
    fn push_shadow_seam_tick(
        &mut self,
        slot: &Slot,
        (border, side): (Border, CellSide),
        (y, height): (Length, Length),
    ) {
        let device = self.device;
        let shift = device.floor(border.space) - table_shadow_width(&device, border);
        let number = self.items.len();
        for (part, color) in slot.sides.parts(side).iter().zip(border.line_colors()) {
            let at = Point {
                x: part.start - shift,
                y,
            };
            self.push_line((border, number), line_rect(color, at, part.thick, height));
        }
    }

    /// Draws the vertical lines and optional shadow of one side of a collapsed cell.
    fn push_side_vertical(
        &mut self,
        slot: &Slot,
        (border, side): (Border, CellSide),
        (y, height): (Length, Length),
    ) {
        if height <= Length::ZERO {
            return;
        }
        let number = self.items.len();
        if let Some(shadow) = slot.sides.shadow(side) {
            let at = Point { x: shadow.start, y };
            self.push_shadow_rect(line_rect(Rgb::BLACK, at, shadow.thick, height));
        }
        for (part, color) in slot.sides.parts(side).iter().zip(border.line_colors()) {
            let at = Point { x: part.start, y };
            self.push_line((border, number), line_rect(color, at, part.thick, height));
        }
    }

    /// Draws the vertical corner connectors across a top or bottom border's `w:space` band when an
    /// outer side border meets a horizontal border with `w:space > 0`.
    fn side_space_corners(
        &mut self,
        slot: &Slot,
        (border, side): (Border, CellSide),
        (top, bottom, last): (RowTop, Length, bool),
        (line_top, end): (Length, Length),
    ) {
        if let Some(top_b) = slot.borders.top.filter(|tb| tb.space > Length::ZERO) {
            let h_parts = self.top_parts(top_b, top);
            let c_parts = self.space_corner_parts(slot, (border, side), top_b.space);
            self.push_space_corner((border, side), (&c_parts, &h_parts), (line_top, true));
        }
        if let Some(bot_b) = slot
            .borders
            .bottom
            .filter(|bb| last && bb.space > Length::ZERO)
        {
            let h_parts = self.bottom_parts(bot_b, bottom);
            let c_parts = self.space_corner_parts(slot, (border, side), bot_b.space);
            self.push_space_corner((border, side), (&c_parts, &h_parts), (end, false));
        }
    }

    /// Computes horizontal stripe positions for an outer vertical corner connector across a
    /// horizontal border with space `h_space`.
    fn space_corner_parts(
        &self,
        slot: &Slot,
        (border, side): (Border, CellSide),
        h_space: Length,
    ) -> Vec<LinePart> {
        let device = self.device;
        let parts = slot.sides.parts(side);
        let shift = if side == CellSide::Left && border.space > Length::ZERO {
            -(device.floor(border.space) - table_shadow_width(&device, border))
        } else if side == CellSide::Right && h_space > border.space {
            device.floor(h_space) - device.floor(border.space)
        } else {
            return parts.to_vec();
        };
        parts
            .iter()
            .map(|p| LinePart {
                start: p.start + shift,
                thick: p.thick,
            })
            .collect()
    }

    /// Paints vertical corner connector stripes across one horizontal `w:space` band (`is_top`
    /// selects top-corner upward extension to `h_parts` starts; `!is_top` selects bottom-corner
    /// downward extension to `h_parts` ends).
    fn push_space_corner(
        &mut self,
        (border, side): (Border, CellSide),
        (c_parts, h_parts): (&[LinePart], &[LinePart]),
        (anchor, is_top): (Length, bool),
    ) {
        let matched = h_parts.len() == c_parts.len();
        let reverse =
            matched && ((is_top && side == CellSide::Right) || (!is_top && side == CellSide::Left));
        let fallback = if is_top {
            h_parts.first().map_or(anchor, |p| p.start)
        } else {
            h_parts.last().copied().map_or(anchor, LinePart::end)
        };
        let number = self.items.len();
        for (i, (part, color)) in c_parts
            .iter()
            .copied()
            .zip(border.line_colors())
            .enumerate()
        {
            let h_idx = if reverse {
                h_parts.len().saturating_sub(1 + i)
            } else {
                i
            };
            let limit = h_parts
                .get(h_idx)
                .filter(|_| matched)
                .map_or(fallback, |p| if is_top { p.start } else { p.end() });
            let (y0, y1) = if is_top {
                (limit, anchor)
            } else {
                (anchor, limit)
            };
            if y1 > y0 {
                let at = Point {
                    x: part.start,
                    y: y0,
                };
                self.push_line((border, number), line_rect(color, at, part.thick, y1 - y0));
            }
        }
    }

    /// The start and the width of each line of a cell's bottom border, which lies below `y`, on
    /// the device grid, as the target's quirk `TableLines` says: under `RoundsStarts` each line
    /// starts at its place rounded, and under `RoundsCenters` it ends at the nearest dot of its
    /// place plus its exact width, and starts its width in whole dots above that end. An end
    /// that lies exactly half a dot past a whole dot takes the dot on the side of the twips
    /// rest of the row that ends at `y`, as a row's line does ([`row_line_dot`]), and without
    /// one the dot below. Below a plain last row (`plain_rows`) the line starts its width
    /// rounded to the nearest dot, a half up, above its end, and keeps its drawn width. A
    /// border that the device places as one line ([`Device::whole_table_border`]) ends so as one
    /// line of all its parts, and its lines lie in it one after the other.
    pub(super) fn bottom_parts(&self, border: Border, y: Length) -> Vec<LinePart> {
        let device = self.device;
        let rest = self
            .table_twips
            .row_end
            .filter(|end| end.at == y)
            .map(|end| end.twips);
        let plain = self.table_twips.closing == Some(y);
        if has_shadow_or_space(border) {
            let parts = device
                .whole_table_border(&border)
                .unwrap_or_else(|| table_drawn_parts(&device, border));
            let drawn: Length = parts.iter().copied().sum();
            let drawn_and_shadow = if border.shadow { drawn + drawn } else { drawn };
            let start = device
                .centered_table_line(|| {
                    row_line_dot(&device, y + width(Some(border)), rest, BoxTop::Lower)
                        - drawn_and_shadow
                })
                .unwrap_or_else(|| device.snap(y + border.space));
            return whole_parts(start, &parts);
        }
        if let Some(parts) = device.whole_table_border(&border) {
            let whole: Length = parts.iter().copied().sum();
            let start = device
                .centered_table_line(|| {
                    row_line_dot(&device, y + border.width, rest, BoxTop::Lower) - whole
                })
                .unwrap_or_else(|| device.snap(y));
            return whole_parts(start, &parts);
        }
        border
            .lines()
            .into_iter()
            .map(|(offset, thickness)| {
                let thick = device.table_line_thickness(thickness);
                let above = if plain {
                    device.line_thickness(thickness, LineRounding::Nearest)
                } else {
                    thick
                };
                let start = device
                    .centered_table_line(|| {
                        let end = y + offset + thickness;
                        row_line_dot(&device, end, rest, BoxTop::Lower) - above
                    })
                    .unwrap_or_else(|| device.snap(y + offset));
                LinePart { start, thick }
            })
            .collect()
    }

    /// The dot of a line of the row from `top` that starts `offset` below it: the dot that a
    /// line's top takes at that place with the twips rest of the row's top
    /// ([`row_line_dot`]), as a line of text takes it, at the body's top on its page or
    /// below it.
    fn top_line_dot(&self, top: RowTop, offset: Length) -> Length {
        let box_top = self.box_top((top.at, SpaceBefore::Absent));
        row_line_dot(&self.device, top.at + offset, top.rest, box_top)
    }

    /// The lines of a row's top border `border` below `top` on the device: each starts at the
    /// dot of its own top ([`Self::top_line_dot`]), or, for a border that the device places as
    /// one line ([`Device::whole_table_border`]), they lie one after the other from the dot of
    /// the border's top.
    fn top_parts(&self, border: Border, top: RowTop) -> Vec<LinePart> {
        let device = self.device;
        if border.shadow {
            let start = self.top_line_dot(top, Length::ZERO) + table_shadow_width(&device, border);
            let parts = device
                .whole_table_border(&border)
                .unwrap_or_else(|| table_drawn_parts(&device, border));
            return whole_parts(start, &parts);
        }
        if let Some(parts) = device.whole_table_border(&border) {
            return whole_parts(self.top_line_dot(top, Length::ZERO), &parts);
        }
        border
            .lines()
            .into_iter()
            .map(|(offset, thickness)| LinePart {
                start: self.top_line_dot(top, offset),
                thick: device.table_line_thickness(thickness),
            })
            .collect()
    }

    /// Draws a row's top border `border` from `x0` to `x1` below `top`, in its lines on the
    /// device ([`Self::top_parts`]).
    fn row_top_border(&mut self, border: Border, (x0, x1): (Length, Length), top: RowTop) {
        let device = self.device;
        let number = self.items.len();
        for (part, color) in self
            .top_parts(border, top)
            .into_iter()
            .zip(border.line_colors())
        {
            let at = Point {
                x: device.snap(x0),
                y: part.start,
            };
            self.push_line(
                (border, number),
                line_rect(color, at, device.snap(x1 - x0), part.thick),
            );
        }
    }

    /// Where a row's top border `border` from `top` ends on the device, as
    /// [`Self::row_top_border`] draws its lines.
    pub(super) fn top_line_end(&self, border: Border, top: RowTop) -> Length {
        self.top_parts(border, top)
            .into_iter()
            .map(LinePart::end)
            .max()
            .unwrap_or_else(|| self.top_line_dot(top, Length::ZERO))
    }

    /// Where the vertical lines of the last row end on the device: where its bottom border
    /// `border` below `bottom` ends.
    fn bottom_end(&self, border: Border, bottom: Length) -> Length {
        let device = self.device;
        device
            .centered_table_line(|| {
                self.bottom_parts(border, bottom)
                    .into_iter()
                    .map(LinePart::end)
                    .max()
                    .unwrap_or_else(|| device.snap(bottom))
            })
            .unwrap_or_else(|| device.snap(bottom + width(Some(border))))
    }

    /// Paints the bands of the top margins of a row's filled cells, whose lines start at `top`
    /// and whose content starts at `inner`, after the row's borders, which start at
    /// `lines_from` in the items. Word paints each cell's right border over the band's height
    /// after the band, so the band lightens the edge of the cell's top and left borders but not
    /// of its right one.
    pub(super) fn top_bands(
        &mut self,
        slots: &[Slot],
        (top, inner): (RowTop, Length),
        lines_from: usize,
    ) {
        for slot in slots {
            let Some((x, y, width, height, fill)) = self.top_band(slot, (top, inner)) else {
                continue;
            };
            let rows = (y, y + height);
            self.items
                .push(shading_fill_item((x, y, width, height), fill));
            let right = slot.sides.parts(CellSide::Right);
            let lifted = lift(&mut self.items, lines_from, right, rows);
            self.items.extend_lines(lifted);
        }
    }

    /// The band of a filled cell's top margin, below its top border and between the inner
    /// edges of its side borders, in the cell's fill, which Word paints again after the
    /// borders of the row: down from the content's top `inner` by the margin, or from the drawn
    /// lower edge of the cell's top line below `top`, also for a cell that continues a merged
    /// region at the top of a page ([`decisions::top_band_rows`]). A cell with cell spacing has
    /// none.
    fn top_band(
        &self,
        slot: &Slot,
        (top, inner): (RowTop, Length),
    ) -> Option<(Length, Length, Length, Length, ShadingFill)> {
        let fill = decisions::top_band_fill(
            &self.context.quirks,
            slot.merged_above(),
            super::rows::cell_fill(slot),
            || slot.own_fill(),
        )?;
        if slot.gaps.is_some() {
            return None;
        }
        let margin = slot.margins.top;
        let device = self.device;
        let below_margin =
            || (margin > Length::ZERO).then(|| (device.snap(inner), device.snap(inner + margin)));
        let from_line = || {
            let borders: Vec<Border> = if slot.top_parts.is_empty() {
                slot.borders.top.into_iter().collect()
            } else {
                slot.top_parts.iter().map(|part| part.border).collect()
            };
            let end = borders
                .iter()
                .map(|&border| self.top_line_end(border, top))
                .max()?;
            let width = borders.iter().map(|border| width(Some(*border))).max()?;
            let line_top = self.top_line_dot(top, Length::ZERO);
            Some((end, device.snap(line_top + width + margin)))
        };
        let (y0, y1) = decisions::top_band_rows(
            &self.context.quirks,
            (slot.merged_above(), slot.joined_above()),
            below_margin,
            from_line,
        )?;
        let sides = &slot.sides;
        let (x0, x1) = (
            sides
                .edge(CellSide::Left, LineEdge::Inner)
                .unwrap_or(slot.left),
            sides
                .edge(CellSide::Right, LineEdge::Inner)
                .unwrap_or(slot.right),
        );
        Some((x0, y0, x1 - x0, y1 - y0, fill))
    }

    /// The left and right ends of the horizontal lines of a cell: the outer edges of the
    /// vertical borders on its left and right.
    fn line_ends(slot: &Slot) -> (Length, Length) {
        let sides = &slot.sides;
        (
            sides
                .edge(CellSide::Left, LineEdge::Outer)
                .unwrap_or(slot.left),
            sides
                .edge(CellSide::Right, LineEdge::Outer)
                .unwrap_or(slot.right),
        )
    }

    /// The left and right ends of a specific horizontal `border` across `slot`: plain interior
    /// lines stop at the inner edge of a shadowed or spaced side band, while shadowed or spaced
    /// horizontal lines span from the left band's shadow-inset edge to the right band's
    /// pre-shadow edge.
    fn across_ends(slot: &Slot, border: Border) -> (Length, Length) {
        let sides = &slot.sides;
        let left_has = slot.borders.left.is_some_and(has_shadow_or_space);
        let right_has = slot.borders.right.is_some_and(has_shadow_or_space);
        if has_shadow_or_space(border) {
            let x0 = sides
                .edge(CellSide::Left, LineEdge::Outer)
                .map_or(slot.left, |outer| {
                    outer
                        + sides
                            .shadow(CellSide::Left)
                            .map_or(Length::ZERO, |s| s.thick)
                });
            let x1 = sides
                .edge(CellSide::Right, LineEdge::Outer)
                .map_or(slot.right, |outer| {
                    outer
                        - sides
                            .shadow(CellSide::Right)
                            .map_or(Length::ZERO, |s| s.thick)
                });
            return (x0, x1);
        }
        let x0 = sides
            .edge(
                CellSide::Left,
                if left_has {
                    LineEdge::Inner
                } else {
                    LineEdge::Outer
                },
            )
            .unwrap_or(slot.left);
        let x1 = sides
            .edge(
                CellSide::Right,
                if right_has {
                    LineEdge::Inner
                } else {
                    LineEdge::Outer
                },
            )
            .unwrap_or(slot.right);
        (x0, x1)
    }

    /// Computes the outer and right/bottom-inner box coordinates for a cell in a table with cell
    /// spacing (`slot.gaps = Some(gaps)`).
    fn cell_box_place(&self, slot: &Slot, gaps: Gaps, (top, bottom): (Length, Length)) -> BoxPlace {
        let b = &slot.borders;
        let device = self.device;
        let inward = |v: Length, up: bool| {
            let down = device.floor(v);
            if up && down < v { device.ceil(v) } else { down }
        };
        let mut place = BoxPlace::new(
            (
                b,
                (
                    inward(slot.drawn_left() + gaps.left, true),
                    inward(slot.drawn_right() - gaps.right, false),
                ),
            ),
            (
                inward(top + gaps.top, true),
                inward(bottom + width(b.bottom), false),
            ),
        );
        if decisions::cell_box_inner_edges(&self.context.quirks) {
            let origin_shift = spaced_rtl_shift(
                &device,
                slot.edge,
                gaps.right_to_left,
                gaps.spacing > Length::ZERO,
                true,
            ) + slot.drawn_shift;
            place.take_inner_edges(&inner_edges_at(
                &device,
                (b, &slot.margins),
                (slot.left + gaps.left, slot.right - gaps.right),
                (top, bottom + width(b.bottom)),
                (gaps.top, gaps.closing),
                origin_shift,
            ));
        }
        place
    }

    /// The inner rectangle of a spaced cell's own box (inside its borders, or at its top text
    /// area when it has a top margin), used to clip pictures in tables with `w:tblCellSpacing`.
    pub(super) fn cell_box_inner(
        &self,
        slot: &Slot,
        gaps: Gaps,
        (top, inner, bottom): (Length, Length, Length),
    ) -> f_office_units::Edges<Length> {
        let b = &slot.borders;
        let device = self.device;
        let place = self.cell_box_place(slot, gaps, (top, bottom));
        let inner_after = |border: Option<Border>, start: Length| {
            border
                .and_then(|border| {
                    border
                        .lines()
                        .into_iter()
                        .map(|(offset, thick)| {
                            device.snap(start + offset) + device.table_line_thickness(thick)
                        })
                        .max()
                })
                .unwrap_or(start)
        };
        let top_edge = if slot.margins.top > Length::ZERO {
            inner + slot.margins.top
        } else {
            inner_after(b.top, place.top)
        };
        f_office_units::Edges {
            left: inner_after(b.left, place.left),
            top: top_edge,
            right: place.right_line,
            bottom: place.bottom_line,
        }
    }

    /// Draws the own box of a cell in a table with cell spacing, for a row from `top` with its
    /// cells' content down to `bottom`. The lines lie inside the box, the bottom line below
    /// `bottom`, and each edge of the box goes to the device grid toward the inside of the box.
    /// Where the target places such lines by their inner edges
    /// ([`decisions::cell_box_inner_edges`]), each line goes where [`inner_edges_at`] puts it, and
    /// the box runs from the outer edge of one line to that of the other.
    /// Where the target paints such a box in pieces with a square or nested corner at each corner
    /// ([`decisions::spaced_box_corner_squares`]), it paints them as [`Self::box_pieces`] says,
    /// handling solid, dashed, compound, and mixed sides alike. The box takes its place from the
    /// room of the cell's lines, and draws its own lines, which can differ, where
    /// [`Self::drawn_box`] puts them. A part of a merged region opens toward the region's other
    /// rows as [`Self::merged_box`] says, with `row_end` the next row's top, if known.
    fn cell_box(
        &mut self,
        slot: &Slot,
        gaps: Gaps,
        (top, bottom): (Length, Length),
        row_end: Option<Length>,
    ) {
        let room = self.cell_box_place(slot, gaps, (top, bottom));
        let own_differs = slot.box_lines != slot.borders;
        let drawn = if own_differs {
            self.drawn_box(slot, gaps, top, &room)
        } else {
            room
        };
        let lines = self.shaded_box(&slot.box_lines, ShadedBox::Cell);
        let (place, lines) = self.merged_box((slot, top, row_end), drawn, lines);
        let b = &lines;
        if decisions::spaced_box_corner_squares(&self.context.quirks) {
            let snapped = place.snapped(&self.device);
            let bands = self.cell_box_bands(&snapped, b);
            self.box_pieces(&snapped, &bands);
            return;
        }
        let BoxPlace {
            left,
            right,
            top,
            bottom,
            right_line,
            bottom_line,
        } = place;
        for (border, y) in [(b.top, top), (b.bottom, bottom_line)] {
            if let Some(border) = border {
                self.border_rect(
                    border,
                    Point { x: left, y },
                    right - left,
                    Direction::Across,
                );
            }
        }
        for (border, x) in [(b.left, left), (b.right, right_line)] {
            if let Some(border) = border {
                self.border_rect(border, Point { x, y: top }, bottom - top, Direction::Down);
            }
        }
    }

    /// The place `place` and the lines `lines` of the own box of the cell `slot` in a table with
    /// cell spacing, in a row from `top`, as a part of one box over the rows of a merged region
    /// where the target draws one ([`decisions::spaced_merge_one_box`]): a part that the region
    /// goes on from below runs down to `row_end`, the next row's top, without its bottom line,
    /// and a part that goes on from the row above on the same page, which has no top line, starts
    /// at its row's top, each on the nearest dot, where the fills of the region's parts meet too.
    /// Every other box stays as it is.
    fn merged_box(
        &self,
        (slot, top, row_end): (&Slot, Length, Option<Length>),
        mut place: BoxPlace,
        mut lines: Sides<Option<Border>>,
    ) -> (BoxPlace, Sides<Option<Border>>) {
        if !decisions::spaced_merge_one_box(&self.context.quirks) {
            return (place, lines);
        }
        if slot.joined_above() {
            place.top = self.device.snap(top);
        }
        if let Some(end) = row_end.filter(|_| slot.merged_below) {
            let end = self.device.snap(end);
            (place.bottom, place.bottom_line) = (end, end);
            lines.bottom = None;
        }
        (place, lines)
    }

    /// The top, left, bottom and right [`Band`]s of a spaced cell's own box at `snapped`.
    fn cell_box_bands(
        &self,
        snapped: &BoxPlace,
        borders: &Sides<Option<Border>>,
    ) -> [Option<Band>; 4] {
        let device = self.device;
        let band = |border: Option<Border>, snapped_pos: Length, outer_first: bool| {
            let border = border?;
            let parts = table_drawn_parts(&device, border);
            let shift = if outer_first {
                table_shadow_width(&device, border)
            } else {
                device.snap(border.space)
            };
            Some(Band::from_parts(
                border,
                &parts,
                snapped_pos + shift,
                outer_first,
            ))
        };
        [
            band(borders.top, snapped.top, true),
            band(borders.left, snapped.left, true),
            band(borders.bottom, snapped.bottom_line, false),
            band(borders.right, snapped.right_line, false),
        ]
    }

    /// The place on the device's dots of the own box of the cell `slot`, in a row from `top`,
    /// whose lines (`slot.box_lines`) differ from the lines whose room the box keeps
    /// (`slot.borders`), at `room`. A side whose line differs has its edge toward the cell at
    /// the inner edge of the room's line there and reaches out from it by its own drawn
    /// thickness, or by nothing where it has no line. The inner edge of the top line is the
    /// nearest dot of the row's top on its dot, the gap above the box and the room's top line,
    /// but where the cell spacing is zero the inner edge of the room's line on the box's top
    /// dot; the other sides keep the inner edges of the room's lines on the box's dots. A left
    /// or right line reaches out no farther than the slot's edge on its side, the middle of the
    /// table's line there, and lies inside that edge, from the edge in, where it would reach
    /// past it.
    fn drawn_box(&self, slot: &Slot, gaps: Gaps, top: Length, room: &BoxPlace) -> BoxPlace {
        let device = self.device;
        let (kept, lines) = (&slot.borders, &slot.box_lines);
        let stacked = decisions::spaced_box_corner_squares(&self.context.quirks);
        let reach = |border: Option<Border>| {
            border.map_or(Length::ZERO, |border| {
                if stacked {
                    table_band_width(&device, border)
                } else {
                    border_drawn_end(&device, border, Length::ZERO)
                }
            })
        };
        let place = room.snapped(&device);
        let mut drawn = place;
        if lines.top != kept.top {
            let inner = if gaps.spacing == Length::ZERO {
                place.top + reach(kept.top)
            } else {
                device.snap(device.snap(top) + gaps.top + width(kept.top))
            };
            drawn.top = inner - reach(lines.top);
        }
        if lines.left != kept.left {
            drawn.left = (place.left + reach(kept.left) - reach(lines.left))
                .max(device.snap(slot.drawn_left()));
        }
        if lines.right != kept.right {
            drawn.right =
                (place.right_line + reach(lines.right)).min(device.snap(slot.drawn_right()));
            drawn.right_line = drawn.right - reach(lines.right);
        }
        if lines.bottom != kept.bottom {
            drawn.bottom = place.bottom_line + reach(lines.bottom);
        }
        drawn
    }

    /// The lines `lines` of a box of the kind `kind` in a table with cell spacing, as the target
    /// draws them: where it shades the lines of the style `inset` and `outset`
    /// ([`decisions::depth_shades`]), each such line in one shade of its color, the top and left
    /// lines in the shade that the box's look gives them (`Depth::top_and_left`) and the bottom
    /// and right lines in the other; every other line as it is.
    fn shaded_box(&self, lines: &Sides<Option<Border>>, kind: ShadedBox) -> Sides<Option<Border>> {
        if !self.shades(lines) {
            return *lines;
        }
        let shaded = |line: Option<Border>, top_or_left: bool| {
            line.map(|border| {
                let Some(depth) = border.depth else {
                    return border;
                };
                let near = match kind {
                    ShadedBox::Outline => depth,
                    ShadedBox::Cell => depth.reversed(),
                }
                .top_and_left();
                border.in_shade(if top_or_left { near } else { near.other() })
            })
        };
        Sides {
            top: shaded(lines.top, true),
            left: shaded(lines.left, true),
            bottom: shaded(lines.bottom, false),
            right: shaded(lines.right, false),
        }
    }

    /// Whether the target draws some of the lines `lines` of a box in a table with cell spacing
    /// in two shades: where it shades the lines of the style `inset` and `outset`
    /// ([`decisions::depth_shades`]) and one of `lines` is of such a style.
    fn shades(&self, lines: &Sides<Option<Border>>) -> bool {
        decisions::depth_shades(&self.context.quirks)
            && [lines.top, lines.left, lines.bottom, lines.right]
                .iter()
                .flatten()
                .any(|border| border.depth.is_some())
    }

    /// Paints the own box of a cell in a table with cell spacing at `place`, whose bands are
    /// `[top, left, bottom, right]`, in pieces that match Word's corner-nesting and dash rules:
    /// top band with its corners, bottom band with its corners, then left and right bands between
    /// the inner edges of top and bottom.
    fn box_pieces(&mut self, place: &BoxPlace, [top, left, bottom, right]: &[Option<Band>; 4]) {
        if [top, left, bottom, right]
            .iter()
            .filter_map(|b| b.as_ref())
            .any(|b| b.border().piece.is_some())
        {
            self.box_pieces_with_art(place, [top, left, bottom, right]);
            return;
        }
        let (left_ref, right_ref) = (left.as_ref(), right.as_ref());
        for across in [top.as_ref(), bottom.as_ref()].into_iter().flatten() {
            let number = self.items.len();
            self.push_band_bottom_shadow(across, (place.left, place.right), (left_ref, right_ref));
            self.band_across_left_and_middle(
                (across, number),
                (place.left, place.right),
                (left_ref, right_ref),
                &[],
            );
            self.band_across_right((across, number), right_ref);
        }
        let from = top.as_ref().map_or(place.top, Band::end);
        let to = bottom.as_ref().map_or(place.bottom, Band::start);
        for side in [left_ref, right_ref].into_iter().flatten() {
            self.box_band_side(side, (from, to));
        }
    }

    /// Pushes the solid black bottom and bottom-right shadow rectangles of a shadowed horizontal
    /// bottom [`Band`] in a spaced cell box or table outline.
    fn push_band_bottom_shadow(
        &mut self,
        across: &Band,
        (box_left, box_right): (Length, Length),
        (left, right): (Option<&Band>, Option<&Band>),
    ) {
        if across.outer_first() || !across.border().shadow {
            return;
        }
        let over_left = left
            .filter(|side| box_corners::join(Some(across), Some(side)) == CornerJoin::AcrossOver)
            .map(Band::start);
        let ends = (
            left.map_or(box_left, Band::end),
            right.map_or(box_right, Band::start),
        );
        for item in bottom_shadow_items(across, right, over_left, ends) {
            self.items.push(item);
        }
    }

    /// Paints the left corner and middle span of a horizontal `across` band (top or bottom) of a
    /// spaced cell box or table outline. For [`CornerJoin::AcrossOver`], `across` runs from `left`'s
    /// outer edge; otherwise `depth_pieces` draws the nested/crossed corner and `across` starts at
    /// `left`'s inner edge.
    fn band_across_left_and_middle(
        &mut self,
        (across, number): (&Band, usize),
        (box_left, box_right): (Length, Length),
        (left, right): (Option<&Band>, Option<&Band>),
        column_cuts: &[Length],
    ) {
        let start = match left.map(|side| (box_corners::join(Some(across), Some(side)), side)) {
            Some((CornerJoin::AcrossOver, side)) => side.start(),
            Some((_, side)) => {
                for rect in depth_pieces(across, side) {
                    self.push_corner_rect(across.border(), rect, number);
                }
                side.end()
            }
            None => box_left,
        };
        let end = right.map_or(box_right, Band::start);
        self.across_middle((across, number), (start, end), column_cuts);
    }

    /// Paints the right corner of a horizontal `across` band meeting `right`, if any:
    /// [`over_pieces`] for [`CornerJoin::AcrossOver`], and [`depth_pieces`] for crossed or nested
    /// corners.
    fn band_across_right(&mut self, (across, number): (&Band, usize), right: Option<&Band>) {
        let Some(side) = right else {
            return;
        };
        if box_corners::join(Some(across), Some(side)) == CornerJoin::AcrossOver {
            for rect in over_pieces(across, side) {
                self.push_box_piece((across.border(), number), rect, Direction::Across, false);
            }
        } else {
            for rect in depth_pieces(across, side) {
                self.push_corner_rect(across.border(), rect, number);
            }
        }
    }

    /// Paints the middle horizontal lines of `across` from `start` to `end`, from its outer edge
    /// in. Dashed outer outlines spanning multiple columns restart dashes across a 1-width piece
    /// at each interior column boundary in `column_cuts`.
    fn across_middle(
        &mut self,
        (across, number): (&Band, usize),
        (start, end): (Length, Length),
        column_cuts: &[Length],
    ) {
        if end <= start {
            return;
        }
        let border = across.border();
        let dashed = decisions::table_dash(&self.context.quirks, border.dash).is_some();
        for depth in 0..across.line_count() {
            let Some(line) = across.line_at(depth) else {
                continue;
            };
            let color = across.color(line.index);
            if dashed && !column_cuts.is_empty() {
                let mut at = start;
                for &cut in column_cuts {
                    if cut <= at || cut >= end {
                        continue;
                    }
                    let span = Rect {
                        x: at,
                        y: line.at,
                        width: cut - at,
                        height: line.thickness,
                        color,
                    };
                    self.push_box_piece((border, number), span, Direction::Across, false);
                    let joint_end = (cut + across.width()).min(end);
                    let joint = Rect {
                        x: cut,
                        y: line.at,
                        width: joint_end - cut,
                        height: line.thickness,
                        color,
                    };
                    self.push_box_piece((border, number), joint, Direction::Across, false);
                    at = joint_end;
                }
                if at < end {
                    let tail = Rect {
                        x: at,
                        y: line.at,
                        width: end - at,
                        height: line.thickness,
                        color,
                    };
                    self.push_box_piece((border, number), tail, Direction::Across, false);
                }
            } else {
                let piece = Rect {
                    x: start,
                    y: line.at,
                    width: end - start,
                    height: line.thickness,
                    color,
                };
                self.push_box_piece((border, number), piece, Direction::Across, true);
            }
        }
    }

    /// Paints all lines of vertical band `side` from `from` down to `to`, if `to > from`.
    fn box_band_side(&mut self, side: &Band, (from, to): (Length, Length)) {
        if to <= from {
            return;
        }
        let number = self.items.len();
        let border = side.border();
        let x_shift = if side.outer_first() && border.shadow {
            side.width()
        } else {
            Length::ZERO
        };
        if border.shadow {
            let shadow_x = if side.outer_first() {
                side.start()
            } else {
                side.end()
            };
            self.push_corner_rect(
                border,
                Rect {
                    x: shadow_x,
                    y: from,
                    width: side.width(),
                    height: to - from,
                    color: Rgb::BLACK,
                },
                number,
            );
        }
        for depth in 0..side.line_count() {
            let Some(line) = side.line_at(depth) else {
                continue;
            };
            let piece = Rect {
                x: line.at - x_shift,
                y: from,
                width: line.thickness,
                height: to - from,
                color: side.color(line.index),
            };
            self.push_box_piece((border, number), piece, Direction::Down, true);
        }
    }

    /// Paints a spaced cell box that has at least one piece border (`wave`, `doubleWave`,
    /// `dashDotStroked`): delegates the piece sides to [`piece_borders::piece_items`] and draws any
    /// remaining non-piece sides cleanly around them.
    fn box_pieces_with_art(
        &mut self,
        place: &BoxPlace,
        [top, left, bottom, right]: [&Option<Band>; 4],
    ) {
        let piece_of = |band: &Option<Band>| {
            let border = band.as_ref()?.border();
            let (style, size) = border.piece?;
            Some(PieceSide {
                style,
                size,
                space: border.space,
                color: border.color,
            })
        };
        let sides = Edges {
            left: piece_of(left),
            top: piece_of(top),
            right: piece_of(right),
            bottom: piece_of(bottom),
        };
        let edges = Edges {
            left: left.as_ref().map_or(place.left, Band::start),
            top: top.as_ref().map_or(place.top, Band::start),
            right: right.as_ref().map_or(place.right, Band::end),
            bottom: bottom.as_ref().map_or(place.bottom, Band::end),
        };
        let widths = Edges {
            left: left.as_ref().map_or(Length::ZERO, Band::width),
            top: top.as_ref().map_or(Length::ZERO, Band::width),
            right: right.as_ref().map_or(Length::ZERO, Band::width),
            bottom: bottom.as_ref().map_or(Length::ZERO, Band::width),
        };
        let mut piece_out = Vec::new();
        let missing = piece_borders::piece_items(
            &sides,
            (edges, widths),
            &self.device,
            self.context.art,
            &mut piece_out,
        );
        for item in piece_out {
            self.items.push(item);
        }
        for (style, size) in missing {
            self.push_missing_pieces(style, size);
        }
        let (left_ref, right_ref) = (left.as_ref(), right.as_ref());
        for across in [top.as_ref(), bottom.as_ref()]
            .into_iter()
            .flatten()
            .filter(|b| b.border().piece.is_none())
        {
            let number = self.items.len();
            self.band_across_left_and_middle(
                (across, number),
                (edges.left, edges.right),
                (left_ref, right_ref),
                &[],
            );
            self.band_across_right((across, number), right_ref);
        }
        let from = top.as_ref().map_or(edges.top, Band::end);
        let to = bottom.as_ref().map_or(edges.bottom, Band::start);
        for side in [left_ref, right_ref]
            .into_iter()
            .flatten()
            .filter(|b| b.border().piece.is_none())
        {
            self.box_band_side(side, (from, to));
        }
    }

    /// Records a [`crate::Warning::BorderPiecesNotDrawn`] warning for a missing piece border mask.
    fn push_missing_pieces(&mut self, style: PieceStyle, size: u32) {
        self.output
            .warnings
            .push(crate::Warning::BorderPiecesNotDrawn {
                style: style.name(),
                size,
            });
    }

    /// Pushes one strip of a piece border (`style`, `eighths`) covering `piece` in `direction`, or
    /// records a missing-piece warning when the mask store lacks it.
    fn push_piece_rect(
        &mut self,
        border: Border,
        (style, eighths): (PieceStyle, u32),
        piece: &Rect,
        direction: Direction,
    ) {
        let edges = Edges {
            left: piece.x,
            top: piece.y,
            right: piece.x + piece.width,
            bottom: piece.y + piece.height,
        };
        let side = PieceSide {
            style,
            size: eighths,
            space: border.space,
            color: border.color,
        };
        match piece_borders::piece_strip(
            side,
            edges,
            direction == Direction::Across,
            &self.device,
            self.context.art,
        ) {
            Some(item) => self.items.push(item),
            None => self.push_missing_pieces(style, eighths),
        }
    }

    /// Pushes one piece of a spaced box or outline band, dashing it in `direction` when the target
    /// draws table dashes for `border.dash`. Solid pieces deduplicate when `dedup` is true.
    fn push_box_piece(
        &mut self,
        (border, number): (Border, usize),
        piece: Rect,
        direction: Direction,
        dedup: bool,
    ) {
        if let Some(spec) = border.piece {
            self.push_piece_rect(border, spec, &piece, direction);
            return;
        }
        let dash = decisions::table_dash(&self.context.quirks, border.dash);
        if dash.is_none() {
            if dedup {
                self.push_line((border, number), piece);
            } else {
                self.push_corner_rect(border, piece, number);
            }
            return;
        }
        let edges = Edges {
            left: piece.x,
            top: piece.y,
            right: piece.x + piece.width,
            bottom: piece.y + piece.height,
        };
        let (item, limited) =
            drawn_piece(edges, (dash, piece.color), direction, self.items.count());
        if limited {
            self.output.warnings.push(crate::Warning::LimitReached {
                part: (*self.body_part).clone(),
                limit: crate::warnings::Limit::DashedItems,
            });
        }
        let mark = LineMark {
            dash: None,
            side: Some((number, border)),
            closing: false,
            shadow: false,
        };
        self.items.push_line(item, mark);
    }

    /// Adds a solid corner rectangle unconditionally (without line deduplication, since crossed
    /// corners paint the same square once per meeting side).
    fn push_corner_rect(&mut self, border: Border, rect: Rect, number: usize) {
        if let Some(spec) = border.piece {
            self.push_piece_rect(border, spec, &rect, Direction::Across);
            return;
        }
        let mark = LineMark {
            dash: None,
            side: Some((number, border)),
            closing: false,
            shadow: false,
        };
        self.items.push_line(Item::Rect(rect), mark);
    }

    /// Draws the table's own lines beside row `index` with cell spacing, whose slots on its
    /// page are `slots`, from `top` down to `bottom`, the spacing below the cells' boxes (none
    /// beside a row without cell spacing):
    /// the left and the right line, the line `opening` above the row, and the line below it
    /// where `end` closes the table or its part on the page; of those, the ones that `part`
    /// names, each side line cut at the text top of the cell beside it ([`Self::box_text_top`]).
    /// Each line takes its shade ([`Self::shaded_box`]), and where the outline takes two shades
    /// its lines across come after its side lines, so that they cover the corners. Where it
    /// takes one, the target may paint it in pieces that leave the line above's or below's color
    /// at its corners ([`Self::uses_outline_pieces`]).
    pub(super) fn table_outline(
        &mut self,
        shape: &Shape,
        (index, slots): (usize, &[Slot]),
        (top, bottom): (Length, Length),
        (opening, end): (Option<Border>, OutlineEnd),
        part: OutlinePart,
    ) {
        let Some(spacing) = shape.grid.row_spacing(index) else {
            return;
        };
        let Some(frame) = self.outline_frame(
            shape,
            (index, slots),
            (top, bottom),
            (opening, end),
            spacing,
        ) else {
            return;
        };
        if self.uses_outline_pieces(&frame) {
            self.outline_in_pieces(shape, slots, &frame, part);
        } else {
            self.whole_outline(shape, slots, &frame, part);
        }
    }

    /// Where the table's own lines beside row `index` of a table with cell spacing `spacing`,
    /// whose slots on its page are `slots`, lie from `top` down to `bottom`, with the line
    /// `opening` above the row and the line below it where `end` closes the table or its part on
    /// the page, each line in its shade; `None` without slots.
    fn outline_frame(
        &self,
        shape: &Shape,
        (index, slots): (usize, &[Slot]),
        (top, bottom): (Length, Length),
        (opening, end): (Option<Border>, OutlineEnd),
        spacing: Length,
    ) -> Option<OutlineFrame> {
        let (left_slot, right_slot) = if shape.grid.right_to_left() {
            (slots.last()?, slots.first()?)
        } else {
            (slots.first()?, slots.last()?)
        };
        let (lines, order) = self.outline_lines(shape, index, (opening, end));
        // Each side line is cut at the text top of the cell beside it, within the row.
        let device = self.device;
        let row_end = device.snap(top) + device.snap(bottom - top);
        let at = |slot: &Slot| {
            self.box_text_top(slot, top)
                .clamp(device.snap(top), row_end)
        };
        let cuts = [at(left_slot), at(right_slot)];
        let inner_edges = decisions::cell_box_inner_edges(&self.context.quirks);
        let rtl_shift = spaced_rtl_shift(
            &device,
            left_slot.left,
            shape.grid.right_to_left(),
            spacing > Length::ZERO,
            inner_edges,
        );
        let left_center = left_slot.drawn_left() + left_slot.twip_rest + rtl_shift;
        let right_center = right_slot.drawn_right() + right_slot.twip_rest + rtl_shift;
        let mut x0 = left_center - width(lines.left).div_toward_zero(2);
        let mut x1 = right_center + width(lines.right).div_toward_zero(2);
        // Where the target places cell-box lines by their inner edges, the closing bottom outline
        // always sits flush with the nearest dot of its foot (both `spacing == 0` and
        // `spacing > 0`, single and compound). Where the cells' boxes also touch (`spacing == 0`),
        // the table's top, the row's bottom and the left/right edges lie on their nearest dots too.
        let on_dots = spacing == Length::ZERO && inner_edges;
        let top = if on_dots {
            x0 = device.snap(x0);
            if let Some(right) = lines.right.filter(|border| border.lines().len() == 1) {
                x1 = device.snap(right_center - right.width.div_toward_zero(2))
                    + device.table_line_thickness(right.width);
            }
            device.snap(top)
        } else {
            top
        };
        let closing_top = match end {
            OutlineEnd::Row | OutlineEnd::Page(_) => bottom,
            OutlineEnd::Table => bottom + spacing,
        };
        Some(OutlineFrame {
            lines,
            order,
            across: (x0, x1),
            centers: (left_center, right_center),
            top,
            bottom,
            closing_top,
            cuts,
            on_dots,
            inner_edges,
            gutters: (index, spacing, opening, end),
        })
    }

    /// The table's own lines beside row `index` of a table with cell spacing, with the line
    /// `opening` above the row and the line below it where `end` closes the table or its part on
    /// the page, each in its shade, and when their lines across are painted beside the side
    /// lines.
    fn outline_lines(
        &self,
        shape: &Shape,
        index: usize,
        (opening, end): (Option<Border>, OutlineEnd),
    ) -> (Sides<Option<Border>>, AcrossOrder) {
        let lines = shape.grid.outline(index);
        let closing = match end {
            OutlineEnd::Row => None,
            OutlineEnd::Table => lines.bottom,
            OutlineEnd::Page(line) => line,
        };
        let outline = Sides {
            top: opening,
            bottom: closing,
            ..lines
        };
        (
            self.shaded_box(&outline, ShadedBox::Outline),
            self.across_order(&outline),
        )
    }

    /// Whether the target paints the outline of `frame` in pieces with corners
    /// ([`decisions::spaced_outline_corner_squares`]): where the outline takes one shade.
    fn uses_outline_pieces(&self, frame: &OutlineFrame) -> bool {
        frame.order == AcrossOrder::BeforeSides
            && decisions::spaced_outline_corner_squares(&self.context.quirks)
    }

    /// The `[above, left, below, right]` [`Band`]s of the outline of `frame` at `place` for `part`.
    /// Compound left/right bands center on the table's outer grid lines (`frame.centers`); single
    /// left/right bands keep `place.left` and `place.right_line`.
    fn outline_bands(
        &self,
        frame: &OutlineFrame,
        place: &BoxPlace,
        part: OutlinePart,
    ) -> [Option<Band>; 4] {
        let device = self.device;
        let (top, bottom) = match part {
            OutlinePart::Head => (frame.lines.top, None),
            OutlinePart::Whole | OutlinePart::Rest => (None, frame.lines.bottom),
        };
        let side_band =
            |border: Option<Border>, single_start: Length, center: Length, outer_first: bool| {
                let border = border?;
                let parts = table_drawn_parts(&device, border);
                let start = if border.lines().len() == 1
                    && !has_shadow_or_space(border)
                    && (frame.on_dots || !frame.inner_edges)
                {
                    single_start
                } else {
                    let total = table_band_width(&device, border);
                    let base = if outer_first || !frame.inner_edges || frame.on_dots {
                        centered(&device, center, total)
                    } else {
                        let dots = device.count(total, Rounding::TowardZero);
                        device.snap(center) - device.dots(dots / 2)
                    };
                    if outer_first {
                        base + table_shadow_width(&device, border)
                    } else {
                        base + device.snap(border.space)
                    }
                };
                Some(Band::from_parts(border, &parts, start, outer_first))
            };
        let across_band = |border: Option<Border>, start: Length, outer_first: bool| {
            let border = border?;
            let parts = table_drawn_parts(&device, border);
            let shift = if outer_first {
                table_shadow_width(&device, border)
            } else {
                Length::ZERO
            };
            Some(Band::from_parts(border, &parts, start + shift, outer_first))
        };
        [
            across_band(top, place.top, true),
            side_band(frame.lines.left, place.left, frame.centers.0, true),
            across_band(bottom, place.bottom_line, false),
            side_band(frame.lines.right, place.right_line, frame.centers.1, false),
        ]
    }

    /// Draws the table's own lines of `frame` that `part` names in whole lines: in the head, the
    /// left line's head, then the right line's, with the line above before the right line's
    /// head or after both; else the lines across before or after the fills of the spacing
    /// between the cells `slots` of `shape` and the side lines, as the outline's order says.
    fn whole_outline(
        &mut self,
        shape: &Shape,
        slots: &[Slot],
        frame: &OutlineFrame,
        part: OutlinePart,
    ) {
        let head = part == OutlinePart::Head;
        let across = OutlineAcross {
            top: frame.lines.top.filter(|_| part != OutlinePart::Rest),
            closing: frame.lines.bottom.filter(|_| !head),
            ends: frame.across,
            tops: (frame.top, frame.closing_top),
            closing_on_dots: frame.inner_edges,
            order: frame.order,
        };
        if head {
            let [left_cut, right_cut] = frame.cuts.map(|at| Some(SideCut::Above(at)));
            let (top, bottom, (left, right)) = (frame.top, frame.bottom, frame.centers);
            self.side_line((frame.lines.left, left), (top, bottom - top), left_cut);
            self.outline_across(&across, AcrossOrder::BeforeSides);
            self.side_line((frame.lines.right, right), (top, bottom - top), right_cut);
            self.outline_across(&across, AcrossOrder::AfterSides);
            return;
        }
        self.outline_across(&across, AcrossOrder::BeforeSides);
        self.outline_gutters(shape, slots, frame);
        self.outline_bottom_sides(frame, part);
        self.outline_across(&across, AcrossOrder::AfterSides);
    }

    /// Draws the table's own lines of `frame` that `part` names in pieces: in the head, those of
    /// [`Self::outline_head`]; else the line above whole where `part` is [`OutlinePart::Whole`],
    /// the fills of the spacing between the cells `slots` of `shape`, as each cell's come before
    /// the table's left line, and the pieces of [`Self::outline_rest`].
    fn outline_in_pieces(
        &mut self,
        shape: &Shape,
        slots: &[Slot],
        frame: &OutlineFrame,
        part: OutlinePart,
    ) {
        let device = self.device;
        let interior = slots.len().saturating_sub(1);
        let cuts: Vec<Length> = if shape.grid.right_to_left() {
            slots
                .iter()
                .rev()
                .take(interior)
                .map(|slot| device.snap(slot.right))
                .collect()
        } else {
            slots
                .iter()
                .take(interior)
                .map(|slot| device.snap(slot.drawn_right()))
                .collect()
        };
        if part == OutlinePart::Head {
            let place = frame.place(&device, frame.bottom - frame.top, frame.bottom);
            let bands = self.outline_bands(frame, &place, part);
            self.outline_head(&place, &bands, frame.cuts, &cuts);
            return;
        }
        if part == OutlinePart::Whole
            && let Some(border) = frame.lines.top
        {
            let (x0, x1) = frame.across;
            let at = Point {
                x: x0,
                y: frame.top,
            };
            self.border_rect(border, at, x1 - x0, Direction::Across);
        }
        self.outline_gutters(shape, slots, frame);
        let foot = frame.closing_top + width(frame.lines.bottom);
        let end_y = if frame.inner_edges {
            device.snap(foot)
        } else {
            foot
        };
        let bottom_line = frame.lines.bottom.map_or(Length::ZERO, |border| {
            device.snap(Self::closing_start(
                &device,
                frame.closing_top,
                border,
                frame.inner_edges,
            ))
        });
        let place = frame.place(&device, end_y - frame.top, bottom_line);
        let bands = self.outline_bands(frame, &place, part);
        let from = match part {
            OutlinePart::Rest => frame.cuts,
            OutlinePart::Head | OutlinePart::Whole => [place.top; 2],
        };
        self.outline_rest(&place, &bands, from, &cuts);
    }

    /// Fills the spacing between the cells `slots` of `shape` beside the row of `frame`
    /// ([`Self::table_gutters`]).
    fn outline_gutters(&mut self, shape: &Shape, slots: &[Slot], frame: &OutlineFrame) {
        let (index, spacing, opening, end) = frame.gutters;
        self.table_gutters(
            shape,
            (index, slots, spacing),
            (frame.top, frame.bottom, frame.closing_top),
            (opening, frame.lines.left, frame.lines.right, end),
        );
    }

    /// Draws the side lines of `frame` whole, below the cuts where `part` is
    /// [`OutlinePart::Rest`], down to the foot of the line below them, or to the row's bottom
    /// without one.
    fn outline_bottom_sides(&mut self, frame: &OutlineFrame, part: OutlinePart) {
        let foot = frame.closing_top + width(frame.lines.bottom);
        let end_y = if frame.inner_edges {
            self.device.snap(foot)
        } else {
            foot
        };
        let [left_cut, right_cut] = frame.cuts.map(|at| match part {
            OutlinePart::Rest => Some(SideCut::Below(at)),
            OutlinePart::Head | OutlinePart::Whole => None,
        });
        let (top, (left, right)) = (frame.top, frame.centers);
        self.side_line((frame.lines.left, left), (top, end_y - top), left_cut);
        self.side_line((frame.lines.right, right), (top, end_y - top), right_cut);
    }

    /// When the table's outline of a table with cell spacing, of the lines `outline`, paints its
    /// lines across: after its side lines where it takes two shades ([`Self::shades`]), so that
    /// they cover the corners, else before them.
    fn across_order(&self, outline: &Sides<Option<Border>>) -> AcrossOrder {
        if self.shades(outline) {
            AcrossOrder::AfterSides
        } else {
            AcrossOrder::BeforeSides
        }
    }

    /// Draws the lines across of the table's outline `across`, the line above and the closing
    /// line, where they are painted at the point `at` of the outline's order.
    fn outline_across(&mut self, across: &OutlineAcross, at: AcrossOrder) {
        if across.order != at {
            return;
        }
        let (x0, x1) = across.ends;
        let (top, closing_top) = across.tops;
        if let Some(border) = across.top {
            self.border_rect(border, Point { x: x0, y: top }, x1 - x0, Direction::Across);
        }
        if let Some(border) = across.closing {
            self.closing_line((x0, x1), closing_top, border, across.closing_on_dots);
        }
    }

    /// Paints the table's own lines beside the top of a row of a table with cell spacing at
    /// `place`, whose bands are `[above, left, _, right]`, in Word's draw order: left head with
    /// top-left corner, top middle, right head with top-right corner.
    fn outline_head(
        &mut self,
        place: &BoxPlace,
        [above, left, _, right]: &[Option<Band>; 4],
        [left_cut, right_cut]: [Length; 2],
        column_cuts: &[Length],
    ) {
        let number = self.items.len();
        if let Some(side) = left {
            self.outline_head_side(
                side,
                above.as_ref(),
                place.down_to(left_cut),
                place.top,
                number,
            );
        }
        if let Some(a) = above {
            let start = left.as_ref().map_or(place.left, Band::end);
            let end = right.as_ref().map_or(place.right, Band::start);
            self.across_middle((a, number), (start, end), column_cuts);
        }
        if let Some(side) = right {
            self.outline_head_side(
                side,
                above.as_ref(),
                place.down_to(right_cut),
                place.top,
                number,
            );
        }
    }

    /// Paints one side's head (`left` or `right`) down to `cut` together with its top corner where
    /// it meets `above`, if any.
    fn outline_head_side(
        &mut self,
        side: &Band,
        above: Option<&Band>,
        cut: Length,
        row_top: Length,
        number: usize,
    ) {
        let Some(a) = above else {
            self.box_band_side(side, (row_top, cut));
            return;
        };
        if box_corners::join(Some(a), Some(side)) == CornerJoin::AcrossOver {
            self.box_band_side(side, (a.end(), cut));
            for rect in over_pieces(a, side) {
                self.push_box_piece((a.border(), number), rect, Direction::Across, false);
            }
        } else {
            let side_number = self.items.len();
            let down_end = cut.max(a.end());
            for depth in 0..a.line_count().max(side.line_count()) {
                let (a_line, s_line) = (a.line_at(depth), side.line_at(depth));
                let colors = piece_colors(a, side, (a_line, s_line));
                if let Some(line) = s_line {
                    let from = a_line.map_or(a.start(), |other| other.outer);
                    if down_end > from {
                        let piece = Rect {
                            x: line.at,
                            y: from,
                            width: line.thickness,
                            height: down_end - from,
                            color: colors.0,
                        };
                        self.push_box_piece(
                            (side.border(), side_number),
                            piece,
                            Direction::Down,
                            false,
                        );
                    }
                }
                if let Some(line) = a_line {
                    let from = s_line.map_or(side.start(), |other| other.outer);
                    let (l, r) = ordered(from, side.inner_edge(), side.end());
                    let corner = Rect {
                        x: l,
                        y: line.at,
                        width: r - l,
                        height: line.thickness,
                        color: colors.1,
                    };
                    self.push_corner_rect(a.border(), corner, number);
                }
            }
        }
    }

    /// Paints the table's own lines beside the rest of a row of a table with cell spacing at
    /// `place`, whose bands are `[_, left, below, right]`: left side down to `below`'s top, bottom
    /// line with its left corner, right side down to `below`'s top, and bottom-right corner.
    fn outline_rest(
        &mut self,
        place: &BoxPlace,
        [_, left, below, right]: &[Option<Band>; 4],
        [left_from, right_from]: [Length; 2],
        column_cuts: &[Length],
    ) {
        let end = below.as_ref().map_or(place.bottom, Band::start);
        if let Some(side) = left {
            self.box_band_side(side, (place.down_to(left_from), end));
        }
        let number = self.items.len();
        if let Some(b) = below {
            self.push_band_bottom_shadow(
                b,
                (place.left, place.right),
                (left.as_ref(), right.as_ref()),
            );
            self.band_across_left_and_middle(
                (b, number),
                (place.left, place.right),
                (left.as_ref(), right.as_ref()),
                column_cuts,
            );
        }
        if let Some(side) = right {
            self.box_band_side(side, (place.down_to(right_from), end));
        }
        if let Some(b) = below {
            self.band_across_right((b, number), right.as_ref());
        }
    }

    /// The text top on the dots of the cell `slot` of a table with cell spacing, in a row whose
    /// top is `top`: the inner edge of the top line of the cell's own box, where
    /// [`Self::cell_box`] draws it, and below it the cell's top margin in whole dots; the box's
    /// top on its dot where the cell has no top line. The row's top where the cell has no box.
    fn box_text_top(&self, slot: &Slot, top: Length) -> Length {
        let Some(gaps) = slot.gaps else {
            return top;
        };
        let device = self.device;
        let place = self.cell_box_place(slot, gaps, (top, top));
        let line_end = slot.borders.top.map_or_else(
            || device.snap(place.top),
            |border| border_drawn_end(&device, border, place.top),
        );
        line_end + device.snap(slot.margins.top)
    }

    /// Draws a side line of the table, if any, centered on `center`, from `top` down `length`,
    /// each of its lines where [`Self::border_rect`] puts it, or with `cut` only the part of each
    /// line above the cut or from the cut down.
    fn side_line(
        &mut self,
        (border, center): (Option<Border>, Length),
        (top, length): (Length, Length),
        cut: Option<SideCut>,
    ) {
        let Some(border) = border else {
            return;
        };
        let start = Point {
            x: center - border.width.div_toward_zero(2),
            y: top,
        };
        let Some(cut) = cut else {
            self.border_rect(border, start, length, Direction::Down);
            return;
        };
        let device = self.device;
        let number = self.items.len();
        for ((offset, thickness), color) in border.lines().into_iter().zip(border.line_colors()) {
            let x = device.snap(start.x + offset);
            let y0 = device.snap(start.y);
            let y1 = y0 + device.snap(length);
            let (from, to) = match cut {
                SideCut::Above(at) => (y0, at.clamp(y0, y1)),
                SideCut::Below(at) => (at.clamp(y0, y1), y1),
            };
            if to > from {
                let at = Point { x, y: from };
                let thick = device.table_line_thickness(thickness);
                self.push_line((border, number), line_rect(color, at, thick, to - from));
            }
        }
    }

    /// Paints the cell-spacing gutters around each real cell of row `index` when `spacing` is
    /// positive and the row has a table-level shading fill, strictly inside the table's outer
    /// borders and outside each cell's own border box.
    fn table_gutters(
        &mut self,
        shape: &Shape,
        (index, slots, spacing): (usize, &[Slot], Length),
        (top, bottom, closing_top): (Length, Length, Length),
        (opening, table_left, table_right, end): (
            Option<Border>,
            Option<Border>,
            Option<Border>,
            OutlineEnd,
        ),
    ) {
        let Some(fill) = (spacing > Length::ZERO && bottom > top)
            .then(|| shape.grid.table_shading(index))
            .flatten()
        else {
            return;
        };
        let device = self.device;
        let sy0 = opening.map_or_else(|| device.snap(top), |b| border_drawn_end(&device, b, top));
        let sy1 = device.snap(closing_top);
        if sy1 <= sy0 {
            return;
        }
        let content_bottom = bottom - Shape::bottoms(slots);
        let min_left = slots.iter().map(|s| s.left).min().unwrap_or(Length::ZERO);
        let max_right = slots.iter().map(|s| s.right).max().unwrap_or(Length::ZERO);
        // The table's lines are drawn their shift right of the exact grid lines.
        let shift = slots.first().map_or(Length::ZERO, |slot| slot.drawn_shift);
        let (drawn_left, drawn_right) = (min_left + shift, max_right + shift);
        let outer_left = table_left.map_or_else(
            || device.snap(drawn_left),
            |b| border_drawn_end(&device, b, drawn_left - b.width.div_toward_zero(2)),
        );
        let outer_right = table_right.map_or_else(
            || device.snap(drawn_right),
            |b| device.snap(drawn_right - b.width.div_toward_zero(2)),
        );
        let band = GutterBand {
            top,
            content_bottom,
            sy0,
            sy1,
            min_left,
            max_right,
            outer_left,
            outer_right,
            row_continues: matches!(end, OutlineEnd::Row),
            fill,
        };
        for slot in slots {
            self.cell_gutters(slot, band);
        }
    }

    /// Paints the up to four non-overlapping cell-spacing gutter rectangles around one `slot`.
    fn cell_gutters(&mut self, slot: &Slot, band: GutterBand) {
        let Some(gaps) = slot.gaps else {
            return;
        };
        let device = self.device;
        let place = self.cell_box_place(slot, gaps, (band.top, band.content_bottom));
        let sx0 = if slot.left == band.min_left {
            band.outer_left
        } else {
            device.snap(slot.drawn_left())
        };
        let sx1 = if slot.right == band.max_right {
            band.outer_right
        } else {
            device.snap(slot.drawn_right())
        };
        let bx0 = device.snap(place.left);
        let bx1 = slot.borders.right.map_or_else(
            || device.snap(place.right),
            |b| border_drawn_end(&device, b, place.right_line),
        );
        let by0 = device.snap(place.top);
        let by1 = slot.borders.bottom.map_or_else(
            || device.snap(place.bottom),
            |b| border_drawn_end(&device, b, place.bottom_line),
        );
        let open_above = slot.joined_above();
        let open_below = slot.merged_below && band.row_continues;
        let vy0 = if open_above {
            band.sy0
        } else {
            by0.clamp(band.sy0, band.sy1)
        };
        let vy1 = if open_below {
            band.sy1
        } else {
            by1.clamp(vy0, band.sy1)
        };
        let rects = [
            (!open_above).then_some((sx0, band.sy0, sx1, vy0)),
            (!open_below).then_some((sx0, vy1, sx1, band.sy1)),
            Some((sx0, vy0, bx0.min(sx1), vy1)),
            Some((bx1.max(sx0), vy0, sx1, vy1)),
        ];
        for (x0, y0, x1, y1) in rects.into_iter().flatten() {
            if x1 > x0 && y1 > y0 {
                self.items
                    .push(shading_fill_item((x0, y0, x1 - x0, y1 - y0), band.fill));
            }
        }
    }

    /// Draws `border`, the table's own line that closes it or its part on the page, from `x0` to
    /// `x1` across and down from `top`, where [`Self::closing_start`] puts it.
    fn closing_line(
        &mut self,
        (x0, x1): (Length, Length),
        top: Length,
        border: Border,
        on_dots: bool,
    ) {
        let at = Self::closing_start(&self.device, top, border, on_dots);
        self.border_rect(border, Point { x: x0, y: at }, x1 - x0, Direction::Across);
    }

    /// Where the table's own line `border` that closes it or its part on the page below `top`
    /// starts: at `top`, or where `closing_on_dots` holds or `border` carries shadow/space, its
    /// drawn width (plus shadow) above the nearest dot of its foot.
    fn closing_start(
        device: &Device,
        top: Length,
        border: Border,
        closing_on_dots: bool,
    ) -> Length {
        if closing_on_dots || has_shadow_or_space(border) {
            let drawn = table_drawn_width(device, border) + table_shadow_width(device, border);
            device.snap(top + width(Some(border))) - drawn
        } else {
            top
        }
    }

    /// Draws the bottom border of a cell below `y`, from the left edge of the line on the left
    /// of the cell to the right edge of the line on its right, as a line that closes the table
    /// or its part on a page, whose dashes start early where the target does unless the cell's
    /// row runs from right to left or a merged region comes down into it or goes on below it
    /// (`Slot::closing_start`).
    pub(super) fn bottom_line(&mut self, slot: &Slot, y: Length) {
        self.cell_bottom_line(
            slot,
            y,
            slot.closing_start == ClosingStart::Lead,
            None,
            true,
        );
    }

    /// Draws the bottom border of a cell below `y` with optional pre-resolved horizontal ends.
    fn bottom_line_with_ends(
        &mut self,
        slot: &Slot,
        y: Length,
        ends: Option<(Length, Length)>,
        outer_right: bool,
    ) {
        self.cell_bottom_line(
            slot,
            y,
            slot.closing_start == ClosingStart::Lead,
            ends,
            outer_right,
        );
    }

    /// Draws the bottom border of a cell below `y` as [`Self::bottom_line`] does, as a line
    /// inside the table, below a cell that no cell of the next row lies under.
    pub(super) fn inner_bottom_line(&mut self, slot: &Slot, y: Length) {
        self.cell_bottom_line(slot, y, false, None, true);
    }

    /// Draws the bottom border of a cell below `y`, marked as a line that closes the table or
    /// its part on a page where `closing` says so.
    fn cell_bottom_line(
        &mut self,
        slot: &Slot,
        y: Length,
        closing: bool,
        ends: Option<(Length, Length)>,
        outer_right: bool,
    ) {
        if let Some(border) = slot.borders.bottom {
            let number = self.items.len();
            for (line, is_shadow) in self.bottom_rects(slot, border, y, ends, outer_right) {
                if is_shadow {
                    self.push_shadow_rect(line);
                } else {
                    self.push_marked_line((border, number), line, closing);
                }
            }
        }
    }

    /// Draws the line below the cells `slots` of a page's last row at `y`, where the table goes
    /// on to the next page: each cell's bottom border ([`Self::bottom_line`]). On a target that
    /// cuts the lines of a page's part of a table at their junctions (`PagePartJunctions::Cut`),
    /// the row's vertical lines run on through that line, as those of the table's last row run
    /// through its bottom line ([`Self::cell_borders`]), and the line and those ends are cut at
    /// their junctions ([`Self::split_at_junctions`]).
    pub(super) fn foot_line(&mut self, slots: &[Slot], y: Length, part: &f_office_warnings::Name) {
        let from = self.items.len();
        for slot in slots {
            self.bottom_line(slot, y);
        }
        if decisions::page_part_junctions(&self.context.quirks) {
            let ends = self.items.len();
            let mut above = Vec::new();
            for slot in slots {
                self.foot_line_ends(slot, y, &mut above);
            }
            self.split_lines_at_junctions((from, ends), &above, part);
        }
    }

    /// Draws each vertical line of `slot`'s cell on from `y`, the bottom of a page's last row
    /// where the line ends, to the end of the cell's bottom border below `y`
    /// ([`Self::bottom_end`]), where the cell draws one. Where that border starts below `y`,
    /// the line that the row drew runs on to the border's top in one piece
    /// ([`Self::run_on_to`]), and its end starts there. Adds to `above` the left edge and top
    /// of each end that a line of the row runs on into.
    fn foot_line_ends(&mut self, slot: &Slot, y: Length, above: &mut Vec<Point>) {
        let Some(bottom) = slot.borders.bottom else {
            return;
        };
        let start = self.device.snap(y);
        let top = (self.bottom_parts(bottom, y).first())
            .map_or(start, |part| part.start)
            .max(start);
        let end = self.bottom_end(bottom, y);
        for (border, side) in [
            (slot.borders.left, CellSide::Left),
            (slot.borders.right, CellSide::Right),
        ] {
            let Some(border) = border else { continue };
            let number = self.items.len();
            for (&line, color) in slot.sides.parts(side).iter().zip(border.line_colors()) {
                let found = self.run_on_to(border, color, line, (start, top));
                let at = Point {
                    x: line.start,
                    y: found.unwrap_or(start),
                };
                if found.is_some() {
                    above.push(at);
                }
                self.push_line(
                    (border, number),
                    line_rect(color, at, line.thick, end - at.y),
                );
            }
        }
    }

    /// Lengthens the vertical line of `border` at `line` that ends at `start`, the last one
    /// drawn, down to `top`, so that it runs on in one piece to the top of the line at a
    /// page's foot. Gives where the line now ends, `top`, also when another cell that shares
    /// it lengthened it, or `None` where the line is drawn with dashes or where no such line
    /// is drawn.
    fn run_on_to(
        &mut self,
        border: Border,
        color: Rgb,
        line: LinePart,
        (start, top): (Length, Length),
    ) -> Option<Length> {
        if decisions::table_dash(&self.context.quirks, border.dash).is_some() {
            return None;
        }
        let found = (self.items.placed(0..self.items.len()))
            .filter_map(|(at, item)| match item {
                Item::Rect(r)
                    if (r.x, r.width, r.color) == (line.start, line.thick, color)
                        && [start, top].contains(&(r.y + r.height)) =>
                {
                    Some((at, r.y + r.height))
                }
                _ => None,
            })
            .last();
        let (at, bottom) = found?;
        if bottom != top
            && let Some(Item::Rect(r)) = self.items.item_mut(at)
        {
            r.height = top - r.y;
        }
        Some(top)
    }

    /// Cuts the lines that a row, or a part of a row, drew from item `from` on at their
    /// junctions ([`Self::split_at_junctions`]), with the vertical lines of the row above
    /// `above` that run on into it, unless cell spacing gives each of its cells `slots` a box
    /// of its own. Gives the left edge and bottom of its vertical lines for the row below, or
    /// none.
    pub(super) fn cut_at_junctions(
        &mut self,
        from: usize,
        above: &[Point],
        slots: &[Slot],
        part: &f_office_warnings::Name,
    ) -> Vec<Point> {
        if slots.iter().all(|slot| slot.gaps.is_none()) {
            self.split_at_junctions(from, above, part)
        } else {
            Vec::new()
        }
    }

    /// Draws the lines of the cells `slots` of a part of a row that splits between pages, over
    /// `span` and as the part that ends the table or its page when `last` says so
    /// ([`Self::cell_borders`]). On a target that does (`PagePartJunctions::Cut`), cuts them at
    /// their junctions with the vertical lines `above` of the row above, which run on into the
    /// part, as a whole row's lines are ([`Self::cut_at_junctions`]), and gives the left edge
    /// and bottom of the part's vertical lines for the row below. Elsewhere leaves the lines
    /// whole and gives `None`.
    pub(super) fn part_borders(
        &mut self,
        slots: &[Slot],
        (span, last): ((RowTop, Length), bool),
        above: &[Point],
        part: &f_office_warnings::Name,
    ) -> Option<Vec<Point>> {
        let from = self.items.len();
        for slot in slots {
            self.cell_borders(slot, span, last);
        }
        let lines = decisions::page_part_junctions(&self.context.quirks)
            .then(|| self.cut_at_junctions(from, above, slots, part));
        // On a target that paints them, each filled cell's top margin is painted again after the
        // part's lines, as in a whole row.
        let top = span.0;
        if let Some(inner) =
            decisions::part_top_bands(&self.context.quirks, top.at + Shape::top_part(slots))
        {
            self.top_bands(slots, (top, inner), from);
        }
        self.part_diagonals(slots, span, last);
        lines
    }

    /// Takes back the bottom border line that [`Self::bottom_line`] drew below `slot`'s cell
    /// at `y`, each of its rectangles that still stands among the border lines, so that the
    /// line of another border can stand there alone.
    pub(super) fn take_back_bottom_line(&mut self, slot: &Slot, y: Length) {
        if let Some(border) = slot.borders.bottom {
            for (line, _) in self.bottom_rects(slot, border, y, None, true) {
                if let Some(at) = self.items.place_of_line(&Item::Rect(line)) {
                    self.items.take_out(at);
                }
            }
        }
    }

    /// Each rectangle of the bottom border `border` of `slot`'s cell below `y`, paired with
    /// whether it is a solid black shadow rectangle (`true`) or a border line (`false`).
    fn bottom_rects(
        &self,
        slot: &Slot,
        border: Border,
        y: Length,
        ends: Option<(Length, Length)>,
        outer_right: bool,
    ) -> Vec<(Rect, bool)> {
        let (x0, x1) = ends.unwrap_or_else(|| Self::across_ends(slot, border));
        let (left, length) = (self.device.snap(x0), self.device.snap(x1 - x0));
        let parts = self.bottom_parts(border, y);
        let mut rects = Vec::new();
        if border.shadow {
            let shadow_y = parts
                .last()
                .copied()
                .map_or_else(|| self.device.snap(y), LinePart::end);
            let shadow_h = table_shadow_width(&self.device, border);
            let left_inner = slot
                .sides
                .edge(CellSide::Left, LineEdge::Inner)
                .unwrap_or(x0);
            let sx0 = self.device.snap(left_inner.max(x0));
            let right_outer = slot
                .sides
                .edge(CellSide::Right, LineEdge::Outer)
                .unwrap_or(x1);
            let sx1 = self
                .device
                .snap(if outer_right { right_outer.max(x1) } else { x1 });
            if sx1 > sx0 && shadow_h > Length::ZERO {
                rects.push((
                    line_rect(
                        Rgb::BLACK,
                        Point {
                            x: sx0,
                            y: shadow_y,
                        },
                        sx1 - sx0,
                        shadow_h,
                    ),
                    true,
                ));
            }
            if outer_right && let Some(right_shadow) = slot.sides.shadow(CellSide::Right) {
                let top_y = self.bottom_band_top(border, y);
                let cap_h = shadow_y + shadow_h - top_y;
                if cap_h > Length::ZERO {
                    rects.push((
                        line_rect(
                            Rgb::BLACK,
                            Point {
                                x: right_shadow.start,
                                y: top_y,
                            },
                            right_shadow.thick,
                            cap_h,
                        ),
                        true,
                    ));
                }
            }
        }
        rects.extend(
            parts
                .iter()
                .copied()
                .zip(border.line_colors())
                .map(|(part, color)| {
                    (
                        line_rect(
                            color,
                            Point {
                                x: left,
                                y: part.start,
                            },
                            length,
                            part.thick,
                        ),
                        false,
                    )
                }),
        );
        rects
    }

    /// Adds a border line from `start` that runs in `direction` for a length on the device
    /// grid, as wide as the target's quirk `TableLines` says.
    fn border_rect(&mut self, border: Border, start: Point, length: Length, direction: Direction) {
        let device = self.device;
        let number = self.items.len();
        for ((offset, thickness), color) in border.lines().into_iter().zip(border.line_colors()) {
            let thick = device.table_line_thickness(thickness);
            let line = match direction {
                Direction::Down => {
                    let at = Point {
                        x: device.snap(start.x + offset),
                        y: device.snap(start.y),
                    };
                    line_rect(color, at, thick, device.snap(length))
                }
                Direction::Across => {
                    let at = Point {
                        x: device.snap(start.x),
                        y: device.snap(start.y + offset),
                    };
                    line_rect(color, at, device.snap(length), thick)
                }
            };
            self.push_line((border, number), line);
        }
    }

    /// Splits the lines that a row drew from item `from` on at their junctions, as Word draws
    /// them: each horizontal line runs between the junctions, each vertical line between them,
    /// and each junction is a square of its own, drawn once for every line that ends there and
    /// at least once. Two vertical lines that lie on each other are one line
    /// ([`drawn_once`]). A piece of a line that is to be drawn with dashes is drawn as its
    /// dashes from its left or top end ([`drawn_piece`]); a square is drawn whole. `above` holds
    /// the left edge and bottom of the vertical lines of the row above, which run on into this
    /// row. Gives the same for this row. A piece whose dashes would take the page beyond
    /// [`MAX_DASHED_PAGE_ITEMS`](crate::params::MAX_DASHED_PAGE_ITEMS) items is drawn whole,
    /// with the warning `limit-reached` for the table's part `part`, and so are all lines of a
    /// row whose edges a length does not reach ([`drawn_lines`]).
    pub(super) fn split_at_junctions(
        &mut self,
        from: usize,
        above: &[Point],
        part: &f_office_warnings::Name,
    ) -> Vec<Point> {
        let all = self.items.len();
        self.split_lines_at_junctions((from, all), above, part)
    }

    /// The joints of the lines `horizontal` across and `vertical` down whose sides have more
    /// than one line, on a target whose lines nest at such a joint, with the dashed sides where
    /// the target joins those too; none on another target.
    fn nested_joints(
        &self,
        horizontal: &[DrawnLine],
        vertical: &[DrawnLine],
        above: &[Point],
    ) -> Vec<joints::Joint> {
        if decisions::nested_table_joints(&self.context.quirks) {
            let dashed = decisions::joined_dashed_table_joints(&self.context.quirks);
            joints::joints(horizontal, vertical, above, dashed)
        } else {
            Vec::new()
        }
    }

    /// Splits the lines from item `from` on at their junctions, as
    /// Paints one kept cut segment `piece` of `line` in `direction`, either as a tiled piece
    /// border strip or as a solid/dashed rectangle; returns `true` when the dashed-items limit
    /// was reached.
    fn emit_split_piece(
        &mut self,
        (line, piece, direction): (&DrawnLine, Edges<Length>, Direction),
        (cell_cuts, lead, squares): (&[CellCut], Option<Length>, &[Junction]),
        (held, painted_so_far): (usize, &mut usize),
        placed: &mut Vec<(Edges<Length>, Direction, Item)>,
    ) -> bool {
        if let Some((style, size)) = line.piece() {
            let ps = PieceSide {
                style,
                size,
                space: Length::ZERO,
                color: Color::Rgb([line.color.r, line.color.g, line.color.b]),
            };
            match piece_borders::piece_strip(
                ps,
                piece,
                direction == Direction::Across,
                &self.device,
                self.context.art,
            ) {
                Some(item) => {
                    *painted_so_far += painted(&item);
                    placed.push((piece, direction, item));
                }
                None => self.push_missing_pieces(style, size),
            }
            return false;
        }
        let piece = started(piece, (line, direction), (cell_cuts, lead, squares));
        let (item, limited) = drawn_piece(
            piece,
            (line.dash, line.color),
            direction,
            held + *painted_so_far,
        );
        *painted_so_far += painted(&item);
        placed.push((piece, direction, item));
        limited
    }

    /// Splits a row's borders at crossings and draws them in Word's order. Same as
    /// [`Self::split_at_junctions`] does, where the items from `down` on are ends of vertical
    /// lines through a line across, which run down whatever their shape ([`by_direction`]).
    fn split_lines_at_junctions(
        &mut self,
        (from, down): (usize, usize),
        above: &[Point],
        part: &f_office_warnings::Name,
    ) -> Vec<Point> {
        let items = self.items.placed(from..self.items.len());
        let Some(lines) = drawn_lines(items, |at| self.items.line_mark(at)) else {
            self.output.warnings.push(crate::Warning::LimitReached {
                part: part.clone(),
                limit: crate::warnings::Limit::LineRange,
            });
            return Vec::new();
        };
        let (shadows, lines): (Vec<_>, Vec<_>) =
            lines.into_iter().partition(|(_, is_shadow, _)| *is_shadow);
        let (horizontal, vertical) = by_direction(
            lines.into_iter().map(|(at, _, line)| (at, line)).collect(),
            down,
        );
        let lead = decisions::closing_dash_lead(&self.context.quirks);
        let cell_cuts = decisions::cell_dash_cuts(&self.context.quirks, ())
            .map_or_else(Vec::new, |()| cell_cuts(&horizontal, &vertical, lead));
        let horizontal = joined(horizontal);
        let drawn = drawn_once(&vertical);
        let owned = decisions::owned_junction_squares(&self.context.quirks);
        let compound_corners = decisions::joined_dashed_table_joints(&self.context.quirks);
        let squares = junctions(
            &horizontal,
            &drawn,
            above,
            (owned, compound_corners),
            Some(&self.device),
        );
        let joints = self.nested_joints(&horizontal, &drawn, above);
        let order = SquareOrder::of(&squares);
        let rooms: Vec<Junction> = cell_cuts.iter().map(|cell_cut| cell_cut.room).collect();
        let dashed_order = SquareOrder::of(&[squares.as_slice(), &rooms].concat());
        let held = self.items.count_before(from);
        let mut placed: Vec<(Edges<Length>, Direction, Item)> = Vec::new();
        let mut painted_so_far = 0;
        let mut whole = false;
        for (lines, direction) in [(&horizontal, Direction::Across), (&drawn, Direction::Down)] {
            for line in lines {
                let order = if line.dash.is_some() && direction == Direction::Across {
                    &dashed_order
                } else {
                    &order
                };
                let side = line.side.map(|(number, _)| number);
                for piece in cut(line.edges, order, direction)
                    .into_iter()
                    .filter(|&piece| joints::keeps(&joints, side, piece))
                {
                    whole |= self.emit_split_piece(
                        (line, piece, direction),
                        (&cell_cuts, lead, &squares),
                        (held, &mut painted_so_far),
                        &mut placed,
                    );
                }
            }
        }
        if whole {
            self.output.warnings.push(crate::Warning::LimitReached {
                part: part.clone(),
                limit: crate::warnings::Limit::DashedItems,
            });
        }
        let mut missing_pieces = Vec::new();
        placed.extend(placed_squares(
            &squares,
            &cell_cuts,
            &joints,
            (&self.device, self.context.art, &mut missing_pieces),
            held + painted_so_far,
        ));
        for (style, size) in missing_pieces {
            self.push_missing_pieces(style, size);
        }
        if owned {
            in_drawing_order(&mut placed);
        }
        self.items.cut(from);
        self.items
            .extend_lines(shadows.into_iter().map(|(_, _, s)| {
                Item::Rect(Rect {
                    x: s.edges.left,
                    y: s.edges.top,
                    width: s.edges.width(),
                    height: s.edges.height(),
                    color: s.color,
                })
            }));
        self.items
            .extend_lines(placed.into_iter().map(|(_, _, item)| item));
        vertical
            .iter()
            .map(|v| Point {
                x: v.edges.left,
                y: v.edges.bottom,
            })
            .collect()
    }

    /// Adds one filled rectangle of a border, once: two cells side by side give the same line
    /// between them, and Word draws it once. Only the border lines on the items being filled
    /// count ([`PageItems`]). The line keeps the dashes of the border's style where the
    /// target draws a table's lines of a dash style as their dashes, and the side `number` of
    /// the lines that one side of a cell's border draws together, which the joints of the
    /// lines read ([`joints`]).
    fn push_line(&mut self, (border, number): (Border, usize), line: Rect) {
        self.push_marked_line((border, number), line, false);
    }

    /// Adds one solid shadow rectangle of a shadowed table border once, marked so it paints
    /// before colored border lines during junction splitting.
    fn push_shadow_rect(&mut self, line: Rect) {
        let line = Item::Rect(line);
        if !self.items.holds_line(&line) {
            self.items.push_line(
                line,
                LineMark {
                    shadow: true,
                    ..LineMark::default()
                },
            );
        }
    }

    /// Adds one filled rectangle of a border once, as [`Self::push_line`] does, marked as a
    /// line that closes a table or its part on a page where `closing` says so.
    fn push_marked_line(&mut self, (border, number): (Border, usize), line: Rect, closing: bool) {
        let line = Item::Rect(line);
        if !self.items.holds_line(&line) {
            let dash = decisions::table_dash(&self.context.quirks, border.dash);
            let side = Some((number, border));
            self.items.push_line(
                line,
                LineMark {
                    dash,
                    side,
                    closing,
                    shadow: false,
                },
            );
        }
    }
}

/// The filled rectangle of a border line from `at`, `width` across and `height` down, in `color`.
fn line_rect(color: Rgb, at: Point, width: Length, height: Length) -> Rect {
    Rect {
        x: at.x,
        y: at.y,
        width,
        height,
        color,
    }
}

/// The start on the device of a line `thick` wide that is centered on `center`: the center
/// rounded to the nearest dot, less half the line, with the extra dot of an odd width before
/// the center.
fn centered(device: &Device, center: Length, thick: Length) -> Length {
    around(device, device.snap(center), thick)
}

/// The start of a line `thick` wide around the dot `dot`, the extra dot of an odd width on the
/// left.
fn around(device: &Device, dot: Length, thick: Length) -> Length {
    let dots = device.count(thick, Rounding::TowardZero);
    dot - device.dots((dots + 1) / 2)
}

/// The start of a line `thick` wide around the dot `dot`, the extra dot of an odd width on the
/// side `extra_dot`: the left ([`around`]), or the right for a line that lies as the mirror of a
/// line of a table from the left ([`SideLines::of`]).
fn slot_around(device: &Device, extra_dot: ExtraDot, dot: Length, thick: Length) -> Length {
    match extra_dot {
        ExtraDot::Left => around(device, dot, thick),
        ExtraDot::Right => dot - device.dots(device.count(thick, Rounding::TowardZero) / 2),
    }
}

/// One line of a border across its width, on the device grid: where it starts and how thick it
/// is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct LinePart {
    pub(super) start: Length,
    pub(super) thick: Length,
}

impl LinePart {
    /// Where the line ends: its start and its thickness.
    fn end(self) -> Length {
        self.start + self.thick
    }
}

/// A side of a cell: its left or its right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CellSide {
    Left,
    Right,
}

/// An edge of the line on a side of a cell: the one toward the cell's inside or the one toward
/// its outside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LineEdge {
    Inner,
    Outer,
}

/// The side lines of a cell: the parts of its left and right lines as they are drawn
/// ([`vertical_parts`]), made once with the cell's slot. A side without a line has no parts.
/// They also hold where the cell's fill starts and ends between them on the device grid
/// ([`SideLines::fill`]), and the places on the device grid from which they are centered
/// ([`SideLines::centers`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct SideLines {
    left: Vec<LinePart>,
    right: Vec<LinePart>,
    left_band: Option<(Length, Length)>,
    right_band: Option<(Length, Length)>,
    left_shadow: Option<LinePart>,
    right_shadow: Option<LinePart>,
    fill: (Length, Length),
    centers: (Length, Length),
}

impl SideLines {
    /// The side lines of `slot`'s cell on `device`, from its left and right borders on its
    /// grid lines, and the ends of its fill on the device grid: on each side, the place from
    /// which a line on that grid line is centered under `TableLines::RoundsCenters`
    /// ([`line_place`]), moved toward the cell's inside by half the width of the cell's own
    /// border on that side rounded down to whole twips (none without a border of its own), and
    /// rounded to the device grid as that line's center is ([`center_dot`]).
    pub(super) fn of(device: &Device, slot: &Slot) -> Self {
        let side = |border: Option<Border>, x, extra_dot| {
            border.map_or_else(
                || (Vec::new(), None, None),
                |border| vertical_side(device, border, (x, extra_dot), slot),
            )
        };
        let (left, left_band, left_shadow) = side(slot.borders.left, slot.left, slot.extra_dot);
        let (right, right_band, right_shadow) =
            side(slot.borders.right, slot.right, right_extra_dot(slot));
        let inset = |border: Option<Border>| {
            width(border)
                .div_toward_zero(2)
                .down_to_whole(Length::UNITS_PER_TWIP)
        };
        let fill_end = |x, inset| center_dot(device, slot, line_place(slot, x) + inset);
        Self {
            left,
            right,
            left_band,
            right_band,
            left_shadow,
            right_shadow,
            fill: (
                fill_end(slot.left, inset(slot.own_borders.left)),
                fill_end(slot.right, -inset(slot.own_borders.right)),
            ),
            centers: (
                fill_end(slot.left, Length::ZERO),
                fill_end(slot.right, Length::ZERO),
            ),
        }
    }

    /// The left and right places from which lines on the cell's grid lines are centered, on
    /// the device grid: the ends of its fill before half its own borders' widths move them in.
    pub(super) const fn centers(&self) -> (Length, Length) {
        self.centers
    }

    /// The left and right x of the cell's fill on the device grid, as [`SideLines::of`] makes
    /// them.
    pub(super) const fn fill(&self) -> (Length, Length) {
        self.fill
    }

    /// The parts of the line on `side`.
    pub(super) fn parts(&self, side: CellSide) -> &[LinePart] {
        match side {
            CellSide::Left => &self.left,
            CellSide::Right => &self.right,
        }
    }

    /// The shadow rectangle part of `side`, if the border on `side` carries `w:shadow="1"`.
    pub(super) const fn shadow(&self, side: CellSide) -> Option<LinePart> {
        match side {
            CellSide::Left => self.left_shadow,
            CellSide::Right => self.right_shadow,
        }
    }

    /// The edge `edge` of the line on `side`, or `None` when the side has no line: the right
    /// edge of the left line's rightmost part and the left edge of the right line's leftmost
    /// part inside, and the other two outside.
    pub(super) fn edge(&self, side: CellSide, edge: LineEdge) -> Option<Length> {
        let band = match side {
            CellSide::Left => self.left_band,
            CellSide::Right => self.right_band,
        };
        if let Some((start, end)) = band {
            return Some(match (side, edge) {
                (CellSide::Left, LineEdge::Inner) | (CellSide::Right, LineEdge::Outer) => end,
                (CellSide::Left, LineEdge::Outer) | (CellSide::Right, LineEdge::Inner) => start,
            });
        }
        let parts = self.parts(side).iter();
        match (side, edge) {
            (CellSide::Left, LineEdge::Inner) | (CellSide::Right, LineEdge::Outer) => {
                parts.map(|part| part.end()).max()
            }
            (CellSide::Left, LineEdge::Outer) | (CellSide::Right, LineEdge::Inner) => {
                parts.map(|part| part.start).min()
            }
        }
    }
}

/// The side on which the line on the right of `slot`'s cell takes the extra dot of an odd number of
/// dots: the table's side (`slot.extra_dot`), but the left for the line at the leading edge of a
/// row of a nested right-to-left table, the right of the row's first cell, where it is narrower
/// than `slot.leading_left_dot_below`.
fn right_extra_dot(slot: &Slot) -> ExtraDot {
    match slot.leading_left_dot_below {
        Some(below) if slot.prev_cell.is_none() && width(slot.borders.right) < below => {
            ExtraDot::Left
        }
        _ => slot.extra_dot,
    }
}

/// The place from which a line whose middle lies at `middle` is centered under
/// `TableLines::RoundsCenters`: measured from the column edge rounded to the device grid
/// (`slot.rounding`), and moved right by what the table's grid shift gains in whole twips
/// (`slot.twip_rest`).
fn line_place(slot: &Slot, middle: Length) -> Length {
    middle + slot.twip_rest - slot.rounding.unwrap_or(Length::ZERO)
}

/// The dot of a line's center `center` under `TableLines::RoundsCenters`: the nearest dot, an
/// exact half up, or down for a center left of the dot `slot.halves_away_from`.
fn center_dot(device: &Device, slot: &Slot, center: Length) -> Length {
    match slot.halves_away_from {
        Some(edge) if center < edge => device.snap_half_down(center),
        _ => device.snap(center),
    }
}

/// The start and the width of each line of a vertical border on the grid line `x`, on the
/// device grid, as the target's quirk `TableLines` says. Under `RoundsStarts`, the border
/// at the table's left edge, and every border of a centered or right-aligned table, is
/// centered on its grid line, and each of its lines is then rounded to the device grid;
/// inside a left-aligned table, each line of a border is centered on its own place
/// measured from the text column's edge rounded to the device grid, and then rounded.
/// Under `RoundsCenters`, each line is centered on its own place, measured in a
/// left-aligned table from the text column's edge rounded to the device grid, a half down,
/// or in a centered table under `CenteredTableLines::FromOuterEdge` from the outer edge of
/// its left border rounded to the device grid, and moved right by what the table's grid
/// shift gains in whole twips, or before mode 15 under
/// `CenteredTableLinesBefore15::FromColumnEdge` from the text column's edge rounded to the
/// device grid, and moved left by the half twip of an odd free width; the
/// center is then rounded to the device grid, an exact half up, or down for a center left
/// of the column edge's dot. Of a line an odd number of device dots wide, the extra unit
/// lies on the left. A border that the device places as one line
/// ([`Device::whole_table_border`]) is placed so, as one line of all its parts on the
/// border's middle, and its lines lie in it one after the other.
/// The drawn parts, full band span `(start, end)`, and optional right-side shadow part of a
/// vertical table border `border` centered on grid line `x`, a line an odd number of dots wide
/// taking its extra dot on the side `extra_dot`.
fn vertical_side(
    device: &Device,
    border: Border,
    (x, extra_dot): (Length, ExtraDot),
    slot: &Slot,
) -> (Vec<LinePart>, Option<(Length, Length)>, Option<LinePart>) {
    if !has_shadow_or_space(border) {
        let parts = vertical_parts(device, border, (x, extra_dot), slot);
        let band = parts
            .iter()
            .map(|p| p.start)
            .min()
            .zip(parts.iter().map(|p| p.end()).max());
        return (parts, band, None);
    }
    let space_w = device.floor(border.space);
    let drawn = device
        .whole_table_border(&border)
        .unwrap_or_else(|| table_drawn_parts(device, border));
    let drawn_w: Length = drawn.iter().copied().sum();
    let shadow_w = if border.shadow { drawn_w } else { Length::ZERO };
    let total_w = space_w + drawn_w + shadow_w;
    let exact_left = x - width(Some(border)).div_toward_zero(2);
    let band_start = device
        .centered_table_line(|| {
            slot_around(
                device,
                extra_dot,
                center_dot(device, slot, line_place(slot, x)),
                total_w,
            )
        })
        .unwrap_or_else(|| match slot.rounding {
            Some(rounding) if x != slot.edge => centered(device, x - rounding, total_w),
            _ => device.snap(exact_left),
        });
    let parts = whole_parts(band_start + space_w, &drawn);
    let shadow = border.shadow.then_some(LinePart {
        start: band_start + space_w + drawn_w,
        thick: shadow_w,
    });
    (parts, Some((band_start, band_start + total_w)), shadow)
}

fn vertical_parts(
    device: &Device,
    border: Border,
    (x, extra_dot): (Length, ExtraDot),
    slot: &Slot,
) -> Vec<LinePart> {
    let left = x - border.width.div_toward_zero(2);
    // The start of a line `thick` wide whose middle lies at `middle` and whose exact start lies
    // at `exact`.
    let start_of = |middle: Length, exact: Length, thick: Length| {
        let around_center = || {
            slot_around(
                device,
                extra_dot,
                center_dot(device, slot, line_place(slot, middle)),
                thick,
            )
        };
        device
            .centered_table_line(around_center)
            .unwrap_or_else(|| match slot.rounding {
                Some(rounding) if x != slot.edge => centered(device, middle - rounding, thick),
                _ => device.snap(exact),
            })
    };
    if let Some(parts) = device.whole_table_border(&border) {
        let middle = left + border.width.div_toward_zero(2);
        let whole: Length = parts.iter().copied().sum();
        return whole_parts(start_of(middle, left, whole), &parts);
    }
    border
        .lines()
        .into_iter()
        .map(|(offset, thickness)| {
            let thick = device.table_line_thickness(thickness);
            let middle = left + offset + thickness.div_toward_zero(2);
            LinePart {
                start: start_of(middle, left + offset, thick),
                thick,
            }
        })
        .collect()
}

/// The lines of a border that the device places as one line from `start`
/// ([`Device::whole_table_border`]), whose parts on the device are `parts`, a line, a gap, a
/// line and so on: the lines one after the other with their gaps between them.
fn whole_parts(start: Length, parts: &[Length]) -> Vec<LinePart> {
    parts
        .iter()
        .scan(start, |at, thick| {
            let line = LinePart {
                start: *at,
                thick: *thick,
            };
            *at += *thick;
            Some(line)
        })
        .step_by(2)
        .collect()
}

/// A drawn line: its edges, its color, the dashes that it is to be drawn with, the number and
/// border of the side of a cell's border whose lines it is among, if any, and whether it closes
/// a table or its part on a page ([`LineMark`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DrawnLine {
    edges: Edges<Length>,
    color: Rgb,
    dash: Option<DashStyle>,
    side: Option<(usize, Border)>,
    closing: bool,
}

impl DrawnLine {
    fn piece(self) -> Option<(PieceStyle, u32)> {
        self.side.and_then(|(_, border)| border.piece)
    }
}

/// A cut of a dashed line across where it passes from one cell to the next ([`cell_cuts`]): the
/// room that [`cut`] cuts the line at, and the square drawn for it, at whose end the piece after
/// the pass starts ([`started`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CellCut {
    room: Junction,
    square: Junction,
}

/// A junction square: its edges, its color, how many times it is drawn, and the numbers of the
/// sides of its horizontal and its vertical line, if any.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Junction {
    edges: Edges<Length>,
    color: Rgb,
    count: usize,
    sides: (Option<usize>, Option<usize>),
    piece: Option<(PieceStyle, u32, bool)>,
    dash: Option<(DashStyle, Direction)>,
}

/// The lines across and the lines down of `lines`, the rectangles of the items from `from` on
/// in their order: a rectangle before item `down` runs as its shape says ([`Direction::of`]),
/// and one from `down` on runs down, as the end of a vertical line through a line across that
/// can be wider than that line is high.
fn by_direction(lines: Vec<(usize, DrawnLine)>, down: usize) -> (Vec<DrawnLine>, Vec<DrawnLine>) {
    let mut across = Vec::new();
    let mut down_lines = Vec::new();
    for (at, line) in lines {
        if at < down && Direction::of(line.edges) == Direction::Across {
            across.push(line);
        } else {
            down_lines.push(line);
        }
    }
    (across, down_lines)
}

/// The rectangles of `items`, each with its item index, the dashes and the side of the mark that
/// `mark` gives for its place, or `None` when anything else is among them or a rectangle's edge
/// lies beyond the range of a length. The lines of a row are only rectangles
/// ([`Layout::push_line`]), so only an edge beyond the range gives `None`.
fn drawn_lines<'i>(
    items: impl Iterator<Item = (usize, &'i Item)>,
    mark: impl Fn(usize) -> LineMark,
) -> Option<Vec<(usize, bool, DrawnLine)>> {
    items
        .map(|(at, item)| match item {
            Item::Rect(r) => {
                let LineMark {
                    dash,
                    side,
                    closing,
                    shadow,
                } = mark(at);
                Some((
                    at,
                    shadow,
                    DrawnLine {
                        edges: Edges::placed(r.x, r.y, r.width, r.height)?,
                        color: r.color,
                        dash,
                        side,
                        closing,
                    },
                ))
            }
            _ => None,
        })
        .collect()
}

/// Joins the horizontal lines that continue each other, as the top lines of cells side by
/// side do, into one line.
fn joined(mut lines: Vec<DrawnLine>) -> Vec<DrawnLine> {
    lines.sort_by_key(|line| (line.edges.top, line.edges.bottom, line.edges.left));
    let mut out: Vec<DrawnLine> = Vec::new();
    for line in lines {
        let b = line.edges;
        match out.last_mut() {
            Some(last)
                if (last.color, last.dash, last.closing, last.piece())
                    == (line.color, line.dash, line.closing, line.piece())
                    && (last.edges.top, last.edges.bottom) == (b.top, b.bottom)
                    && b.left <= last.edges.right =>
            {
                last.edges.right = last.edges.right.max(b.right);
            }
            _ => out.push(line),
        }
    }
    out
}

/// The vertical lines of a row with each line that lies on another one, at the same place, as
/// wide and in the same color, taken into the first as one line over both lengths, in the order
/// of the first lines. In a table's last row, the two cells beside a vertical line each give
/// it, and a cell with a bottom border ends it where its bottom line ends, a cell without one
/// at the row's bottom: the two lines differ in length, so [`Layout::push_line`] keeps both,
/// and Word draws one line.
fn drawn_once(lines: &[DrawnLine]) -> Vec<DrawnLine> {
    let mut out: Vec<DrawnLine> = Vec::new();
    // The places in `out` of the lines with each left and right edge, color and dashes.
    let mut alike: HashMap<_, Vec<usize>> = HashMap::new();
    for &line in lines {
        let b = line.edges;
        let places = alike
            .entry((b.left, b.right, line.color, line.dash, line.piece()))
            .or_default();
        let on = places
            .iter()
            .filter_map(|&at| out.get(at).map(|o| (at, o.edges)))
            .find(|(_, o)| b.top < o.bottom && o.top < b.bottom);
        if let Some(o) = on.and_then(|(at, _)| out.get_mut(at)) {
            o.edges.top = o.edges.top.min(b.top);
            o.edges.bottom = o.edges.bottom.max(b.bottom);
        } else {
            places.push(out.len());
            out.push(line);
        }
    }
    out
}

/// Takes out the pieces of the lines of a right border (its `parts`) that lie beside a band
/// from `y0` to `y1`, among the items from `from`, and returns them, cut at `y1`, for painting
/// after the band. The pieces below `y1` stay in place. A piece that goes out whole leaves its
/// place empty ([`PageItems::take_out`]).
fn lift(
    items: &mut PageItems,
    from: usize,
    parts: &[LinePart],
    (y0, y1): (Length, Length),
) -> Vec<Item> {
    let mut lifted = Vec::new();
    for index in from..items.len() {
        let Some(Item::Rect(r)) = items.item(index) else {
            continue;
        };
        let (top, bottom) = (r.y, r.y + r.height);
        if !parts.contains(&LinePart {
            start: r.x,
            thick: r.width,
        }) || top >= y1
            || bottom <= y0
        {
            continue;
        }
        let cut = bottom.min(y1);
        lifted.push(Item::Rect(Rect {
            height: cut - top,
            ..r.clone()
        }));
        if cut < bottom {
            if let Some(Item::Rect(r)) = items.item_mut(index) {
                r.y = cut;
                r.height = bottom - cut;
            }
        } else {
            items.take_out(index);
        }
    }
    lifted
}

/// The cuts of the dashed lines across `horizontal`, as the cells of a row draw them, where one
/// cell's line passes on into the next cell's with no line of `vertical` down between them:
/// for each such pass, a room that starts at the next cell's line and is as long as the line is
/// wide, which [`cut`] cuts the lines at, and the square drawn once for it in the line's color:
/// the room itself, or on a line that closes a table or its part on a page, the room `lead`
/// further left where the target draws it so. A pass is also where the next cell's line starts
/// after the line before it ends, by less than the line is wide, as the rounded ends of two
/// cells' lines can leave.
fn cell_cuts(
    horizontal: &[DrawnLine],
    vertical: &[DrawnLine],
    lead: Option<Length>,
) -> Vec<CellCut> {
    let mut lines: Vec<DrawnLine> = horizontal
        .iter()
        .copied()
        .filter(|line| line.dash.is_some())
        .collect();
    lines.sort_by_key(|line| (line.edges.top, line.edges.bottom, line.edges.left));
    lines
        .windows(2)
        .filter_map(|pair| {
            let [before, after] = pair else {
                return None;
            };
            let (a, b) = (before.edges, after.edges);
            let thick = b.height();
            let continues = (before.color, before.dash) == (after.color, after.dash)
                && (a.top, a.bottom) == (b.top, b.bottom)
                && a.left < b.left
                && b.left < a.right + thick;
            let room = Edges {
                right: b.left + thick,
                ..b
            };
            // A line down within a line's width of the pass meets the line there already.
            let crossed = vertical.iter().any(|v| {
                let v = v.edges;
                v.left < room.right
                    && v.right > room.left - thick
                    && v.top < room.bottom
                    && v.bottom > room.top
            });
            let room = Junction {
                edges: room,
                color: after.color,
                count: 1,
                sides: (None, None),
                piece: None,
                dash: None,
            };
            let shift = lead.filter(|_| after.closing).unwrap_or(Length::ZERO);
            let square = Junction {
                edges: Edges {
                    left: room.edges.left - shift,
                    right: room.edges.right - shift,
                    ..room.edges
                },
                dash: after
                    .dash
                    .filter(|d| *d == DashStyle::SmallGap)
                    .map(|d| (d, Direction::Across)),
                ..room
            };
            (continues && !crossed).then_some(CellCut { room, square })
        })
        .collect()
}

/// Where the piece `piece` of `line`, which runs in `direction`, starts. A piece of a dashed line
/// across that starts after the room of a cut at a pass `cuts` starts at the end of the cut's
/// square, and one that starts at the own end of a line that closes a table or its part on a
/// page starts `lead` further left, where the target starts it so. Every other piece starts
/// where it is cut.
fn started(
    piece: Edges<Length>,
    (line, direction): (&DrawnLine, Direction),
    (cuts, lead, squares): (&[CellCut], Option<Length>, &[Junction]),
) -> Edges<Length> {
    if line.dash.is_none() || direction != Direction::Across {
        return piece;
    }
    let after_cut = cuts.iter().find(|cell_cut| {
        let room = cell_cut.room.edges;
        (room.right, room.top, room.bottom) == (piece.left, piece.top, piece.bottom)
    });
    let at_merged_corner = squares
        .iter()
        .any(|sq| sq.count == 0 && sq.edges.left == piece.left && sq.edges.top == piece.top);
    let left = match (after_cut, lead) {
        (Some(cell_cut), _) => cell_cut.square.edges.right,
        (None, Some(lead))
            if line.closing && piece.left == line.edges.left && !at_merged_corner =>
        {
            piece.left - lead
        }
        (None, _) => piece.left,
    };
    Edges { left, ..piece }
}

/// Whether the bottom-left corner where a dashed line across `line` starts and a line down
/// `down` ends is merged into `line`'s first dash run (count 0, uncut across, cut down): holds
/// on `TableJunctionSquares::Owned` when `line` uses a piece-phased dash style and differs from
/// `down` in dash style or drawn width.
fn merged_bottom_left_corner(
    (line, down): (&DrawnLine, &DrawnLine),
    j: Edges<Length>,
    v_ends: bool,
) -> bool {
    piece_dashed(line.dash)
        && j.left <= line.edges.left
        && v_ends
        && j.bottom >= down.edges.bottom
        && (line.dash != down.dash || line.edges.height() != down.edges.width())
}

/// Whether the bottom-left corner where a dashed line across `line` starts and the line down
/// `down` ends, one of the lines of a side of more than one line among `vertical`, is merged
/// into `line`'s first dash run, as [`merged_bottom_left_corner`] merges the corner of a single
/// line down: holds when `line` uses a piece-phased dash style and starts within the box of
/// that side's lines, from the left edge of its first line to the right edge of its last.
fn merged_compound_corner(
    (line, down): (&DrawnLine, &DrawnLine),
    j: Edges<Length>,
    v_ends: bool,
    vertical: &[DrawnLine],
) -> bool {
    let Some((number, _)) = down.side else {
        return false;
    };
    let side = || {
        vertical
            .iter()
            .filter(move |v| v.side.is_some_and(|(n, _)| n == number))
            .map(|v| v.edges)
    };
    let within = side().map(|b| b.left).min() <= Some(line.edges.left)
        && side().map(|b| b.right).max() > Some(line.edges.left);
    piece_dashed(line.dash) && within && v_ends && j.bottom >= down.edges.bottom
}

/// Whether the dashes of `dash` start at each piece of a line: those of the dash styles but
/// `dashSmallGap`, whose dashes are fixed to the page.
const fn piece_dashed(dash: Option<DashStyle>) -> bool {
    matches!(
        dash,
        Some(DashStyle::Dotted | DashStyle::Dashed | DashStyle::DotDash | DashStyle::DotDotDash)
    )
}

/// Full snapped band bottom for a single top horizontal border on `TableJunctionSquares::Owned`:
/// when a border's snapped width exceeds its drawn stroke thickness by one dot (e.g. 1.5 pt,
/// 2.25 pt, 4.5 pt on 600 dpi), Word starts vertical dashed body pieces one dot below `h.bottom`.
fn top_band_bottom(device: Option<&Device>, line: &DrawnLine) -> Length {
    let Some(device) = device else {
        return line.edges.bottom;
    };
    let Some((_, border)) = line.side else {
        return line.edges.bottom;
    };
    if border.lines().len() != 1 || has_shadow_or_space(border) {
        return line.edges.bottom;
    }
    let drawn = device.table_line_thickness(border.width);
    if line.edges.height() != drawn {
        return line.edges.bottom;
    }
    let extra = device.snap(border.width) - drawn;
    if extra > Length::ZERO {
        line.edges.bottom + extra
    } else {
        line.edges.bottom
    }
}

/// Extends a vertical-owned row-top junction cap or returns a 1-dot vertical stub when a row's
/// top single horizontal border has a snapped band bottom deeper than its drawn stroke (`sz = 12,
/// 18, 36` on 600 dpi) and the meeting vertical border uses piece-phased dashes.
fn row_top_band_stub(
    horizontal: &[DrawnLine],
    (line, down): (&DrawnLine, &DrawnLine),
    j: Edges<Length>,
    (edges, dash): (&mut Edges<Length>, &mut Option<(DashStyle, Direction)>),
    (down_owns, count): (bool, usize),
    device: Option<&Device>,
) -> Option<Junction> {
    let v = down.edges;
    if !piece_dashed(down.dash) || j.top != line.edges.top || j.top != v.top || j.bottom >= v.bottom
    {
        return None;
    }
    let band_bottom = top_band_bottom(device, line).min(v.bottom);
    if band_bottom <= j.bottom {
        return None;
    }
    let covered_below = horizontal.iter().any(|oh| {
        oh.edges.left < v.right
            && oh.edges.right > v.left
            && oh.edges.top <= j.bottom
            && oh.edges.bottom > j.bottom
    });
    if covered_below {
        return None;
    }
    if down_owns {
        edges.bottom = band_bottom;
        if edges.height() > edges.width() {
            *dash = down.dash.map(|d| (d, Direction::Down));
        }
        return None;
    }
    (count > 0).then(|| Junction {
        edges: Edges {
            left: v.left,
            top: j.bottom,
            right: v.right,
            bottom: band_bottom,
        },
        color: down.color,
        count: 1,
        sides: (None, down.side.map(|(number, _)| number)),
        piece: None,
        dash: None,
    })
}

/// The squares where horizontal and vertical lines meet, each with the number of times Word
/// draws it: once for each line that ends there, and at least once. A vertical line whose left
/// edge and top are in `above` runs on from the row above. Where `owned`
/// (`TableJunctionSquares::Owned`), the square of two single lines (solid or dashed) is the one
/// of the line that owns their joint ([`owned_square`]); else, and for compound lines, it is the
/// box where the two lines cross, in the color of the line across. Where `compound_corners`
/// (`DashedTableJoints::Joined`), the squares of a dashed line across at the bottom-left corner
/// where a side of more than one line ends are merged into its dashes
/// ([`merged_compound_corner`]).
fn junctions(
    horizontal: &[DrawnLine],
    vertical: &[DrawnLine],
    above: &[Point],
    (owned, compound_corners): (bool, bool),
    device: Option<&Device>,
) -> Vec<Junction> {
    let mut squares: Vec<Junction> = Vec::new();
    let mut seen = HashSet::new();
    let single_down: Vec<bool> = vertical.iter().map(single_line).collect();
    for line in horizontal {
        let h = line.edges;
        let single_across = owned && single_line(line);
        for (down, &single) in vertical.iter().zip(&single_down) {
            let v = down.edges;
            let j = Edges {
                left: h.left.max(v.left),
                top: h.top.max(v.top),
                right: h.right.min(v.right),
                bottom: h.bottom.min(v.bottom),
            };
            if j.right <= j.left
                || j.bottom <= j.top
                || !seen.insert((j.left, j.top, j.right, j.bottom))
            {
                continue;
            }
            let h_ends = j.left <= h.left || j.right >= h.right;
            let runs_on = above.contains(&Point {
                x: v.left,
                y: v.top,
            });
            let v_ends = (j.top <= v.top && !runs_on) || j.bottom >= v.bottom;
            let ends = usize::from(h_ends) + usize::from(v_ends);
            let (mut edges, color, piece, mut dash, down_owns) = if single_across && single {
                owned_square((line, down), j, (h_ends, v_ends))
            } else {
                (
                    j,
                    line.color,
                    line.piece().map(|(s, sz)| (s, sz, true)),
                    None,
                    false,
                )
            };
            let merged = if single {
                single_across && merged_bottom_left_corner((line, down), j, v_ends)
            } else {
                compound_corners && merged_compound_corner((line, down), j, v_ends, vertical)
            };
            let count = usize::from(!merged) * ends.max(1);
            let top_stub = (single_across && single)
                .then(|| {
                    row_top_band_stub(
                        horizontal,
                        (line, down),
                        j,
                        (&mut edges, &mut dash),
                        (down_owns, count),
                        device,
                    )
                })
                .flatten();
            squares.push(Junction {
                edges,
                color,
                count,
                sides: (
                    line.side.map(|(number, _)| number),
                    down.side.map(|(number, _)| number),
                ),
                piece,
                dash,
            });
            squares.extend(top_stub);
        }
    }
    if owned {
        push_vmerge_row_band_caps(horizontal, vertical, above, device, &mut squares);
    }
    squares
}

/// On `TableJunctionSquares::Owned`, when a piece-phased dashed vertical border continues from
/// the row above (`above`) beside a vertically merged cell (so no horizontal border touches it
/// at `v.top`), Word still caps it across the row's top horizontal border band and restarts its
/// vertical dash run below that band.
fn push_vmerge_row_band_caps(
    horizontal: &[DrawnLine],
    vertical: &[DrawnLine],
    above: &[Point],
    device: Option<&Device>,
    squares: &mut Vec<Junction>,
) {
    for down in vertical {
        if !piece_dashed(down.dash) || !single_line(down) {
            continue;
        }
        let v = down.edges;
        if !above.contains(&Point {
            x: v.left,
            y: v.top,
        }) {
            continue;
        }
        let already_cut = squares.iter().any(|sq| {
            sq.edges.left < v.right
                && sq.edges.right > v.left
                && sq.edges.top <= v.top
                && sq.edges.bottom > v.top
        });
        if already_cut {
            continue;
        }
        let Some(band_bottom) = horizontal
            .iter()
            .filter(|h| h.edges.top == v.top && h.edges.bottom < v.bottom)
            .map(|h| top_band_bottom(device, h).min(v.bottom))
            .max()
        else {
            continue;
        };
        if band_bottom > v.top {
            let cap = Edges {
                bottom: band_bottom,
                ..v
            };
            let dash = (cap.height() > cap.width())
                .then(|| down.dash.map(|d| (d, Direction::Down)))
                .flatten();
            squares.push(Junction {
                edges: cap,
                color: down.color,
                count: 1,
                sides: (None, down.side.map(|(number, _)| number)),
                piece: None,
                dash,
            });
        }
    }
}

/// The junction squares `squares`, and the square of each cut at a cell of `cell_cuts`, which
/// has no sides and keeps its line's color, each with its edges as often as it is drawn, but
/// none that the joints `joints` of a nested table leave out ([`joints::square_color`]).
fn placed_squares(
    squares: &[Junction],
    cell_cuts: &[CellCut],
    joints: &[joints::Joint],
    (device, art, missing): (&Device, &crate::ArtPictures, &mut Vec<(PieceStyle, u32)>),
    mut held: usize,
) -> Vec<(Edges<Length>, Direction, Item)> {
    let mut out = Vec::new();
    for square in squares
        .iter()
        .chain(cell_cuts.iter().map(|cell_cut| &cell_cut.square))
    {
        let Some(color) = joints::square_color(joints, square) else {
            continue;
        };
        let b = square.edges;
        let item = if let Some((style, size, across)) = square.piece {
            let ps = PieceSide {
                style,
                size,
                space: Length::ZERO,
                color: Color::Rgb([color.r, color.g, color.b]),
            };
            let Some(item) = piece_borders::piece_strip(ps, b, across, device, art) else {
                missing.push((style, size));
                continue;
            };
            item
        } else if let Some((dash, direction)) = square.dash {
            let (item, _) = drawn_piece(b, (Some(dash), color), direction, held);
            item
        } else {
            Item::Rect(Rect {
                x: b.left,
                y: b.top,
                width: b.width(),
                height: b.height(),
                color,
            })
        };
        for _ in 0..square.count {
            held += painted(&item);
            out.push((b, Direction::Across, item.clone()));
        }
    }
    out
}

/// Puts the pieces and the junction squares of a row's lines `placed`, each with its edges and
/// the way its line runs, in the order in which a target that gives each square to the line that
/// owns its joint draws them (`TableJunctionSquares::Owned`): first the lines across that lie
/// above every piece of a line down, the row's top line, from left to right with their squares
/// in their places; then the pieces of the lines down and the other lines across, the table's
/// bottom line, from left to right, each piece of a line down before the square at its foot.
/// Pieces and squares at one place keep their order.
fn in_drawing_order(placed: &mut [(Edges<Length>, Direction, Item)]) {
    let max_down_height = placed
        .iter()
        .filter(|(_, direction, _)| *direction == Direction::Down)
        .map(|(edges, ..)| edges.height())
        .max()
        .unwrap_or(Length::ZERO);
    let min_body_height = max_down_height.div_toward_zero(2);
    let top_band_end = placed
        .iter()
        .filter(|(edges, direction, _)| {
            *direction == Direction::Down && edges.height() >= min_body_height
        })
        .map(|(edges, ..)| edges.top)
        .max();
    placed.sort_by_key(|(edges, direction, _)| {
        let down = *direction == Direction::Down;
        let top_line = !down && top_band_end.is_none_or(|top| edges.bottom <= top);
        (!top_line, edges.left, !down, edges.right)
    });
}

/// The vertical border and its snapped outer `(left, right)` x edges on the side of `slot` that
/// lies on the grid line `grid_x`, if any.
fn vertical_at_edge(slot: &Slot, grid_x: Length) -> Option<(Border, Length, Length)> {
    let side = if slot.left == grid_x {
        CellSide::Left
    } else if slot.right == grid_x {
        CellSide::Right
    } else {
        return None;
    };
    let border = match side {
        CellSide::Left => slot.borders.left?,
        CellSide::Right => slot.borders.right?,
    };
    let parts = slot.sides.parts(side);
    let left = parts.iter().map(|p| p.start).min()?;
    let right = parts.iter().copied().map(LinePart::end).max()?;
    Some((border, left, right))
}

/// Whether `line` is the line of a side of one line (solid or dashed).
fn single_line(line: &DrawnLine) -> bool {
    line.side
        .as_ref()
        .is_some_and(|(_, border)| border.lines().len() == 1)
}

/// Cross-ownership style priority for single table lines on `TableJunctionSquares::Owned`:
/// Word ranks `dotted < dashed < single < dotDash / dotDotDash / dashSmallGap` before comparing
/// line widths.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum CrossStyleRank {
    Dotted,
    Dashed,
    Solid,
    ComplexDash,
}

const fn cross_style_rank(dash: Option<DashStyle>) -> CrossStyleRank {
    match dash {
        Some(DashStyle::Dotted) => CrossStyleRank::Dotted,
        Some(DashStyle::Dashed) => CrossStyleRank::Dashed,
        None => CrossStyleRank::Solid,
        Some(DashStyle::DotDash | DashStyle::DotDotDash | DashStyle::SmallGap) => {
            CrossStyleRank::ComplexDash
        }
    }
}

/// The square and its color where the line across `across` and the line down `down` meet, on a
/// target where the line that owns their joint gives it (`TableJunctionSquares::Owned`).
/// `crossing` is the box where the two lines cross, and `ends` whether each line ends there.
/// The owner is, at a T whose line across runs on, the line across; at a T whose line down runs
/// on, the line down, but the line across where the two are equally wide and the line across is
/// darker ([`decisions::darker`]); at a cross, the higher-ranked style
/// ([`cross_style_rank`]), then the wider line, and the line across on a tie; at a corner, the
/// line across. The square takes the owner's color. Where the line across owns a joint that it
/// runs on through, the square starts at the line down's left edge, which way the table's cells
/// run, and is as wide as the line across is thick, and the line across goes on from its end;
/// elsewhere the square is the crossing.
type OwnedSquare = (
    Edges<Length>,
    Rgb,
    Option<(PieceStyle, u32, bool)>,
    Option<(DashStyle, Direction)>,
    bool,
);

fn owned_square(
    (across, down): (&DrawnLine, &DrawnLine),
    crossing: Edges<Length>,
    (across_ends, down_ends): (bool, bool),
) -> OwnedSquare {
    let thick = across.edges.height();
    let wide = down.edges.width();
    let down_owns = match (across_ends, down_ends) {
        (true, false) => thick != wide || !decisions::darker(across.color, down.color),
        (false, false) => {
            (cross_style_rank(down.dash), wide) > (cross_style_rank(across.dash), thick)
        }
        _ => false,
    };
    if down_owns {
        let dash = match down.dash {
            Some(DashStyle::SmallGap) => Some((DashStyle::SmallGap, Direction::Down)),
            Some(d) if crossing.height() > crossing.width() => Some((d, Direction::Down)),
            _ => None,
        };
        (
            crossing,
            down.color,
            down.piece().map(|(s, sz)| (s, sz, false)),
            dash,
            true,
        )
    } else if across_ends {
        let dash = across
            .dash
            .filter(|d| *d == DashStyle::SmallGap)
            .map(|d| (d, Direction::Across));
        (
            crossing,
            across.color,
            across.piece().map(|(s, sz)| (s, sz, true)),
            dash,
            false,
        )
    } else {
        let right = (crossing.left + thick).min(across.edges.right);
        let dash = across
            .dash
            .filter(|d| *d == DashStyle::SmallGap)
            .map(|d| (d, Direction::Across));
        (
            Edges { right, ..crossing },
            across.color,
            across.piece().map(|(s, sz)| (s, sz, true)),
            dash,
            false,
        )
    }
}

/// The squares where the lines of a row meet, as [`cut`] reads them: down by their tops and
/// across by their left edges, with the height of the highest and the width of the widest.
struct SquareOrder {
    down: Vec<Edges<Length>>,
    across: Vec<Edges<Length>>,
    height: Length,
    width: Length,
}

impl SquareOrder {
    fn of(squares: &[Junction]) -> Self {
        let mut down: Vec<_> = squares
            .iter()
            .filter(|square| square.count > 0)
            .map(|square| square.edges)
            .collect();
        let mut across: Vec<_> = squares.iter().map(|square| square.edges).collect();
        down.sort_unstable_by_key(|j| j.top);
        across.sort_unstable_by_key(|j| j.left);
        let height = down
            .iter()
            .copied()
            .map(Edges::height)
            .max()
            .unwrap_or(Length::ZERO);
        let width = across
            .iter()
            .copied()
            .map(Edges::width)
            .max()
            .unwrap_or(Length::ZERO);
        Self {
            down,
            across,
            height,
            width,
        }
    }

    /// The squares that can lie on the line `b` that runs in `direction`: for a line across,
    /// those whose top is above its bottom and less than the highest square's height above
    /// its top, and for a line down the same across.
    fn near(&self, b: Edges<Length>, direction: Direction) -> &[Edges<Length>] {
        let (order, size, start, end, first): (_, _, _, _, fn(&Edges<Length>) -> Length) =
            match direction {
                Direction::Across => (&self.down, self.height, b.top, b.bottom, |j| j.top),
                Direction::Down => (&self.across, self.width, b.left, b.right, |j| j.left),
            };
        let from = order.partition_point(|j| first(j) + size <= start);
        let to = order.partition_point(|j| first(j) < end);
        order.get(from..to.max(from)).unwrap_or_default()
    }
}

/// The pieces of a line `b` that runs in `direction` between the squares on it, along its
/// length.
fn cut(b: Edges<Length>, squares: &SquareOrder, direction: Direction) -> Vec<Edges<Length>> {
    let mut gaps: Vec<(Length, Length)> = squares
        .near(b, direction)
        .iter()
        .copied()
        .filter(|j| j.left < b.right && j.right > b.left && j.top < b.bottom && j.bottom > b.top)
        .map(|j| span(j, direction))
        .collect();
    gaps.sort_unstable();
    let (start, end) = span(b, direction);
    let mut spans = Vec::new();
    let mut at = start;
    for (g0, g1) in gaps {
        if g0 > at {
            spans.push((at, g0.min(end)));
        }
        at = at.max(g1);
    }
    if at < end {
        spans.push((at, end));
    }
    spans
        .into_iter()
        .map(|span| along(b, span, direction))
        .collect()
}

/// Row-level context for a collapsed cell's borders, carrying pre-resolved horizontal spans and
/// outer-edge flags for shadowed/spaced T-junctions and corner bridges.
#[derive(Clone, Copy, Default)]
struct RowBorderContext {
    top_ends: Option<(Length, Length)>,
    bottom_ends: Option<(Length, Length)>,
    meets_above: bool,
    outer_left: bool,
    outer_right: bool,
    /// The top of the next row: the bottom of the row's content, its cells' bottom lines and
    /// the spacing below them, where the whole row is drawn.
    row_end: Option<Length>,
}

/// Returns the single horizontal border of `slot` on its top (`is_top`) or bottom (`!is_top`) edge.
fn horizontal_slot_border(slot: &Slot, is_top: bool) -> Option<Border> {
    if is_top {
        slot.top_parts
            .is_empty()
            .then_some(slot.borders.top)
            .flatten()
    } else {
        slot.borders.bottom
    }
}

/// One horizontal T-across junction square owned by a shadowed or spaced border across an
/// interior column boundary `[left, right]`.
#[derive(Clone, Copy)]
struct ShadowJunction {
    border: Border,
    left: Length,
    right: Length,
}

/// The row-level geometry shared by the cell-spacing gutters of one row.
#[derive(Clone, Copy)]
struct GutterBand {
    top: Length,
    content_bottom: Length,
    sy0: Length,
    sy1: Length,
    min_left: Length,
    max_right: Length,
    outer_left: Length,
    outer_right: Length,
    row_continues: bool,
    fill: ShadingFill,
}

/// Where a side line of a table with cell spacing is cut for the part of it that one call of
/// [`Layout::table_outline`] draws: the part above the place or the part from it down.
#[derive(Clone, Copy, Debug)]
enum SideCut {
    Above(Length),
    Below(Length),
}

/// The far edge on `device` of the lines of `border` drawn starting at `start`.
fn border_drawn_end(device: &Device, border: Border, start: Length) -> Length {
    border
        .lines()
        .into_iter()
        .map(|(offset, thick)| device.snap(start + offset) + device.table_line_thickness(thick))
        .max()
        .unwrap_or_else(|| device.snap(start))
}

/// Whether `border` carries either a shadow (`w:shadow="1"`) or positive `w:space`.
fn has_shadow_or_space(border: Border) -> bool {
    border.shadow || border.space > Length::ZERO
}

/// The total drawn thickness of `border`'s own lines and gaps (without shadow or space).
fn table_drawn_width(device: &Device, border: Border) -> Length {
    if let Some(parts) = device.whole_table_border(&border) {
        parts.iter().copied().sum()
    } else {
        table_drawn_parts(device, border).into_iter().sum()
    }
}

/// The drawn thickness of `border`'s shadow (`w:shadow="1"`), or zero when unshadowed.
fn table_shadow_width(device: &Device, border: Border) -> Length {
    if border.shadow {
        table_drawn_width(device, border)
    } else {
        Length::ZERO
    }
}

/// The total drawn band width of `border` on `device`: its floored `w:space`, its own lines and
/// gaps, and its shadow thickness when `w:shadow="1"`.
fn table_band_width(device: &Device, border: Border) -> Length {
    device.floor(border.space)
        + table_drawn_width(device, border)
        + table_shadow_width(device, border)
}

/// The lines and gaps of table border `border` as drawn when stacked in a spaced cell box or
/// outline: each rounded to whole device dots via [`Device::table_line_thickness`], keeping
/// zero-width touching gaps of 3-D borders at zero.
fn table_drawn_parts(device: &Device, border: Border) -> Vec<Length> {
    if let Some((style, size)) = border.piece {
        return vec![device.dots(style.band_and_tile(size).0)];
    }
    let touches = border.touches();
    border
        .parts
        .sizes()
        .iter()
        .enumerate()
        .map(|(index, size)| {
            if touches && index % 2 == 1 {
                Length::ZERO
            } else {
                device.table_line_thickness(*size)
            }
        })
        .collect()
}

/// Where the table's own lines beside a row of a table with cell spacing lie
/// ([`Layout::outline_frame`]).
struct OutlineFrame {
    /// The table's own lines beside the row, the line above it and the line below it where the
    /// outline closes there, each in its shade.
    lines: Sides<Option<Border>>,
    /// The left and right ends of the lines across.
    across: (Length, Length),
    /// The places that the left and the right line are centered on.
    centers: (Length, Length),
    /// The row's top, on its dot where `on_dots` holds.
    top: Length,
    /// The bottom of the spacing below the cells' boxes.
    bottom: Length,
    /// The text tops of the cells beside the left and the right line, where those are cut.
    cuts: [Length; 2],
    /// Whether the cells' boxes touch and their lines lie by their inner edges.
    on_dots: bool,
    /// Whether the target places spaced cell-box and outline closing lines by their inner edges.
    inner_edges: bool,
    /// When the lines across are painted beside the side lines.
    order: AcrossOrder,
    /// The top of the line that closes the table or its part on the page below the row.
    closing_top: Length,
    /// The row's index, the cell spacing, the line above the row as the table sets it and where
    /// the outline ends, which the fills of the spacing take ([`Layout::table_gutters`]).
    gutters: (usize, Length, Option<Border>, OutlineEnd),
}

impl OutlineFrame {
    /// The places on the dots of `device` where the pieces of the outline lie, as its whole
    /// lines would: the lines across from the left end, the right line's left edge, and the side
    /// lines from the top down `length`, with the line below's top at `bottom_line`.
    fn place(&self, device: &Device, length: Length, bottom_line: Length) -> BoxPlace {
        let (x0, x1) = self.across;
        let left = device.snap(x0);
        let right = left + device.snap(x1 - x0);
        let right_line = self.lines.right.map_or(right, |border| {
            device.snap(self.centers.1 - width(Some(border)).div_toward_zero(2))
        });
        let top = device.snap(self.top);
        BoxPlace {
            left,
            right,
            top,
            bottom: top + device.snap(length),
            right_line,
            bottom_line,
        }
    }
}

/// Where the lines of a cell's own box lie: the box's outer edges, and the left edge of its
/// right line and the top edge of its bottom line.
#[derive(Clone, Copy)]
struct BoxPlace {
    left: Length,
    right: Length,
    top: Length,
    bottom: Length,
    right_line: Length,
    bottom_line: Length,
}

impl BoxPlace {
    /// The height `at` within the box: no higher than its top and no lower than its bottom.
    fn down_to(&self, at: Length) -> Length {
        at.clamp(self.top, self.bottom)
    }

    /// The box on the dots of `device` where its whole lines lie: its left and top edges and the
    /// edges of its right and bottom lines on their nearest dots, and its right and bottom edges
    /// its width and height, each on whole dots, from its left and top edges.
    fn snapped(&self, device: &Device) -> Self {
        let left = device.snap(self.left);
        let top = device.snap(self.top);
        Self {
            left,
            right: left + device.snap(self.right - self.left),
            top,
            bottom: top + device.snap(self.bottom - self.top),
            right_line: device.snap(self.right_line),
            bottom_line: device.snap(self.bottom_line),
        }
    }

    /// The box from `left` to `right` across and from `top` to `bottom` down, each line of
    /// `borders` inside its edge.
    fn new(
        (borders, (left, right)): (&Sides<Option<Border>>, (Length, Length)),
        (top, bottom): (Length, Length),
    ) -> Self {
        Self {
            left,
            right,
            top,
            bottom,
            right_line: right - width(borders.right),
            bottom_line: bottom - width(borders.bottom),
        }
    }

    /// Moves each line that `edges` places to its inner edge, with its thickness outward, and
    /// the box's edge to the line's outer edge.
    fn take_inner_edges(&mut self, edges: &Sides<Option<(Length, Length)>>) {
        if let Some((at, thick)) = edges.left {
            self.left = at - thick;
        }
        if let Some((at, thick)) = edges.right {
            (self.right_line, self.right) = (at, at + thick);
        }
        if let Some((at, thick)) = edges.top {
            self.top = at - thick;
        }
        if let Some((at, thick)) = edges.bottom {
            (self.bottom_line, self.bottom) = (at, at + thick);
        }
    }
}

/// Horizontal shift anchoring a right-to-left (`w:bidiVisual`) table with positive cell spacing
/// onto its device-snapped leftmost grid line (`device.snap(edge)`) under
/// `CellBoxLines::InnerEdges`.
fn spaced_rtl_shift(
    device: &Device,
    edge: Length,
    rtl: bool,
    spaced: bool,
    inner_edges: bool,
) -> Length {
    if rtl && spaced && inner_edges {
        device.snap(edge) - edge
    } else {
        Length::ZERO
    }
}

/// The inner edge of each side line of a cell's own box, the edge toward the cell's content, with
/// the line's thickness on `device`, in a table with cell spacing (zero or positive), for a box of
/// the cell `margins` whose exact edges lie at `left` and `right` across, and whose row runs down
/// from `top` to `bottom`, with the gap above the box from the row's top (`opening`) and the gap
/// below the box to the next row's top or the table's closing foot (`closing`).
///
/// Each line's inner edge lies its side's margin, rounded to the nearest whole dots, outside the
/// edge of the cell's text on the dots, but the line stays inside the box: its outer edge lies
/// no further out than the box edge's nearest dot, a half up. Across, each edge of the box goes
/// to whole twips, a half up, and the edge of the text, the line's width and the margin inside
/// that edge, rounds to the nearest dot, a half up. Down, the row's top and the outer edge of the
/// table's line below the box go to their nearest dots, a half up, and the box lies inside the
/// table's lines above and below; the top of the text lies the line's own width and the top
/// margin below the box's top, and the bottom of the text the line's own width and the bottom
/// margin above the box's bottom, each rounded to the nearest dot, a half toward the content.
/// The line keeps its thickness on the device outward from its inner edge.
#[cfg(test)]
fn inner_edges(
    device: &Device,
    borders_and_margins: (&Sides<Option<Border>>, &Sides<Length>),
    across: (Length, Length),
    down: (Length, Length),
    around: (Length, Length),
) -> Sides<Option<(Length, Length)>> {
    inner_edges_at(
        device,
        borders_and_margins,
        across,
        down,
        around,
        Length::ZERO,
    )
}

/// Places a spaced cell's four box lines from their inner edges, adding `origin_shift` after
/// rounding `left` and `right` to whole twips so spaced right-to-left tables step across from
/// their device-snapped left edge.
fn inner_edges_at(
    device: &Device,
    (borders, margins): (&Sides<Option<Border>>, &Sides<Length>),
    (left, right): (Length, Length),
    (top, bottom): (Length, Length),
    (opening, closing): (Length, Length),
    origin_shift: Length,
) -> Sides<Option<(Length, Length)>> {
    let band = |border: Option<Border>| {
        border.map(|border| (width(Some(border)), table_band_width(device, border)))
    };
    let twips = |v: Length| v.nearest_whole(Length::UNITS_PER_TWIP);
    let (m, on_dots) = (margins, |margin: Length| device.snap(margin));
    let (left, right) = (origin_shift + twips(left), origin_shift + twips(right));
    let (top, foot) = (
        device.snap(top) + opening,
        device.snap(bottom + closing) - closing,
    );
    Sides {
        left: band(borders.left).map(|(width, thick)| {
            let text = device.snap(left + width + m.left);
            (
                (text - on_dots(m.left)).max(device.snap(left) + thick),
                thick,
            )
        }),
        right: band(borders.right).map(|(width, thick)| {
            let text = device.snap(right - width - m.right);
            (
                (text + on_dots(m.right)).min(device.snap(right) - thick),
                thick,
            )
        }),
        top: band(borders.top).map(|(width, thick)| {
            let text = device.snap(top + width + m.top);
            ((text - on_dots(m.top)).max(device.snap(top) + thick), thick)
        }),
        bottom: band(borders.bottom).map(|(width, thick)| {
            let text = device.snap_half_down(foot - width - m.bottom);
            (
                (text + on_dots(m.bottom)).min(device.snap(foot) - thick),
                thick,
            )
        }),
    }
}

#[cfg(test)]
mod tests;
