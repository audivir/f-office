//! Tables: grid lines, cell text areas, row heights, page breaks and borders.

mod borders;
mod cell_slots;
mod clips;
mod columns;
mod floating;
mod flow;
mod frames;
mod keeps;
mod merges;
mod nested;
mod overlap;
mod part_records;
mod row_breaks;
mod row_flow;
mod row_starts;
mod rows;
mod shape;
mod split;
mod touching;
mod turned;

use std::borrow::Cow;
use std::ops::Range;
use std::rc::Rc;

use f_office_paint::{Item, Point};
use f_office_units::Length;

use super::decisions::{
    self, CellGaps, CellParts, ClipOpening, DeletedTableAtTop, RowAlignmentSource, TableRules,
    WrapsInsideTable,
};
use super::floating::SquareKind;
use super::{CellEdgeParts, Column, Layout, Rest, Within};
use crate::body::Block;
use crate::props::{Anchor, Border, Color, ShadingFill, ShadingPattern};
use crate::quirks::Quirks;
use crate::styles::TableStyle;
use crate::table::{
    Cell, HeightRule, Look, Row, Table, TableAlignment, TablePlacement, VerticalAlign,
};
pub(crate) use cell_slots::{CellAlone, CellItems, CellSlot};
pub(super) use clips::CellClips;
use keeps::Around;
use merges::{FirstPart, Merges};
pub(super) use row_flow::RowFlow;
pub(crate) use row_starts::ColumnKeep;
pub(super) use row_starts::{RowStart, RowStarts, RowVia};
pub(super) use rows::CellFloor;
use shape::{Shape, TableGrid};

/// How the rows of a table break across pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Paging {
    /// They do not: a table in a cell, or a floating table that stays whole.
    Whole,
    /// A row that does not end above the body's end goes on on the next page.
    ByBottom,
}
pub(super) use split::Fragment;
pub(super) use turned::{DOWN, TurnedImages, UP, after, turn_item};

/// Four values, one for each side of a cell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Sides<T> {
    top: T,
    left: T,
    bottom: T,
    right: T,
}

/// Diagonal borders of a cell (`w:tl2br` and `w:tr2bl`), kept in visual direction even in RTL
/// (`w:bidiVisual`) tables.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Diagonals {
    tl2br: Option<Border>,
    tr2bl: Option<Border>,
    /// Whether the cell's borders, after the style cascade, name a diagonal side at all, also
    /// one that draws no line, such as `nil`.
    named: bool,
}

impl Diagonals {
    /// Whether neither diagonal border is set.
    const fn is_empty(self) -> bool {
        self.tl2br.is_none() && self.tr2bl.is_none()
    }
}

/// How a line that closes a table or its part below a row starts its dashes on a target that
/// starts such lines early (`ClosingDashStart::Early`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClosingStart {
    /// A lead further left: the row's cells run from left to right and no merged region comes
    /// down into the row from the row above or goes on from it into the row below.
    Lead,
    /// Where the lines between rows start: the row's cells run from right to left, or a merged
    /// region comes down into the row or goes on below it, as across a page's foot.
    InPlace,
}

/// How a cell meets a merged region (`w:vMerge`) that comes down from the row above it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MergeAbove {
    /// The cell continues no merged region from the row above.
    Unmerged,
    /// The cell continues a merged region from the row above at the top of a page, or below the
    /// header rows that repeat there: it starts the region's part on that page and takes a top
    /// line of its own.
    PartStart,
    /// The cell continues a merged region from the row above on the same page, below no
    /// repeated header rows, and so has no top line of its own.
    Joined,
}

impl MergeAbove {
    /// How a cell meets the row above it: `merged` when it continues a merged region from that
    /// row, and `joined` when it also meets that row on the same page, below no repeated header
    /// rows.
    const fn of(merged: bool, joined: bool) -> Self {
        match (merged, joined) {
            (false, _) => Self::Unmerged,
            (true, false) => Self::PartStart,
            (true, true) => Self::Joined,
        }
    }
}

/// A cell with its grid lines and its settings after the cascade.
#[derive(Clone)]
struct Slot<'t> {
    cell: &'t Cell,
    /// The previous cell of the same row in logical document stream order, if any.
    prev_cell: Option<&'t Cell>,
    /// The next cell of the same row in logical document stream order, if any.
    next_cell: Option<&'t Cell>,
    /// What the table style gives the paragraphs of the cell.
    style: TableStyle,
    /// The shading that the cell's fill draws (see `TableGrid::fill_shading`).
    shading: Option<ShadingFill>,
    /// The shading with its pattern that the cell takes from the cell that holds its table,
    /// where its own shading and its table style give it none (see `TableGrid::held_shading`).
    held_shading: Option<(Color, Option<ShadingPattern>)>,
    /// The first grid column that the cell covers.
    first: usize,
    /// The index of its row in the table.
    row: usize,
    /// How the cell meets a merged region that comes down from the row above.
    merge_above: MergeAbove,
    /// Whether this slot belongs to a floating table (`w:tblpPr`).
    floating: bool,
    /// Whether the cell in the row below continues this cell's merged region.
    merged_below: bool,
    /// How a line that closes the table or its part below the cell's row starts its dashes,
    /// where the target starts such lines early.
    closing_start: ClosingStart,
    /// The x of the grid line on its left.
    left: Length,
    /// The x of the grid line on its right.
    right: Length,
    /// The x of the table's leftmost grid line.
    edge: Length,
    /// How far the place that the table's lines are drawn from lies right of the device grid
    /// (see `TableGrid::rounding`).
    rounding: Option<Length>,
    /// What the table's grid shift gains when it is rounded up to whole twips (see
    /// `TableGrid::twip_rest`).
    twip_rest: Length,
    /// The dot that a line's center on exactly half a dot is rounded away from (see
    /// `TableGrid::halves_away_from`).
    halves_away_from: Option<Length>,
    /// The side on which a vertical line an odd number of dots wide takes its extra dot (see
    /// `TableGrid::extra_dot`).
    extra_dot: shape::ExtraDot,
    /// The width below which the line on the right of the cell takes the extra dot of an odd
    /// number of dots on the left, where it is the line at the leading edge of its row (see
    /// `TableGrid::leading_left_dot_below`).
    leading_left_dot_below: Option<Length>,
    /// How far right of their exact places a table with cell spacing draws its outline and its
    /// cells' boxes (see `TableGrid::drawn_shift`).
    drawn_shift: Length,
    /// What the start of the cell's text takes from its table (see `TableGrid::text_start`).
    text_start: shape::TextStart,
    /// The outer edge of the table in fixed-point points (see `TableGrid::outer_place`).
    outer_place: Option<crate::grid::FixedPlace>,
    margins: Sides<Length>,
    /// Whether the cell, the table or its style sets the left margin, or the target gives a left
    /// margin that none of them sets its default.
    left_margin_set: bool,
    borders: Sides<Option<Border>>,
    /// The cell's diagonal borders (`w:tl2br` and `w:tr2bl`) after style cascade.
    diagonals: Diagonals,
    /// The cell's own borders, from its properties, its table style's regions or the table's
    /// borders, before they meet the lines of the cells beside it and above it.
    own_borders: Sides<Option<Border>>,
    /// Width of the cell's unmirrored OOXML left own border (before `<w:bidiVisual/>` mirroring
    /// and neighbor border collapse), which sets the minimum left text start in collapsed cells.
    logical_own_left: Length,
    /// The lines with which a cell of a table with cell spacing draws its own box: those of
    /// `borders`, but where the target draws a side that the cell does not set with the table's
    /// inside line of that side's direction, at the table's edges as well. The box keeps the room
    /// of the lines of `borders`.
    box_lines: Sides<Option<Border>>,
    /// The height that the cell's top border takes above its top margin: the cell's own top
    /// line, or the part of the line drawn there (`borders.top`, the wider of the cell's own
    /// line and the bottom line of the cell above) below the cell's top margin, whichever is
    /// larger.
    top_room: Length,
    /// The height that the cell's bottom border takes below a row at the bottom of the table or
    /// page: its width and space, or the space of a `none` bottom side with `w:space`.
    bottom_room: Length,
    /// The parts in which the cell's top line is drawn below the row before it on one page,
    /// where each cell above draws its own bottom line along its width; empty where the top
    /// line is drawn whole (`borders.top`), as below one cell that covers the whole cell.
    top_parts: Vec<TopPart>,
    /// Where the cell's own box lies, in a table with cell spacing.
    gaps: Option<Gaps>,
    /// The parts of the cell's left and right lines as they are drawn, made once with the
    /// slot.
    sides: borders::SideLines,
    /// The resolved layout mode of this cell's enclosing table (`fixed` vs `autofit`).
    table_layout: Option<crate::table::TableLayout>,
    /// Where the cell's clip opens among its content, which its row's height rule decides on
    /// a target that cuts what a cell draws.
    clip_opening: ClipOpening,
}

/// A part of a cell's top line, which a cell of the row above draws along its width: the line
/// `border` with the ends that a top line of a cell between the grid lines `left` and `right`
/// and with the vertical lines `sides` would have, within the ends of the cell's own top line.
/// Over grid columns that no cell above covers, `left` and `right` are the grid lines of those
/// columns and `sides` the lines of the cells above beside them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TopPart {
    left: Length,
    right: Length,
    sides: (Option<Border>, Option<Border>),
    border: Border,
}

impl TopPart {
    /// The part of a right-to-left table, whose grid is mirrored, as [`Slot::mirrored`] gives
    /// its slot.
    fn mirrored(self) -> Self {
        Self {
            left: self.right,
            right: self.left,
            sides: (self.sides.1, self.sides.0),
            ..self
        }
    }
}

/// In a table with cell spacing, each cell draws its own box. The gaps run from the grid lines
/// on the left and the right of the cell, and from the top and the bottom of its row, to the
/// outer edges of the box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Gaps {
    left: Length,
    right: Length,
    top: Length,
    bottom: Length,
    /// The distance below the box's outer bottom to the next row's top (one spacing) or, in the
    /// last row, to the outer bottom of the table's closing border (twice the spacing plus that
    /// border's width).
    closing: Length,
    /// The table's cell spacing.
    spacing: Length,
    /// Whether the table's cells run from right to left (`w:bidiVisual`).
    right_to_left: bool,
}

impl<T> Sides<T> {
    /// The sides with left and right swapped.
    fn mirrored(self) -> Self {
        Self {
            left: self.right,
            right: self.left,
            ..self
        }
    }
}

/// The shading of `cell` with its pattern: its own (`w:shd`), else the one that its table style
/// `style` gives it.
fn own_or_style_shading(
    cell: &Cell,
    style: &TableStyle,
) -> Option<(Color, Option<ShadingPattern>)> {
    cell.shading
        .map(|color| (color, cell.shading_pattern))
        .or_else(|| style.shading.map(|color| (color, style.shading_pattern)))
}

/// The shading that a cell draws: `own`, its own or its table style's, where it draws a fill;
/// else the one that the cell takes from the cell that holds its table, `held`, where it takes
/// one; else `own`.
fn own_or_held_shading(
    own: Option<(Color, Option<ShadingPattern>)>,
    held: Option<(Color, Option<ShadingPattern>)>,
) -> Option<(Color, Option<ShadingPattern>)> {
    match held {
        Some(held) if shading_fill(own).is_none() => Some(held),
        _ => own,
    }
}

/// The fill that `shading`, a color with its pattern, draws, or `None`.
fn shading_fill(shading: Option<(Color, Option<ShadingPattern>)>) -> Option<ShadingFill> {
    let (color, pattern) = shading.map_or((None, None), |(color, pattern)| (Some(color), pattern));
    ShadingFill::of(color, pattern)
}

impl Slot<'_> {
    /// The vertical alignment of the cell's content: the cell's own `w:vAlign`, else the one
    /// that its table style gives it, from the style or from a region that the cell is in.
    fn align(&self) -> Option<VerticalAlign> {
        self.cell.align.or(self.style.align)
    }

    /// The slot of a right-to-left table, whose grid is mirrored: its edges come from the
    /// mirrored grid lines in the other order, and its leading border, margin and gap, which
    /// the cell gives as left, are at the right.
    fn mirrored(self) -> Self {
        Self {
            left: self.right,
            right: self.left,
            margins: self.margins.mirrored(),
            borders: self.borders.mirrored(),
            own_borders: self.own_borders.mirrored(),
            box_lines: self.box_lines.mirrored(),
            top_parts: self.top_parts.into_iter().map(TopPart::mirrored).collect(),
            gaps: self.gaps.map(|gaps| Gaps {
                left: gaps.right,
                right: gaps.left,
                ..gaps
            }),
            ..self
        }
    }

    /// The fill of the cell's own shading, else its style's ([`own_or_style_shading`]), also
    /// where the cell goes on with a merged cell and draws the region's fill.
    fn own_fill(&self) -> Option<ShadingFill> {
        shading_fill(own_or_style_shading(self.cell, &self.style))
    }

    /// Whether the slot's cell continues a merged region from the row above.
    fn merged_above(&self) -> bool {
        self.merge_above != MergeAbove::Unmerged
    }

    /// Whether the slot's cell continues a merged region from the row above on the same page,
    /// with no top line of its own ([`MergeAbove::Joined`]).
    fn joined_above(&self) -> bool {
        self.merge_above == MergeAbove::Joined
    }

    /// Whether the slot lays its text out turned: a cell with a text direction that is no part
    /// of a vertical merge. A turned cell that starts a merge keeps its text upright, since its
    /// lines would break to the region's height, which this layout does not know yet.
    fn turned(&self) -> bool {
        !self.upright() && !self.merged_above() && !self.merged_below
    }

    /// Whether the slot's cell lays its lines out horizontally (`lrTb`, `tb`, `lrTbV`, `tbV`),
    /// rather than in a quarter-turned frame.
    fn upright(&self) -> bool {
        self.cell.direction.is_horizontal()
    }

    /// The grid line on the slot's left as a table with cell spacing draws its lines from it,
    /// the slot's `drawn_shift` right of its exact place.
    fn drawn_left(&self) -> Length {
        self.left + self.drawn_shift
    }

    /// The grid line on the slot's right as a table with cell spacing draws its lines from it,
    /// the slot's `drawn_shift` right of its exact place.
    fn drawn_right(&self) -> Length {
        self.right + self.drawn_shift
    }

    /// The text column of the cell, in the room that [`decisions::cell_text_room`] gives it.
    fn column(&self, quirks: &crate::quirks::Quirks) -> Column {
        let parts = CellParts {
            left: self.left,
            right: self.right,
            margins: (self.margins.left, self.margins.right),
            left_margin_set: self.left_margin_set,
            lines: (width(self.borders.left), width(self.borders.right)),
            own_left_line: self.logical_own_left,
            gaps: self.gaps.map(|gaps| CellGaps {
                left: gaps.left,
                right: gaps.right,
                spacing: gaps.spacing,
            }),
            upright: self.upright(),
            text_rest: self.text_start.rest,
            edge_aligned: self.text_start.edge_aligned,
        };
        let room = decisions::cell_text_room(quirks, &parts);
        let (box_left, box_right) = match self.gaps {
            Some(gaps) => (
                self.left + gaps.left + width(self.borders.left),
                self.right - gaps.right - width(self.borders.right),
            ),
            None => (
                self.left + width(self.borders.left).div_toward_zero(2),
                self.right - width(self.borders.right).div_toward_zero(2),
            ),
        };
        let cell_box = Some((box_left, (box_right - box_left).max(Length::ZERO)));
        let border_half = if self.gaps.is_none() {
            width(self.own_borders.left)
                .div_toward_zero(2)
                .toward_zero_whole(Length::UNITS_PER_TWIP)
                .min(room.inner)
        } else {
            Length::ZERO
        };
        let glyphs = if self.cell.direction == crate::table::TextDirection::EastAsianHorizontal {
            super::CellGlyphs::EastAsianTurned
        } else {
            super::CellGlyphs::Upright
        };
        Column {
            left: room.left,
            within: Within::Cell(
                CellEdgeParts {
                    table: self.edge,
                    grid: self.left,
                    inner: room.inner,
                    outer: self.outer_place,
                },
                border_half,
                glyphs,
            ),
            origin: Length::ZERO,
            width: room.width,
            // The cell's shading, its own, its style's or, where these draw no fill, the one
            // that it takes from the cell that holds its table, becomes the cell's fill, which
            // the text of the cell stands on and which a table nested in the cell takes.
            cell: Some(Rc::new({
                let (shading, shading_pattern) = own_or_held_shading(
                    own_or_style_shading(self.cell, &self.style),
                    self.held_shading,
                )
                .map_or((None, None), |(color, pattern)| (Some(color), pattern));
                TableStyle {
                    shading,
                    shading_pattern,
                    ..self.style.clone()
                }
            })),
            cell_box,
            cell_fill_edges: None,
            in_fixed_table: self.table_layout == Some(crate::table::TableLayout::Fixed),
        }
    }

    /// The left and right x of the cell's fill: inside the lines of its own box with cell
    /// spacing; else between the grid lines, or where the target's `quirks` fill inside the
    /// lines ([`decisions::fill_inside_lines`]) on whole
    /// dots, half the width of the cell's own border on each side inside the place from which
    /// the line there is centered, and that place itself on a side without a border of its
    /// own, also under the line that the cell beside it draws there
    /// ([`borders::SideLines::fill`]).
    fn fill(&self, quirks: &Quirks) -> (Length, Length) {
        match self.gaps {
            Some(gaps) => (
                self.drawn_left() + gaps.left + width(self.borders.left),
                self.drawn_right() - gaps.right - width(self.borders.right),
            ),
            None => decisions::fill_inside_lines(quirks, || self.sides.fill())
                .unwrap_or((self.left, self.right)),
        }
    }

    /// The left and right x of the cell's second fills over its text lines
    /// ([`decisions::cell_line_fills`]): its left and right margins, each in whole dots as
    /// `snap` gives them, inside its fill with cell spacing; else inside its grid lines, or
    /// where the target fills inside the lines ([`decisions::fill_inside_lines`]), inside the
    /// places on the device grid from which its side lines are centered
    /// ([`borders::SideLines::centers`]).
    fn line_fill(&self, quirks: &Quirks, snap: impl Fn(Length) -> Length) -> (Length, Length) {
        let (left, right) = match self.gaps {
            Some(_) => self.fill(quirks),
            None => decisions::fill_inside_lines(quirks, || self.sides.centers())
                .unwrap_or((self.left, self.right)),
        };
        (
            left + snap(self.margins.left),
            right - snap(self.margins.right),
        )
    }
}

/// A cell and the grid columns that it covers, from `first` up to `end`.
#[derive(Clone, Copy)]
struct Span<'t> {
    cell: &'t Cell,
    cell_index: usize,
    first: usize,
    end: usize,
}

/// The layout width of a border (including its shadow room and border space), or zero when there
/// is no line.
fn width(border: Option<Border>) -> Length {
    border.map_or(Length::ZERO, |b| b.total_width() + b.space)
}

/// The room that a border keeps between its edge and the content: its width, shadow room, and
/// space, or zero when there is no line.
fn line_room(border: Option<Border>) -> Length {
    width(border)
}

/// Where two cells meet, the wider of their two lines is drawn. A line wins over no line.
fn heavier(own: Option<Border>, other: Option<Border>) -> Option<Border> {
    match (own, other) {
        (Some(a), Some(b)) if b.width > a.width => Some(b),
        (None, other) => other,
        (own, _) => own,
    }
}

/// Where two cells meet, the line that the table draws: a line over no line, and of two lines,
/// `own` of the cell that lays out the line and `other` of the cell beside it, the one that the
/// target draws ([`TableRules::meeting_line`]).
fn drawn_line(rules: &TableRules, own: Option<Border>, other: Option<Border>) -> Option<Border> {
    match (own, other) {
        (Some(a), Some(b)) => Some(rules.meeting_line(a, b)),
        _ => heavier(own, other),
    }
}

/// The part of a table that its column or page holds from a place on.
#[derive(Clone, Copy, Debug)]
struct FlowPart {
    /// The part's height, with the line that closes it.
    height: Length,
    /// Whether the rows break there, or the whole table fits.
    breaks: bool,
    /// Whether no row and no line of the first has room there.
    empty: bool,
}

/// How the part of a floating table ends on the page where the table starts.
#[derive(Clone, Copy, Debug)]
struct StartPart {
    /// How far the end of the rows' room lies below the body's end.
    shift: Length,
    /// Whether the first row stays without room.
    first_part: FirstPart,
}

/// Outcomes of laying out a table's rows for floating-table wrap bookkeeping.
pub(super) struct RowsOutcome {
    /// When row 0 moved whole onto a new `(page, column)` with a positive text-anchor offset,
    /// that new starting area and its shifted top.
    pub(super) moved_whole: Option<((usize, usize), Length)>,
    /// The bottom of the part where a floating table starts, when its start shift moved the
    /// end of that part's room and the rows went on past it.
    pub(super) start_part_bottom: Option<Length>,
}

#[derive(Default)]
struct CellMeasureBounds {
    min: Option<Length>,
    max: Length,
    turned_max: Option<Length>,
    turned_sum: Length,
}

impl CellMeasureBounds {
    fn include_content(&mut self, content: columns::CellContent) {
        if let Some(w) = content.min {
            self.min = Some(self.min.map_or(w, |c| c.max(w)));
        }
        self.max = self.max.max(content.max);
    }

    fn finish(mut self) -> columns::CellContent {
        if let Some(tp) = self.turned_max {
            let extra = crate::params::MIN_TABLE_CELL_CONTENT;
            let t_min = tp + extra;
            let t_max = self.turned_sum + extra;
            self.min = Some(self.min.map_or(t_min, |c| c.max(t_min)));
            self.max = self.max.max(t_max);
        }
        columns::CellContent {
            min: self.min,
            max: self.max,
        }
    }
}

impl Layout<'_> {
    /// Warns of the features of a table that F-Office does not apply: the rows' own
    /// ([`Layout::warn_of_row_features`]) once for each row.
    fn warn_of_table_features(&mut self, grid: &TableGrid) {
        self.warn_of_row_features(grid);
    }

    /// Warns once for each row of a table whose own alignment or cell spacing F-Office does
    /// not apply, where it would move the row's cells: an alignment other than the table's, in
    /// a table narrower than its column, where each row lies at its own
    /// (`RowAlignmentSource::EachRow`, from `w:jc` of `w:trPr`, else of `w:tblPrEx`) or where the
    /// target keeps every row at the table's (`RowAlignmentSource::Table`, from `w:trPr` only),
    /// and an own cell spacing (`w:tblCellSpacing` of `w:trPr`, else of `w:tblPrEx`) other than
    /// the one that the row takes, on a target that lays out every row with its table's
    /// (`TableRules::row_spacing`). The warnings name the part that holds the table, which sets
    /// its rows' own properties.
    fn warn_of_row_features(&mut self, grid: &TableGrid) {
        let alignment = grid.props.alignment.unwrap_or(TableAlignment::Start);
        let narrower = grid.width() < self.column.width;
        let source = grid
            .table_rules
            .row_alignment_source(self.settings.mode_rules);
        for (index, row) in grid.table.rows.iter().enumerate() {
            let own = match source {
                RowAlignmentSource::Table => row.alignment,
                RowAlignmentSource::FirstRow => None,
                RowAlignmentSource::EachRow => row.own_alignment(),
            };
            let aligns = own.is_some_and(|own| own != alignment);
            let spaces = row
                .own_spacing()
                .is_some_and(|own| grid.row_spacing(index) != Some(own));
            let features = [
                (aligns && narrower, crate::Feature::RowAlignment),
                (spaces, crate::Feature::RowCellSpacing),
            ];
            for (_, feature) in features.into_iter().filter(|(acts, _)| *acts) {
                self.warn_of_feature(feature, grid.table.part.as_str());
            }
        }
    }

    /// Measures each cell's minimum (widest unbreakable word) and maximum (unwrapped line) content
    /// width with that cell's resolved table-style context (`column.cell`), for autofit tables.
    pub(super) fn least_widths_for(
        &mut self,
        table: &Table,
        style: &TableStyle,
    ) -> Vec<Vec<columns::CellContent>> {
        self.measure_table_content(table, style, 0).0
    }

    /// Like [`Self::least_widths_for`], also returning whether measuring the table mutated list
    /// counters or earlier-tab state (which prevents single-cell incremental re-measurement).
    pub(super) fn least_widths_and_numbering_for(
        &mut self,
        table: &Table,
        style: &TableStyle,
    ) -> (Vec<Vec<columns::CellContent>>, bool) {
        self.measure_table_content(table, style, 0)
    }

    /// Measures content widths for a single cell `(row_idx, cell_idx)` of an autofit table
    /// without re-measuring every other cell. Returns `(content, numbering_mutated)`.
    pub(in crate::layout::table) fn measure_single_cell_content(
        &mut self,
        table: &Table,
        style: &TableStyle,
        context: &shape::Context,
        row_idx: usize,
        cell_idx: usize,
    ) -> Option<(columns::CellContent, bool)> {
        let cell = table.rows.get(row_idx)?.cells.get(cell_idx)?;
        let cell_style = shape::cell_style_and_margins(table, style, context, row_idx, cell_idx)?;
        let numbering = self.numbering.clone();
        let (pictures, drawings) = (self.output.pictures.len(), self.output.drawings.len());
        let outer_cell = self.column.cell.clone();
        let prev_measuring = self.shaper.set_measuring_table(true);
        let measured = self.layout_without_warnings(|layout| {
            layout.measure_cell_content(cell, cell_style, context, 0)
        });
        self.shaper.set_measuring_table(prev_measuring);
        let mutates_numbering = !self.numbering.counters_eq(&numbering)
            || self.numbering.has_earlier_tab() != numbering.has_earlier_tab();
        self.column.cell = outer_cell;
        self.output.pictures.truncate(pictures);
        self.output.drawings.truncate(drawings);
        self.numbering = numbering;
        Some((measured, mutates_numbering))
    }

    fn measure_table_content(
        &mut self,
        table: &Table,
        style: &TableStyle,
        depth: usize,
    ) -> (Vec<Vec<columns::CellContent>>, bool) {
        let mut props = style.table.clone();
        props.apply(&table.props);
        if props.layout == Some(crate::table::TableLayout::Fixed)
            || (depth == 0 && props.layout.is_none() && self.column.in_fixed_table)
        {
            return (Vec::new(), false);
        }
        let context = self.shape_context();
        let styles = shape::cell_styles_and_margins(table, style, &context);
        let numbering = self.numbering.clone();
        let (pictures, drawings) = (self.output.pictures.len(), self.output.drawings.len());
        let outer_cell = self.column.cell.clone();
        let prev_measuring = self.shaper.set_measuring_table(true);
        let measured = self.layout_without_warnings(|layout| {
            let mut rows = Vec::with_capacity(table.rows.len());
            for (row_idx, row) in table.rows.iter().enumerate() {
                let mut cells = Vec::with_capacity(row.cells.len());
                for (cell_idx, cell) in row.cells.iter().enumerate() {
                    let cell_style = styles
                        .get(row_idx)
                        .and_then(|r| r.get(cell_idx))
                        .cloned()
                        .unwrap_or_default();
                    cells.push(layout.measure_cell_content(cell, cell_style, &context, depth));
                }
                rows.push(cells);
            }
            rows
        });
        self.shaper.set_measuring_table(prev_measuring);
        let mutates_numbering = !self.numbering.counters_eq(&numbering)
            || self.numbering.has_earlier_tab() != numbering.has_earlier_tab();
        self.column.cell = outer_cell;
        self.output.pictures.truncate(pictures);
        self.output.drawings.truncate(drawings);
        self.numbering = numbering;
        (measured, mutates_numbering)
    }

    fn measure_cell_content(
        &mut self,
        cell: &Cell,
        cell_style: shape::CellMeasureStyle,
        context: &shape::Context,
        depth: usize,
    ) -> columns::CellContent {
        self.column.cell = Some(Rc::new(cell_style.style));
        let turned = !cell.direction.is_horizontal();
        let margins = (cell_style.margin_left, cell_style.margin_right);
        let room = (margins, cell_style.grid_width);
        let mut bounds = CellMeasureBounds::default();
        for block in cell.shown_blocks() {
            match block {
                Block::Paragraph(paragraph) => {
                    self.measure_cell_paragraph(paragraph, turned, room, &mut bounds);
                }
                Block::Table(nested) if depth < crate::params::MAX_NESTED_TABLE_MEASURE_DEPTH => {
                    let nested_style = self.styles.table(nested.props.style.as_deref());
                    let (nested_cells, _) =
                        self.measure_table_content(nested, &nested_style, depth + 1);
                    let nested_bounds = columns::intrinsic_table_bounds(
                        nested,
                        &nested_style,
                        context,
                        &nested_cells,
                    );
                    bounds.include_content(nested_bounds);
                }
                Block::Table(_) => {}
            }
        }
        for paragraph in &cell.deleted_paragraphs {
            self.measure_cell_paragraph(paragraph, turned, room, &mut bounds);
        }
        bounds.finish()
    }

    fn measure_cell_paragraph(
        &mut self,
        paragraph: &crate::body::Paragraph,
        turned: bool,
        ((margin_left, margin_right), grid_width): ((Length, Length), Length),
        bounds: &mut CellMeasureBounds,
    ) {
        let resolved = self.resolve(paragraph);
        if turned {
            if let Some(w) = self.turned_cell_width(paragraph, &resolved) {
                bounds.turned_max = Some(bounds.turned_max.map_or(w, |c| c.max(w)));
                bounds.turned_sum += w;
            }
        } else {
            if let Some(w) =
                self.least_width(paragraph, &resolved, margin_left, margin_right, grid_width)
            {
                bounds.min = Some(bounds.min.map_or(w, |c| c.max(w)));
            }
            let max_w = self.cell_unbroken_width(paragraph, &resolved, margin_left, grid_width);
            bounds.max = bounds.max.max(max_w);
        }
    }

    /// What a table's shape takes from the layout.
    fn shape_context(&self) -> shape::Context {
        shape::Context {
            rules: self.settings.mode_rules,
            device: self.device,
            table_rules: decisions::TableRules::of(&self.context.quirks),
            right_to_left: self.section.right_to_left,
            align_rows: self.settings.align_tables_row_by_row == crate::styles::CompatFlag::On,
        }
    }

    /// Whether the block `next` is a table that goes on the table `table` as more rows of it:
    /// Word joins floating tables with the same properties and grid that follow each other
    /// directly, and, on a target that joins touching tables
    /// ([`TableRules::joins_touching_tables`]), tables in the flow that follow each other
    /// directly and take the same table style. A table without rows, such as one whose rows
    /// all go in a view without markup, holds nothing to join and takes no part in a join of
    /// tables in the flow.
    pub(super) fn goes_on(&self, table: &Table, next: Option<&crate::body::Block>) -> bool {
        let Some(crate::body::Block::Table(next)) = next else {
            return false;
        };
        if table.props.placement.is_some() {
            return next.props.lays_out_as(&table.props) && next.grid == table.grid;
        }
        next.props.placement.is_none()
            && !table.rows.is_empty()
            && !next.rows.is_empty()
            && TableRules::of(&self.context.quirks).joins_touching_tables()
            && self
                .styles
                .same_table_style(table.props.style.as_deref(), next.props.style.as_deref())
    }

    /// Adds the rows of `next`, a table that goes on `whole` ([`Self::goes_on`]), to `whole`:
    /// those of a floating table as they are, and those of a table in the flow with the rows'
    /// own properties in the grid of both tables ([`touching::join`]).
    pub(super) fn join_table(&self, whole: &mut Table, next: &Table) {
        if whole.props.placement.is_some() {
            whole.rows.extend(next.rows.iter().cloned());
            return;
        }
        let style = self.styles.table(whole.props.style.as_deref());
        let unset_side = (!style.resolved)
            .then(|| TableRules::of(&self.context.quirks).unset_side_margin())
            .flatten();
        touching::join(whole, next, &style.table, unset_side);
    }

    /// Lays out a table at the current position, with `rest` the blocks after it.
    pub(super) fn table(&mut self, table: &Table, rest: Rest<'_>) {
        let Some(shown) = self.shown_table(table) else {
            return;
        };
        let table: &Table = &shown;
        self.table_chain = super::TableChain::Ends;
        let style = self.styles.table(table.props.style.as_deref());
        // A floating table lies at its own place, and the text flows around it.
        // In a table cell it floats whenever it hangs on the text down; a negative offset down
        // uses the cell's upward-wrap pass so overlapping earlier lines wrap beside or move below
        // the table. A table with another anchor down floats there from the top of the cell's
        // text where the target says so, and otherwise stays in the flow of the cell.
        let from_top = decisions::cell_table_from_top(&self.context.quirks);
        let floats = |place: &TablePlacement| {
            self.column.cell.is_none() || place.vertical == Anchor::Text || from_top
        };
        if let Some(placement) = table.props.placement.filter(floats) {
            self.floating_table(table, style, placement);
            return;
        }
        self.break_page_before_table(table);
        self.after_break = false;
        self.section_previous = None;
        let kept_before = self.previous.as_ref().is_some_and(|previous| previous.kept);
        // The space after the paragraph before the table stays above it, unless contextual
        // spacing removes it before the first paragraph of the first cell.
        let table_prev = self.advance_before_table(table);
        self.place_column_top();
        let outer_table_prev = std::mem::replace(&mut self.table_prev_style, table_prev);
        let outer = self.column.clone();
        let numbering = self.numbering.clone();
        let (least, measure_mutates_numbering) = self.least_widths_and_numbering_for(table, &style);
        let mut table_column = outer.clone();
        let mut shape = Shape::new(
            table,
            style.clone(),
            &table_column,
            &self.shape_context(),
            &least,
        );
        let (narrowed, held) = if self.page.is_none() {
            self.clear_table_wraps(&mut shape, &outer, &mut table_column)
        } else {
            (false, None)
        };
        if narrowed {
            shape = self.shape_in_gap((table, style), (&outer, &table_column), &least, &shape);
        }
        let around = Around {
            column: &table_column,
            kept_before,
            rest,
        };
        let paginate = outer.cell.is_none();
        let paging = if paginate {
            Paging::ByBottom
        } else {
            Paging::Whole
        };
        let start_area = (self.output.pages.len(), self.column_index);
        let start = row_starts::TableStart {
            column: &outer,
            least: &least,
            measure_mutates_numbering,
            shape: &shape,
            numbering: &numbering,
            kept_before,
            table_prev: self.table_prev_style.as_ref(),
            outer_table_prev: outer_table_prev.as_ref(),
        };
        let hides_rows = matches!(shown, Cow::Owned(_));
        let frame = self.table_frame((&shown, hides_rows), &start, narrowed);
        let rows = self.enter_table_rows(frame);
        let flow = self.row_flow_of(&shape, held);
        let outer_flow = std::mem::replace(&mut self.row_flow, flow);
        self.rows(&mut shape, (paging, paginate.then_some(around)));
        self.leave_table_rows(rows);
        // The rows stopped at the start of a page, from which the layout goes on with them.
        if self.row_starts.stopped() {
            return;
        }
        self.end_row_flow(outer_flow);
        let moved = (self.output.pages.len(), self.column_index) != start_area;
        self.end_table(table, &shape, (outer, outer_table_prev), moved);
    }

    /// Ends a table that stood in the column `outer`, with `outer_table_prev` the style of the
    /// paragraph before the table that holds it, if any, after its rows, which `moved` to
    /// another column or page: the blocks after it go on in the column, and a chain of kept
    /// blocks goes on from its last row when that row is kept.
    fn end_table(
        &mut self,
        table: &Table,
        shape: &Shape,
        (outer, outer_table_prev): (Column, Option<String>),
        moved: bool,
    ) {
        let paginate = outer.cell.is_none();
        self.table_prev_style = outer_table_prev;
        self.column = outer;
        if moved && let Some(&(left, width)) = self.columns.get(self.column_index) {
            self.column.left = left;
            self.column.origin = left;
            self.column.width = width;
        }
        self.previous = None;
        self.cell_start = super::CellStart::after_table(self.column.cell.is_some());
        let kept_last = table
            .rows
            .len()
            .checked_sub(1)
            .is_some_and(|last| self.row_kept(shape, last));
        self.table_chain = if paginate && kept_last {
            super::TableChain::GoesOn
        } else {
            super::TableChain::Ends
        };
    }

    /// Moves an inline table (in body or inside a table cell) below overlapping
    /// `wrapTopAndBottom` bands or wrapped floating boxes (`self.squares`) that intrude into
    /// `outer` and leave no clear horizontal band wide enough for the table, or narrows
    /// `table_column` to the clear band beside intruding wraps when the table fits there. Wraps
    /// wholly outside `outer` (such as margin or other-column drawings) do not move the table.
    /// Returns whether `table_column` changed and the table's [`Shape`] must be rebuilt, and,
    /// where a wrap that starts below the table's top held the table where it lies, that wrap's
    /// top.
    fn clear_table_wraps(
        &mut self,
        shape: &mut Shape,
        outer: &Column,
        table_column: &mut Column,
    ) -> (bool, Option<Length>) {
        if self.bands.is_empty() && self.squares.is_empty() {
            return (false, None);
        }
        let Some((&grid_start, &grid_end)) = shape.grid.lines.first().zip(shape.grid.lines.last())
        else {
            return (false, None);
        };
        let table_span = (grid_start.min(grid_end), grid_start.max(grid_end));
        let col = (outer.left, outer.left + outer.width);
        let start_y = self.y;
        // Where a wrap that starts below `self.y` meets the table over its height, measure the
        // table's height, so that it stays only where it clears the wrap's top.
        let whole = self.wraps_inside(shape) == WrapsInsideTable::Table;
        let table_height = self.measure_table_for_wraps(shape, whole);
        let body_end =
            (self.column.cell.is_none() && self.page_has_no_line()).then(|| self.body_end());
        let inside_limit = (whole && table_height > Length::ZERO).then(|| self.row_limit(shape, 0));
        let resolved = resolve_table_wraps(
            TableWrapQuery {
                start_y,
                body_end,
                col,
                table_span,
                table_height,
                allow_side_shift: true,
                whole_height: whole,
                inside_limit,
            },
            &self.bands,
            &self.squares,
        );
        if resolved.y != start_y {
            self.move_to(resolved.y);
        }
        if let Some((gl, gw)) = resolved.narrowed {
            table_column.left = gl;
            table_column.width = gw;
            return (true, resolved.held);
        }
        (false, resolved.held)
    }

    /// The shape of `table` with `style` that the wraps of the page moved across from the column
    /// `outer` into the gap `gap`, where `before` was its shape in `outer`: built for the column
    /// whose width gives its widths ([`decisions::gap_table_column`]) and aligned in the gap. A
    /// table that does not follow the body's column is built for the gap.
    fn shape_in_gap<'t>(
        &self,
        (table, style): (&'t Table, TableStyle),
        (outer, gap): (&Column, &Column),
        least: &[Vec<columns::CellContent>],
        before: &Shape<'t>,
    ) -> Shape<'t> {
        let context = self.shape_context();
        let widths = if before.follows_column() {
            decisions::gap_table_column(&self.context.quirks, (outer, gap))
        } else {
            gap
        };
        let mut shape = Shape::new(table, style, widths, &context, least);
        shape.realign_to(gap, &context);
        shape
    }

    /// What a wrap that starts inside the height of `shape`'s table moves: for an inline table
    /// of the body, what the target says ([`decisions::wraps_inside_table`]); nothing for any
    /// other table.
    fn wraps_inside(&self, shape: &Shape) -> WrapsInsideTable {
        let body = self.page.is_none() && self.story.is_none() && self.column.cell.is_none();
        if !(body && shape.follows_column()) {
            return WrapsInsideTable::Nothing;
        }
        decisions::wraps_inside_table(&self.context.quirks, self.uses_modern_floating_layout())
    }

    /// Measures `shape`'s height on this page when a wrap that meets the table over its height
    /// starts below `self.y`: a floating table's wrap, or, where `whole`, any wrap. Returns zero
    /// otherwise, so that the other inline tables do no extra work.
    fn measure_table_for_wraps(&mut self, shape: &mut Shape, whole: bool) -> Length {
        let y = self.y;
        let square_below = |sq: &super::floating::Square| sq.top > y && sq.meets_over_height(whole);
        let band_below = whole && self.bands.iter().any(|band| band.top > y);
        if !(band_below || self.squares.iter().any(square_below)) {
            return Length::ZERO;
        }
        let mark = self.mark();
        self.rows(shape, (Paging::Whole, None));
        let height = (self.y - y).max(Length::ZERO);
        self.rewind(&mark);
        // The part of the table on this page ends at the bottom of the page's body.
        height.min(self.page_bottom() - y)
    }

    /// Measures the combined height of rows `from_index..` of `shape`, stopping once `height`
    /// reaches `need`, for testing whether a continuation inline table clears a wrap starting
    /// below the current vertical position.
    fn measure_remaining_rows(
        &mut self,
        shape: &mut Shape,
        from_index: usize,
        need: Length,
    ) -> Length {
        let count = shape.grid.table.rows.len();
        if from_index >= count || need <= Length::ZERO {
            return Length::ZERO;
        }
        let mark = self.mark();
        let trial = self.output.start_trial();
        let mut merges = merges::Merges::default();
        let mut height = Length::ZERO;
        for row in from_index..count {
            let h = self.row_at(shape, row, self.y + height, &mut merges, false);
            height += h;
            if height >= need {
                break;
            }
        }
        self.output.end_trial(trial, false);
        self.rewind(&mark);
        height
    }

    /// Computes the remaining height of a continuation inline table starting from `from_index`
    /// (with `already` height from a split row's continuation part) when at least one wrap on
    /// the current page that meets the table over its height starts below `self.y`: a
    /// floating table's wrap, or any wrap where the whole table moves for such wraps
    /// ([`WrapsInsideTable::Table`]). Returns zero otherwise.
    fn continuation_floating_height(
        &mut self,
        shape: &mut Shape,
        from_index: usize,
        already: Length,
    ) -> Length {
        let (y, whole) = (self.y, self.wraps_inside(shape) == WrapsInsideTable::Table);
        let squares = self.squares.iter().filter(|sq| sq.meets_over_height(whole));
        let bands = self.bands.iter().filter(|_| whole).map(|band| band.top);
        let tops = squares.map(|sq| sq.top).chain(bands);
        let Some(max_top) = tops.filter(|&top| top > y).max() else {
            return Length::ZERO;
        };
        let need = (max_top - self.y + Length::from_units(1)).saturating_sub(already);
        already + self.measure_remaining_rows(shape, from_index, need)
    }

    /// The lowest top at which row `index` of `shape`'s table still starts on the page, for the
    /// wraps that start inside the table's height: where its minimum height and the line below
    /// it fit above the body's end. A row that cannot split or is kept with the next row asks
    /// no more: below the wraps it then goes on to the next page where its whole height does
    /// not fit, as at any page's end.
    fn row_limit(&self, shape: &Shape, index: usize) -> Length {
        self.body_end() - Self::minimum(shape, index) - shape.bottom_border(index)
    }

    /// Realigns `shape` to the new column/page and clears any floating wraps (such as header
    /// drawings or page-anchored floating tables) overlapping the continuation table at the top
    /// of the page, or inside its `table_height` where the whole table moves for such wraps
    /// ([`WrapsInsideTable::Table`]). Before mode 15, a narrow continuation table may shift
    /// beside a `wrapSquare` drawing; in mode 15+, a continuation table keeps its horizontal
    /// place and moves below overlapping wraps.
    fn realign_and_clear_continuation(
        &mut self,
        shape: &mut Shape,
        (index, table_height): (usize, Length),
    ) -> Length {
        let (col_left, col_width) = self.page_column();
        let mut dx = self.realign_table_to(shape, col_left, col_width, true);
        if self.page.is_some()
            || shape.grid.table.props.placement.is_some()
            || (self.bands.is_empty() && self.squares.is_empty())
        {
            return dx;
        }
        let Some((&grid_start, &grid_end)) = shape.grid.lines.first().zip(shape.grid.lines.last())
        else {
            return dx;
        };
        let start_y = self.y;
        let whole_height = self.wraps_inside(shape) == WrapsInsideTable::Table;
        let inside_limit =
            (whole_height && table_height > Length::ZERO).then(|| self.row_limit(shape, index));
        let resolved = resolve_table_wraps(
            TableWrapQuery {
                start_y,
                body_end: self.page_has_no_line().then(|| self.body_end()),
                col: (col_left, col_left + col_width),
                table_span: (grid_start, grid_end),
                table_height,
                allow_side_shift: !self.uses_modern_floating_layout(),
                whole_height,
                inside_limit,
            },
            &self.bands,
            &self.squares,
        );
        if resolved.y != start_y {
            self.move_to(resolved.y);
        }
        if whole_height {
            self.hold_rows(resolved.held);
        }
        if let Some((gl, gw)) = resolved.narrowed {
            dx += self.realign_table_to(shape, gl, gw, false);
        }
        dx
    }

    /// Computes wrap-cleared top positions per `PageKind` slot (`[First, Even, Default]`) for a
    /// table splitting onto subsequent pages of the current section, or `None` when no future
    /// page kind's header/footer wraps push the table below `page_top`.
    fn continuation_page_tops(&mut self, shape: &Shape) -> Option<[Length; 3]> {
        if self.page.is_some() || shape.grid.table.props.placement.is_some() {
            return None;
        }
        let (&grid_start, &grid_end) = shape.grid.lines.first().zip(shape.grid.lines.last())?;
        let body_col = (
            self.section.left,
            self.section.width - self.section.left - self.section.right,
        );
        let (col_left, col_width) = self.columns.first().copied().unwrap_or(body_col);
        let offset = grid_start - col_left;
        let span = (
            col_left + offset,
            col_left + offset + (grid_end - grid_start),
        );
        let allow_side_shift = !self.uses_modern_floating_layout();
        let mut tops = [self.page_top(0), self.page_top(1), self.page_top(2)];
        let mut any = false;
        let base_page = self.output.pages.len();
        let mut seen = [false; 3];
        for delta in 1..=2 {
            let page = base_page + delta;
            let slot = self.page_kind_slot(page);
            if seen.get(slot).copied().unwrap_or(true) {
                continue;
            }
            if let Some(flag) = seen.get_mut(slot) {
                *flag = true;
            }
            let start_y = self.page_top(page);
            let cleared = self.cleared_continuation_top(
                page,
                start_y,
                (col_left, col_left + col_width),
                span,
                (Length::ZERO, allow_side_shift),
            );
            if let Some(entry) = tops.get_mut(slot) {
                *entry = cleared;
            }
            any |= cleared > start_y;
        }
        any.then_some(tops)
    }

    /// Returns the wrap-cleared top of a continuation table on `page` starting from `start_y`.
    fn cleared_continuation_top(
        &mut self,
        page: usize,
        start_y: Length,
        col: (Length, Length),
        table_span: (Length, Length),
        (table_height, allow_side_shift): (Length, bool),
    ) -> Length {
        let (bands, squares) = self.wraps_for_page(page);
        if bands.is_empty() && squares.is_empty() {
            return start_y;
        }
        let resolved = resolve_table_wraps(
            TableWrapQuery {
                start_y,
                body_end: Some(self.body_bottom_of(page)),
                col,
                table_span,
                table_height,
                allow_side_shift,
                whole_height: false,
                inside_limit: None,
            },
            &bands,
            &squares,
        );
        resolved.y.max(start_y)
    }

    /// Checks whether a split row's continuation part on `next_page` (height `part_height`,
    /// followed by rows `index + 1..`) collides with an earlier-pass floating-table wrap starting
    /// below `start_y`. Returns `Some((cleared_y, cont_height))` when a floating-table wrap is
    /// present below `start_y` on `next_page`.
    fn split_floating_continuation_top(
        &mut self,
        shape: &mut Shape,
        index: usize,
        next_page: usize,
        start_y: Length,
        part_height: Length,
    ) -> Option<(Length, Length)> {
        if self.page.is_some() || shape.grid.table.props.placement.is_some() {
            return None;
        }
        let max_top = self
            .context
            .earlier
            .wraps
            .squares
            .iter()
            .filter(|(p, sq)| {
                *p == next_page && matches!(sq.kind, SquareKind::Table(_)) && sq.top > start_y
            })
            .map(|(_, sq)| sq.top)
            .max()?;
        let (&grid_start, &grid_end) = shape.grid.lines.first().zip(shape.grid.lines.last())?;
        let need = (max_top - start_y + Length::from_units(1)).saturating_sub(part_height);
        let cont_height = part_height + self.measure_remaining_rows(shape, index + 1, need);
        let body_col = (
            self.section.left,
            self.section.width - self.section.left - self.section.right,
        );
        let (col_left, col_width) = self.columns.first().copied().unwrap_or(body_col);
        let cleared = self.cleared_continuation_top(
            next_page,
            start_y,
            (col_left, col_left + col_width),
            (grid_start, grid_end),
            (cont_height, !self.uses_modern_floating_layout()),
        );
        Some((cleared, cont_height))
    }

    /// The table without its hidden rows that show nothing, or `None` when it has none: rows
    /// that hide their row-end mark (`w:trPr/w:hidden`) and whose cells hold only paragraphs
    /// that show nothing, each with its mark hidden and every run empty or hidden. The rows
    /// around such a row meet as if it were not there, as in Word's pages.
    /// The rows of `table` that Word's pages show, or `None` where the table is not there. A
    /// row that hides its row-end mark and whose cells show nothing takes no room and draws no
    /// line in Word's pages, and a table of such rows only is not there at all; nor is a table
    /// whose rows all go at the top of a page where the target's decision says so
    /// ([`Self::deleted_table_absent`]). A table that is not there still keeps its number in its
    /// story, which the line records of later tables use.
    fn shown_table<'t>(&mut self, table: &'t Table) -> Option<Cow<'t, Table>> {
        let shown = match self.without_hidden_rows(table) {
            Some(rest) if rest.rows.is_empty() => None,
            Some(rest) => Some(Cow::Owned(rest)),
            None if self.deleted_table_absent(table) => None,
            None => Some(Cow::Borrowed(table)),
        };
        if shown.is_none() {
            self.output.tables += 1;
        }
        shown
    }

    /// Whether `table`, a table in the flow of the body whose rows all go, at the top of a page,
    /// is not there for the paragraph after it, as the target's decision for such a table says.
    /// It then leaves that paragraph no space before where the decision says so, as a page
    /// break does.
    fn deleted_table_absent(&mut self, table: &Table) -> bool {
        let in_flow = table.props.placement.is_none() && self.column.cell.is_none();
        if !table.rows.is_empty() || !in_flow || self.y > self.page_top(self.output.pages.len()) {
            return false;
        }
        match decisions::deleted_table_at_top(&self.context.quirks, self.settings.mode_rules) {
            DeletedTableAtTop::Table => false,
            DeletedTableAtTop::Absent => true,
            DeletedTableAtTop::TakesSpace => {
                self.after_break = true;
                true
            }
        }
    }

    fn without_hidden_rows(&mut self, table: &Table) -> Option<Table> {
        if !table.rows.iter().any(|row| row.hidden) {
            return None;
        }
        // This look at the paragraphs keeps the list counters as they were.
        let numbering = self.numbering.clone();
        let shown: Vec<bool> = table
            .rows
            .iter()
            .map(|row| !(row.hidden && self.row_shows_nothing(row)))
            .collect();
        self.numbering = numbering;
        if shown.iter().all(|shown| *shown) {
            return None;
        }
        let mut rest = table.clone();
        rest.rows = table
            .rows
            .iter()
            .zip(&shown)
            .filter(|(_, shown)| **shown)
            .map(|(row, _)| row.clone())
            .collect();
        Some(rest)
    }

    /// Whether every cell of `row` holds only paragraphs that show nothing. A cell that holds
    /// a nested table shows something.
    fn row_shows_nothing(&mut self, row: &Row) -> bool {
        row.cells.iter().all(|cell| {
            cell.blocks.iter().all(|block| match block {
                Block::Paragraph(paragraph) => {
                    let resolved = self.resolve(paragraph);
                    self.shows_nothing(paragraph, &resolved)
                }
                Block::Table(_) => false,
            })
        })
    }

    /// Lays out the rows of a table from the current position down, breaking across pages as
    /// `paging` says. `around` holds the blocks around a table in the flow of the body, whose
    /// rows can be kept with the next row.
    fn rows(&mut self, shape: &mut Shape, (paging, around): (Paging, Option<Around<'_>>)) {
        self.rows_with_overflow_offset(shape, (paging, around), Length::ZERO, None);
    }

    /// Lays out the rows of a table like [`Self::rows`], preserving `whole_overflow_offset` below
    /// `column_top` when row 0 moves whole onto the next column or page, moving the end of the
    /// rows' room where the table starts as `start` says, and returning the shifted starting
    /// `(page, column)` and top if row 0 moved whole.
    fn rows_with_overflow_offset(
        &mut self,
        shape: &mut Shape,
        (paging, around): (Paging, Option<Around<'_>>),
        whole_overflow_offset: Length,
        start: Option<StartPart>,
    ) -> RowsOutcome {
        let area = (self.output.pages.len(), self.column_index);
        let mut merges = Merges {
            paginate: paging != Paging::Whole,
            whole_overflow_offset,
            start_shift: start.map(|start| (area, start.shift)),
            first_part: start.map_or(FirstPart::GoesOn, |start| start.first_part),
            ..Merges::default()
        };
        self.laid_rows(shape, around, &mut merges);
        RowsOutcome {
            moved_whole: merges.moved_whole,
            start_part_bottom: merges.start_part_bottom,
        }
    }

    /// The part of `shape`'s table that the column or page holds where its rows start at `top`
    /// and break at the column's end as the rows of a table in the flow do, with the first row
    /// kept there where `first_part` says so. A trial, which leaves the layout as it found it
    /// and starts no column or page.
    fn flow_part(&mut self, shape: &mut Shape, top: Length, first_part: FirstPart) -> FlowPart {
        let mark = self.mark();
        let trial = self.output.start_trial();
        self.move_to(top);
        let mut merges = Merges {
            paginate: true,
            first_part,
            ..Merges::default()
        };
        self.laid_rows(shape, None, &mut merges);
        let (bottom, breaks) = match merges.first_part {
            FirstPart::EndsAt(bottom) => (bottom, true),
            _ => (self.y, false),
        };
        self.output.end_trial(trial, false);
        self.rewind(&mark);
        FlowPart {
            height: bottom - top,
            breaks,
            empty: breaks && bottom - top <= shape.foot_border(0),
        }
    }

    /// Lays out the rows of `shape`'s table from the current place with `merges`, which says
    /// how they break, and the line below the last of them. Rows that stop at the end of their
    /// first column or page (`FirstPart::Measured`) leave the rest of the table out.
    fn laid_rows(&mut self, shape: &mut Shape, around: Option<Around<'_>>, merges: &mut Merges) {
        let paginate = merges.paginate;
        self.warn_of_table_features(&shape.grid);
        // The table takes the next number of its story, which the line records of its cells
        // keep.
        self.output.tables += 1;
        let outer = std::mem::replace(&mut self.table_number, self.output.tables);
        self.output.table_columns.push(super::TableColumns {
            table: self.output.tables,
            widths: shape.grid.column_widths_drawn(),
        });
        let cells = self.table_cells(shape);
        self.output.table_cells.push(cells);
        // A table in a cell of a row that splits breaks between the parts of the cell as a
        // table of the body breaks between pages.
        if !paginate && let Some(mut holder) = self.take_holder() {
            for index in 0..shape.grid.table.rows.len() {
                self.carried_row(shape, index, merges, &mut holder);
            }
            self.advance_space(shape.bottom_border(shape.grid.table.rows.len().saturating_sub(1)));
            self.give_holder_back(holder);
            self.table_number = outer;
            return;
        }
        self.rows_from(shape, around, merges, 0);
        // The rows stopped at the start of a page, from which the layout goes on with them.
        if self.row_starts.stopped() {
            return;
        }
        self.end_rows(shape, merges, outer);
    }

    /// The cells of the rows of `shape`'s table, the table of the number that the layout just
    /// gave it, in the cell that the layout is in.
    fn table_cells(&self, shape: &Shape) -> super::TableCells {
        let look = shape.grid.props.shown_look();
        let rows = &shape.grid.table.rows;
        super::TableCells {
            table: self.output.tables,
            holder: self.cell_place,
            first_row: look.has(Look::FIRST_ROW),
            first_column: look.has(Look::FIRST_COLUMN),
            header_rows: rows.iter().take_while(|row| row.header).count(),
            rows: (0..rows.len())
                .map(|row| shape.slots(row).iter().map(|slot| slot.first + 1).collect())
                .collect(),
        }
    }

    /// Lays out the rows of `shape`'s table from row `first` on, as [`Self::laid_rows`] does,
    /// until they end, stop at the end of their first column or page, or stop at the start of
    /// a page for a row checkpoint.
    fn rows_from(
        &mut self,
        shape: &mut Shape,
        around: Option<Around<'_>>,
        merges: &mut Merges,
        first: usize,
    ) {
        let paginate = merges.paginate;
        for index in first..shape.grid.table.rows.len() {
            // A row whose first paragraph has a page break before it starts a new page.
            self.break_page_before_row(shape, index, merges);
            if self.row_starts.stopped() {
                return;
            }
            // A chain of kept rows that does not fit starts the next page.
            if let Some(around) = around
                && self.chain_moves(shape, index, around)
            {
                merges.cut_turned();
                self.row_to_next_page(shape, (index, self.y), merges, RowVia::Chain);
                if self.row_starts.stopped() {
                    return;
                }
            }
            if merges.first_part.stopped() {
                break;
            }
            self.row(shape, index, paginate, merges);
            if self.row_starts.stopped() {
                return;
            }
        }
    }

    /// Ends the rows of `shape`'s table: the line below the last of them, and the number of
    /// the table that holds it, `outer`, back. Where the table ends on the page or column on
    /// which its header rows gave way to a row with `w:cantSplit` or to its last part, the
    /// content after it keeps their room below the table.
    fn end_rows(&mut self, shape: &Shape, merges: &Merges, outer: usize) {
        self.advance_space(shape.bottom_border(shape.grid.table.rows.len().saturating_sub(1)));
        let area = (self.output.pages.len(), self.column_index);
        if let Some((_, height)) = merges.headers_left_out.filter(|&(at, _)| at == area) {
            self.advance_space(height);
        }
        self.table_number = outer;
    }

    /// The left edge and the width of the page's column that the layout fills, or of the
    /// section's text column where the page has no columns.
    fn page_column(&self) -> (Length, Length) {
        let body = (
            self.section.left,
            self.section.width - self.section.left - self.section.right,
        );
        self.columns.get(self.column_index).copied().unwrap_or(body)
    }

    /// Realigns an inline body table's shape to `[left, left + width]`, optionally updating
    /// `self.column.origin`, and returns the horizontal shift of the table's left edge.
    fn realign_table_to(
        &mut self,
        shape: &mut Shape,
        left: Length,
        width: Length,
        update_origin: bool,
    ) -> Length {
        let column = Column {
            left,
            origin: left,
            width,
            cell: None,
            cell_box: None,
            cell_fill_edges: None,
            ..self.column.clone()
        };
        let context = self.shape_context();
        let dx = shape.realign_to(&column, &context);
        if update_origin && shape.follows_column() {
            self.column.origin = left;
        }
        dx
    }

    /// Moves items down, such as the content of a merged cell for its vertical alignment.
    pub(super) fn shift(&mut self, range: Range<usize>, dy: Length) {
        // Only the records of cell lines move with a table's items.
        let page = self.output.pages.len();
        for line in &mut self.output.placed {
            if line.area == super::LineArea::TableCell
                && line.page == page
                && matches!(line.item, super::FirstItem::At(item) if range.contains(&item))
            {
                line.move_down(dy);
            }
        }
        self.items.move_down(range, dy);
    }
}

/// Moves `items` by `(dx, dy)`: every place of each item, in a group too.
pub(super) fn move_items_by(items: &mut [Item], dx: Length, dy: Length) {
    if dx == Length::ZERO && dy == Length::ZERO {
        return;
    }
    for item in items {
        item.map_places(
            |p| Point {
                x: p.x + dx,
                y: p.y + dy,
            },
            |v| v,
        );
    }
}

/// Moves `items` down by `dy`: every place of each item, in a group too.
pub(super) fn move_items(items: &mut [Item], dy: Length) {
    move_items_by(items, Length::ZERO, dy);
}

/// How far the content of a cell moves down for its vertical alignment, given the free space
/// below it.
fn align(align: Option<VerticalAlign>, free: Length) -> Length {
    match align {
        Some(VerticalAlign::Center) => free.max(Length::ZERO).div_toward_zero(2),
        Some(VerticalAlign::Bottom) => free.max(Length::ZERO),
        Some(VerticalAlign::Top) | None => Length::ZERO,
    }
}

/// The height of a row from the width of its top border, the height of each cell's content
/// with its top and bottom margins, and the row height rule. A minimum height leaves out the
/// top border and the cell margins ([`least_row_height`]). An exact height takes in the top
/// border, and the largest top or bottom cell margin, as the target's `quirks` say, comes on
/// top of it.
fn row_height(
    border: Length,
    cells: &[(Length, Sides<Length>)],
    rule: Option<(Length, HeightRule)>,
    quirks: &Quirks,
) -> Length {
    match rule {
        Some((height, HeightRule::Exact)) => height + exact_row_margin(cells, quirks),
        Some((height, HeightRule::AtLeast)) => least_row_height(border, cells, height),
        Some((_, HeightRule::Auto)) | None => {
            border + cells.iter().map(|c| c.0).max().unwrap_or(Length::ZERO)
        }
    }
}

/// The cell margin that a row of an exact height adds to it: the largest top or bottom margin of
/// its cells, as the target's `quirks` say ([`decisions::exact_row_margin`]).
fn exact_row_margin(cells: &[(Length, Sides<Length>)], quirks: &Quirks) -> Length {
    cells
        .iter()
        .map(|c| decisions::exact_row_margin(quirks, (c.1.top, c.1.bottom)))
        .max()
        .unwrap_or(Length::ZERO)
}

/// The height of a row of the minimum height `height`: its top border, and the larger of the
/// tallest cell's content with its margins and `height` with the largest pair of top and
/// bottom margins.
fn least_row_height(border: Length, cells: &[(Length, Sides<Length>)], height: Length) -> Length {
    let content = cells.iter().map(|c| c.0).max().unwrap_or(Length::ZERO);
    border + content.max(height + largest_margins(cells))
}

/// The largest pair of a top and a bottom margin of the cells `cells`.
fn largest_margins(cells: &[(Length, Sides<Length>)]) -> Length {
    cells
        .iter()
        .map(|c| c.1.top + c.1.bottom)
        .max()
        .unwrap_or(Length::ZERO)
}

/// The part of the height of a row that its height `rule` leaves out ([`row_height`]): for an
/// exact height, the cell margin that comes on top of it; for a minimum height or none, the
/// row's top border `border` and the largest pair of top and bottom cell margins, which come
/// on top of a minimum height.
fn outside_rule(
    border: Length,
    cells: &[(Length, Sides<Length>)],
    rule: Option<(Length, HeightRule)>,
    quirks: &Quirks,
) -> Length {
    match rule {
        Some((_, HeightRule::Exact)) => exact_row_margin(cells, quirks),
        Some((_, HeightRule::AtLeast | HeightRule::Auto)) | None => border + largest_margins(cells),
    }
}

/// The clear horizontal bands within `[col_left, col_right]` left uncovered by `intruding` wrap
/// squares (each with its `(left, right)` span at the table's `y`), honoring each square's
/// [`crate::floating::WrapSides`].
/// Inputs for resolving an inline table's wrap clearance against floating bands and squares.
#[derive(Clone, Copy)]
struct TableWrapQuery {
    start_y: Length,
    body_end: Option<Length>,
    col: (Length, Length),
    table_span: (Length, Length),
    table_height: Length,
    allow_side_shift: bool,
    /// Whether a square or top and bottom wrap but a tight or through one meets the table where
    /// it overlaps any part of its height, rather than only where it reaches the table's top.
    whole_height: bool,
    /// The lowest top at which the table's first row still fits above the body's end, for
    /// wraps that start below the table's top: such wraps leave the table where it lies when
    /// the place below them is lower, and the rows that they meet move one by one.
    inside_limit: Option<Length>,
}

impl TableWrapQuery {
    /// Where the table stays, rather than move down to `below` from `y` for the wraps whose
    /// highest top is `top`: on an empty page whose body ends at or above `below` (`body_end`),
    /// at `start_y`, or at `y` where those wraps start below `y` (`inside`), below the wraps that
    /// moved it there; and at `y` where those wraps start below `y` and its first row does not
    /// fit at `below` (`inside_limit`). Where such wraps start below `y`, the place says that
    /// they held the table, and that its room on the page ends at `top`.
    fn stays(
        &self,
        y: Length,
        (top, below): (Length, Length),
        inside: bool,
    ) -> Option<ClearedTablePlace> {
        let held = inside.then_some(top);
        if self.body_end.is_some_and(|end| below >= end) {
            let at = if inside { y } else { self.start_y };
            return Some(ClearedTablePlace {
                held,
                ..ClearedTablePlace::at(at)
            });
        }
        let room = self.inside_limit.is_some_and(|limit| below > limit);
        held.filter(|_| room).map(|_| ClearedTablePlace {
            y,
            narrowed: None,
            held,
        })
    }
}

/// Resolved vertical top and optional narrowed column `(left, width)` for an inline table.
struct ClearedTablePlace {
    y: Length,
    narrowed: Option<(Length, Length)>,
    /// Where a wrap that starts below the table's top held the table at `y`, because its first
    /// row does not fit below the wrap: the top of that wrap, where the table's room on the
    /// page then ends.
    held: Option<Length>,
}

impl ClearedTablePlace {
    /// The place at `y` in the table's own column, where no wrap held the table.
    const fn at(y: Length) -> Self {
        Self {
            y,
            narrowed: None,
            held: None,
        }
    }
}

/// How an inline table fits into the horizontal gaps left by intruding square wraps.
enum GapFit {
    /// No clear horizontal gap accommodates the table; it must move below a wrap.
    Blocked,
    /// A clear gap already contains the table at its unshifted horizontal position.
    FitsUnshifted,
    /// A clear gap `(left, width)` fits the table when shifted beside the wrap.
    ShiftTo(Length, Length),
}

/// Resolves vertical and optional horizontal wrap clearance for an inline table against `bands`
/// and `squares`. When `query.body_end` is `Some(end)` (empty page outside a cell) and clearing a
/// wrap would push `y >= end`, bails out at `query.start_y` without narrowing.
fn resolve_table_wraps(
    query: TableWrapQuery,
    bands: &[super::Band],
    squares: &[super::floating::Square],
) -> ClearedTablePlace {
    let (col_left, col_right) = query.col;
    let (grid_start, grid_end) = query.table_span;
    let table_width = grid_end - grid_start;
    let mut y = query.start_y;
    let limit = bands.len() + squares.len() + 1;
    for _ in 0..limit {
        let reach = if query.whole_height {
            query.table_height
        } else {
            Length::ZERO
        };
        let band = intruding_band_below(bands, (y, reach), col_left, col_right);
        let intruding = intruding_squares(
            squares,
            (y, query.table_height, query.whole_height),
            col_left,
            col_right,
        );
        let boxes_top = intruding.iter().map(|&(sq, _, _)| sq.top).min();
        let fit = (!intruding.is_empty()).then(|| {
            let gaps = clear_horizontal_gaps(col_left, col_right, &intruding);
            matching_table_gap(
                &gaps,
                (grid_start, grid_end),
                table_width,
                query.allow_side_shift,
            )
        });
        // The wraps that the table meets count from the top down: a band that starts below the
        // table's top waits for the boxes above it that leave the table no gap.
        let boxes_first = matches!(fit, Some(GapFit::Blocked))
            && band.is_some_and(|(top, _, inside)| inside && boxes_top.is_some_and(|b| b < top));
        if let Some((top, below, inside)) = band.filter(|_| !boxes_first) {
            if let Some(place) = query.stays(y, (top, below), inside) {
                return place;
            }
            y = below;
            continue;
        }
        let Some(fit) = fit else {
            return ClearedTablePlace::at(y);
        };
        match fit {
            GapFit::FitsUnshifted => return ClearedTablePlace::at(y),
            GapFit::ShiftTo(gl, gw) => {
                return ClearedTablePlace {
                    narrowed: Some((gl, gw)),
                    ..ClearedTablePlace::at(y)
                };
            }
            GapFit::Blocked => {}
        }
        let Some(below) = intruding
            .iter()
            .map(|&(sq, _, _)| sq.bottom)
            .filter(|&b| b > y)
            .min()
        else {
            return ClearedTablePlace::at(y);
        };
        let inside = intruding.iter().all(|&(sq, _, _)| sq.top > y);
        let top = boxes_top.unwrap_or(y);
        if let Some(place) = query.stays(y, (top, below), inside) {
            return place;
        }
        y = below;
    }
    ClearedTablePlace::at(y)
}

/// The highest top and the lowest bottom of the bands covering `y`, or meeting the height
/// `reach` below it where that is not zero, that intrude horizontally into
/// `[col_left, col_right]`, and whether every such band starts below `y`.
fn intruding_band_below(
    bands: &[super::Band],
    (y, reach): (Length, Length),
    col_left: Length,
    col_right: Length,
) -> Option<(Length, Length, bool)> {
    let end = y + reach.max(Length::from_units(1));
    let meeting = || {
        bands
            .iter()
            .filter(|b| b.top < end && y < b.bottom)
            .filter(|b| b.right > col_left && b.left < col_right)
    };
    let below = meeting().map(|b| b.bottom).max()?;
    let top = meeting().map(|b| b.top).min()?;
    Some((top, below, meeting().all(|b| b.top > y)))
}

/// Squares overlapping `y` (or `[y, y + table_height)` for floating tables, and for every square
/// where `whole_height`) that intrude into `[col_left, col_right]`.
fn intruding_squares(
    squares: &[super::floating::Square],
    (y, table_height, whole_height): (Length, Length, bool),
    col_left: Length,
    col_right: Length,
) -> Vec<(&super::floating::Square, Length, Length)> {
    let reach = if whole_height {
        table_height
    } else {
        Length::ZERO
    };
    let band = (y, y + reach.max(Length::from_units(1)));
    squares
        .iter()
        .filter(|sq| {
            let over_height = sq.meets_over_height(whole_height);
            let top_hit = if over_height && table_height > Length::ZERO {
                sq.top < y + table_height
            } else {
                sq.top <= y
            };
            top_hit && y < sq.bottom
        })
        .filter_map(|sq| {
            let (left, right) = sq.across(band)?;
            (right > col_left && left < col_right).then_some((sq, left, right))
        })
        .collect()
}

/// Picks a clear horizontal gap for the table: when `allow_side_shift`, any gap at least
/// `table_width` wide returns [`GapFit::ShiftTo`]; otherwise only a gap that already contains
/// `[grid_start, grid_end]` fits ([`GapFit::FitsUnshifted`]).
fn matching_table_gap(
    gaps: &[(Length, Length)],
    (grid_start, grid_end): (Length, Length),
    table_width: Length,
    allow_side_shift: bool,
) -> GapFit {
    if allow_side_shift {
        gaps.iter()
            .copied()
            .find(|&(a, b)| b - a >= table_width)
            .map_or(GapFit::Blocked, |(gl, gr)| GapFit::ShiftTo(gl, gr - gl))
    } else if gaps.iter().any(|&(a, b)| a <= grid_start && b >= grid_end) {
        GapFit::FitsUnshifted
    } else {
        GapFit::Blocked
    }
}

fn clear_horizontal_gaps(
    col_left: Length,
    col_right: Length,
    intruding: &[(&super::floating::Square, Length, Length)],
) -> Vec<(Length, Length)> {
    let mut gaps = vec![(col_left, col_right)];
    for &(sq, left, right) in intruding {
        let (fl, fr) = forbidden_span(col_left, col_right, sq.sides, left, right);
        gaps = subtract_span(&gaps, fl, fr);
    }
    gaps
}

/// The horizontal interval within `[col_left, col_right]` blocked by a wrap spanning `[left, right]`.
fn forbidden_span(
    col_left: Length,
    col_right: Length,
    sides: Option<crate::floating::WrapSides>,
    left: Length,
    right: Length,
) -> (Length, Length) {
    match sides {
        Some(crate::floating::WrapSides::Left) => (left, col_right),
        Some(crate::floating::WrapSides::Right) => (col_left, right),
        Some(crate::floating::WrapSides::Largest) => {
            if left - col_left >= col_right - right {
                (left, col_right)
            } else {
                (col_left, right)
            }
        }
        Some(crate::floating::WrapSides::Both) | None => (left, right),
    }
}

/// Removes `[fl, fr]` from each interval in `gaps`, keeping non-empty remainders in order.
fn subtract_span(gaps: &[(Length, Length)], fl: Length, fr: Length) -> Vec<(Length, Length)> {
    let mut next = Vec::with_capacity(gaps.len() + 1);
    for &(a, b) in gaps {
        if fr <= a || fl >= b {
            next.push((a, b));
        } else {
            if a < fl {
                next.push((a, fl));
            }
            if fr < b {
                next.push((fr, b));
            }
        }
    }
    next
}

#[cfg(test)]
mod tests;
