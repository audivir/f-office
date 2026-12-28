//! The titles beside the axes of a drawn chart and the unit labels of its value axes: the room
//! that each takes from the plot area, where its lines break, and its place. A title reads as
//! the title of its side usually does, or in another turn ([`AxisTitleTurn`]).

use f_office_paint::Item;
use f_office_units::scale::THOUSANDTHS;
use f_office_units::{Edges, Length};

use crate::chart::{
    AxisTitle, AxisTitleTurn, Columns, LayoutCorner, LegendPlace, PlotPlace, TitleAlong,
    TitleParagraph, ValueCrossing,
};
use crate::layout::Layout;
use crate::params::{
    CHART_AXIS_TITLE_ACROSS_SHARE, CHART_AXIS_TITLE_GAP, CHART_CATEGORY_TITLE_BOTTOM,
    CHART_LINES_LABEL_START, CHART_TITLE_CORNER_LEFT, CHART_TITLE_CORNER_TOP,
    CHART_TITLE_LINE_INSET, CHART_TITLE_LINE_SHARE, CHART_TITLE_START_SHARE, CHART_UNIT_LABEL_END,
    CHART_VALUE_TITLE_LEFT,
};
use crate::props::RunProps;

use super::categories::{DOWNWARD, UPWARD};
use super::downward::DownwardLetters;
use super::labels::ChartText;
use super::title::{ShapedTitleRun, StyledTitleLine, TitleLook, title_props};
use super::wrap::{WordBreaks, wrap_word_spans};
use super::{RightLabels, ValueAxis, layout_corner};

/// By how much the inset of a title's box along its lines passes that across them.
const INSET_ALONG: Length =
    Length::from_units(CHART_TITLE_CORNER_LEFT.units() - CHART_TITLE_CORNER_TOP.units());

/// The side of the plot area beside which a title stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TitleSide {
    /// At the left.
    Left,
    /// At the right.
    Right,
    /// Below.
    Below,
    /// Above.
    Above,
}

impl TitleSide {
    /// The turn of a title of this side that writes none.
    const fn usual_turn(self) -> AxisTitleTurn {
        match self {
            Self::Left | Self::Right => AxisTitleTurn::Upward,
            Self::Below | Self::Above => AxisTitleTurn::Level,
        }
    }

    /// Whether the side is a level one, below or above the plot area.
    const fn is_level(self) -> bool {
        matches!(self, Self::Below | Self::Above)
    }
}

/// A title beside an axis with its lines broken for its side.
struct SideTitle {
    /// Its lines, in reading order.
    lines: Vec<StyledTitleLine>,
    /// How it reads.
    turn: AxisTitleTurn,
    /// Whether its lines run across its side, away from the plot area, not along it.
    crosses: bool,
    /// The width of its widest line.
    widest: Length,
    /// The sum of its lines' heights.
    block: Length,
    /// What it takes across its side.
    reach: Length,
}

/// Where the lines of a title stand.
#[derive(Clone, Copy)]
struct TitleLines {
    /// Twice the middle of each line along its reading direction.
    middle_twice: Length,
    /// The left edge, or the top for level lines, of the box of all lines.
    from: Length,
}

impl SideTitle {
    /// The lengths that the title takes along its side ([`Self::length_along_side`]) and across it.
    fn size(&self) -> (Length, Length) {
        (self.length_along_side(), self.reach)
    }

    /// What the title takes along its side, less twice the inset of a title whose lines run
    /// along it.
    fn length_along_side(&self) -> Length {
        if self.crosses {
            self.block - INSET_ALONG - INSET_ALONG
        } else {
            self.widest
        }
    }

    /// The places of the title's lines when its box starts at `start` across its side: along the
    /// side at the corner `corner` of its box, or without one at the place `along` of the plot
    /// area's side `side`. A box centered on the side does not start before it, so a longer title
    /// passes the side's end only.
    fn lines_at(
        &self,
        start: Length,
        corner: Option<Length>,
        (side, along): ((Length, Length), TitleAlong),
    ) -> TitleLines {
        let inset = if self.crosses {
            CHART_TITLE_CORNER_TOP
        } else {
            CHART_TITLE_CORNER_LEFT
        };
        let length = if self.crosses {
            self.block
        } else {
            self.widest
        };
        let first = match (corner, along) {
            (Some(corner), _) => corner + inset,
            (None, TitleAlong::BelowTop) => side.0 + CHART_UNIT_LABEL_END,
            (None, TitleAlong::Middle) => (side.0 + side.1 - length)
                .div_toward_zero(2)
                .max(side.0 + inset),
        };
        if self.crosses {
            return TitleLines {
                middle_twice: start + start + self.widest + INSET_ALONG + INSET_ALONG,
                from: first,
            };
        }
        TitleLines {
            middle_twice: first + first + length,
            from: start,
        }
    }
}

/// Whether the title of the primary value axis of `chart` stands at the right of the plot area,
/// where the axis' line does: in a flat chart of categories whose value axis crosses at the
/// maximum, or whose categories are reversed. A scatter or bubble chart takes its y axis' title to
/// the right by [`super::y_turns_away`].
fn value_title_at_right(chart: &Columns) -> bool {
    !chart.group.is_horizontal_bars()
        && !chart.group.is_3d()
        && !chart.group.is_xy_values()
        && super::primary_value_at_right(chart) != (chart.value_crossing == ValueCrossing::Max)
}

/// Whether the labels of the primary value axis of `chart` stand beside its title at the right,
/// `at_right`, or at the left: not when `c:tickLblPos` puts them at the other side, when they stand
/// inside the plot area, or when there are none.
fn labels_beside_value_title(chart: &Columns, at_right: bool) -> bool {
    let side = if at_right {
        super::ValueLabelSide::RightEdge
    } else {
        super::ValueLabelSide::LeftEdge
    };
    !chart.axis_forms.value_labels.absent() && super::vertical_value_label_side(chart) == side
}

/// Whether the title of the axis across the bottom of `chart` stands above the plot area, where
/// that axis turns its labels and ticks away from it: in a flat chart of vertical values.
pub(super) fn category_title_above(chart: &Columns, axis: &ValueAxis) -> bool {
    !chart.group.is_horizontal_bars()
        && !chart.group.is_3d()
        && super::turns_away_at_end(chart, axis)
}

impl Layout<'_> {
    /// The rooms that the chart's axis titles (and any enabled primary left display unit label)
    /// take from the plot area in `frame`, at its left and at its bottom: what each takes across
    /// its side ([`SideTitle::reach`]) plus [`CHART_AXIS_TITLE_GAP`], or nothing without the
    /// title. Titles and unit labels at a corner of their own still reserve this room from an
    /// automatic plot area.
    pub(super) fn axis_title_rooms(
        &mut self,
        chart: &Columns,
        frame: Edges<Length>,
    ) -> Option<(Length, Length)> {
        let (_, bottom) = chart.axis_titles.sides(&chart.group)?;
        let bars = chart.group.is_horizontal_bars();
        let (left_labels, bottom_labels) = if bars {
            (true, !chart.axis_forms.value_labels.absent())
        } else {
            let flat = !chart.group.is_3d();
            let left = if flat {
                labels_beside_value_title(chart, false)
            } else {
                !chart.axis_forms.value_labels.absent()
            };
            (left, !(flat && chart.axis_forms.high_labels))
        };
        Some((
            self.left_axis_title_room(chart, left_labels, frame)?,
            self.axis_title_room(bottom, TitleSide::Below, bottom_labels, frame)?,
        ))
    }

    /// The room of the title of the axis across the bottom of `chart` in `frame` when it stands
    /// above the plot area ([`category_title_above`]).
    pub(super) fn above_axis_title_room(
        &mut self,
        chart: &Columns,
        frame: Edges<Length>,
    ) -> Option<Length> {
        let (_, title) = chart.axis_titles.sides(&chart.group)?;
        let has_labels = !chart.axis_forms.low_labels && !chart.axis_forms.category_hidden;
        self.axis_title_room(title, TitleSide::Above, has_labels, frame)
    }

    /// The room at the right of the y axis' title of the scatter or bubble chart `chart` in
    /// `frame`, without the axis' labels, which `c:tickLblPos` puts at one of the sides.
    pub(super) fn turned_title_room(
        &mut self,
        chart: &Columns,
        frame: Edges<Length>,
    ) -> Option<Length> {
        let has_labels = labels_beside_value_title(chart, true);
        self.value_title_room(chart, (TitleSide::Right, has_labels), frame)
    }

    /// The room of the left axis title and any enabled primary display unit label of `chart` in
    /// `frame`, beside tick labels when `has_labels`.
    pub(super) fn left_axis_title_room(
        &mut self,
        chart: &Columns,
        has_labels: bool,
        frame: Edges<Length>,
    ) -> Option<Length> {
        if value_title_at_right(chart) {
            return Some(Length::ZERO);
        }
        self.value_title_room(chart, (TitleSide::Left, has_labels), frame)
    }

    /// The room of the primary value axis' title and any enabled display unit label of `chart` at
    /// `side` in `frame`, beside tick labels when `has_labels`.
    fn value_title_room(
        &mut self,
        chart: &Columns,
        (side, has_labels): (TitleSide, bool),
        frame: Edges<Length>,
    ) -> Option<Length> {
        let (title, _) = chart.axis_titles.sides(&chart.group)?;
        let unit = chart
            .unit_label
            .as_deref()
            .filter(|_| chart.draw_unit_labels);
        Some(
            self.axis_title_room(title, side, has_labels, frame)?
                + self.unit_label_room(unit, side, frame)?,
        )
    }

    /// The part of the room of the title below the category axis that the count of a value
    /// axis' units leaves out: the target counts with the title as on a side without tick
    /// labels, and with no title where the plot area is placed by hand.
    pub(super) fn uncounted_title_room(
        &mut self,
        chart: &Columns,
        frame: Edges<Length>,
    ) -> Option<Length> {
        let (_, room) = self.axis_title_rooms(chart, frame)?;
        let counted = match chart.plot_place {
            PlotPlace::Manual(_) => Length::ZERO,
            PlotPlace::Automatic | PlotPlace::Other => {
                let (_, bottom) = chart.axis_titles.sides(&chart.group)?;
                self.axis_title_room(bottom, TitleSide::Below, false, frame)?
            }
        };
        Some(room - counted)
    }

    /// The room of the axis title `title` at `side` in `frame`: what it takes across its side
    /// and a gap, or zero without a title or for one that lies over the plot area. Where the axis
    /// draws no tick labels, the gap is only the title box's own insets on both sides.
    fn axis_title_room(
        &mut self,
        title: Option<&AxisTitle>,
        side: TitleSide,
        has_labels: bool,
        frame: Edges<Length>,
    ) -> Option<Length> {
        let Some(title) = title.filter(|title| !title.overlay) else {
            return Some(Length::ZERO);
        };
        let gap = if has_labels {
            CHART_AXIS_TITLE_GAP
        } else {
            CHART_TITLE_CORNER_TOP + CHART_TITLE_CORNER_TOP
        };
        Some(self.side_title(title, side, frame)?.reach + gap)
    }

    /// The room of the display unit label `unit` at `side` in `frame`, or zero without one.
    fn unit_label_room(
        &mut self,
        unit: Option<&AxisTitle>,
        side: TitleSide,
        frame: Edges<Length>,
    ) -> Option<Length> {
        let Some(unit) = unit else {
            return Some(Length::ZERO);
        };
        Some(self.side_title(unit, side, frame)?.reach + CHART_AXIS_TITLE_GAP)
    }

    /// The room that the titles and any enabled display unit labels of the value axes at the right
    /// ([`value_title_at_right`] and the secondary axis) take from `plot.right` in `frame`, or zero
    /// without any.
    pub(super) fn secondary_axis_title_room(
        &mut self,
        chart: &Columns,
        frame: Edges<Length>,
    ) -> Option<Length> {
        if value_title_at_right(chart) {
            let has_labels = labels_beside_value_title(chart, true);
            return self.value_title_room(chart, (TitleSide::Right, has_labels), frame);
        }
        let Some(axis) = chart.secondary_axis.as_deref() else {
            return Some(Length::ZERO);
        };
        let unit = axis
            .unit_label
            .as_deref()
            .filter(|_| chart.draw_unit_labels);
        Some(
            self.axis_title_room(axis.title.as_ref(), TitleSide::Right, true, frame)?
                + self.unit_label_room(unit, TitleSide::Right, frame)?,
        )
    }

    /// The axis title `title` at `side` in the chart `frame` with its lines broken. A line along
    /// the side is at most [`CHART_TITLE_LINE_SHARE`] of the chart's length in its direction, and
    /// one across it [`CHART_AXIS_TITLE_ACROSS_SHARE`], each less the insets of the title's box.
    /// Lines that run across the side take their length, and at most what the box holds: a longer
    /// line starts where it does in the box and ends outside it.
    fn side_title(
        &mut self,
        title: &AxisTitle,
        side: TitleSide,
        frame: Edges<Length>,
    ) -> Option<SideTitle> {
        let turn = title.turn.unwrap_or(side.usual_turn());
        let level = turn == AxisTitleTurn::Level;
        let crosses = level != side.is_level();
        let chart_length = if level {
            frame.right - frame.left
        } else {
            frame.bottom - frame.top
        };
        let share = if crosses {
            CHART_AXIS_TITLE_ACROSS_SHARE
        } else {
            CHART_TITLE_LINE_SHARE
        };
        let part = chart_length
            .checked_mul(share)?
            .div_toward_zero(THOUSANDTHS);
        // A flow turns the lines inside a box that stays upright, with the insets of its top and
        // bottom at the ends of the lines.
        let across_insets = CHART_TITLE_CORNER_TOP + CHART_TITLE_CORNER_TOP;
        let insets = if turn.by_flow() {
            across_insets
        } else {
            CHART_TITLE_LINE_INSET
        };
        let letters = (turn == AxisTitleTurn::Stacked).then_some(DownwardLetters::Upright);
        let lines: Vec<StyledTitleLine> = self
            .axis_title_lines(title, letters, part - insets)?
            .into_iter()
            .map(StyledTitleLine::grown)
            .collect();
        let widest = lines
            .iter()
            .map(|line| line.width)
            .max()
            .unwrap_or_default();
        let block = lines
            .iter()
            .try_fold(Length::ZERO, |sum, line| sum.checked_add(line.height))?;
        let reach = if crosses {
            (widest + INSET_ALONG + INSET_ALONG).min(part - across_insets)
        } else {
            block
        };
        Some(SideTitle {
            lines,
            turn,
            crosses,
            widest,
            block,
            reach,
        })
    }

    /// The lines of the axis title `title`, whose East Asian letters stand as `letters` says when
    /// it reads downward: each paragraph on one line when it is at most `limit` wide without its
    /// trailing spaces, else broken at its spaces, beside its East Asian letters, and inside a
    /// word that is wider alone. An empty paragraph keeps its line.
    fn axis_title_lines(
        &mut self,
        title: &AxisTitle,
        letters: Option<DownwardLetters>,
        limit: Length,
    ) -> Option<Vec<StyledTitleLine>> {
        let look = TitleLook {
            default_font: &title.text.font,
            letters,
            breaks: WordBreaks::BesideLetters(title.text.complex.breaks_as),
        };
        if let Some(paragraphs) = title.text.styled_lines.as_deref() {
            return self.styled_axis_title_lines(paragraphs, look, limit);
        }
        let props = title_props(title.size, &title.text);
        let metrics = self.lines_of(&props)?;
        let color = self.label_color(title.text.fill.as_ref());
        let line_of = |text: Option<ChartText>| StyledTitleLine {
            width: text.as_ref().map_or(Length::ZERO, ChartText::width),
            runs: text
                .map(|text| ShapedTitleRun {
                    text,
                    color,
                    y_lift: Length::ZERO,
                })
                .into_iter()
                .collect(),
            height: metrics.single_line,
            descent: metrics.single_line - metrics.single_top,
        };
        let mut lines = Vec::with_capacity(title.text.lines.len());
        for paragraph in &title.text.lines {
            if paragraph.is_empty() {
                lines.push(line_of(None));
                continue;
            }
            for text in self.broken_axis_title_line(&props, paragraph, look, limit)? {
                lines.push(line_of(Some(text)));
            }
        }
        Some(lines)
    }

    /// The lines of the paragraph `paragraph` of an axis title in the one look `props`, broken as
    /// `look` says where it is wider than `limit`.
    fn broken_axis_title_line(
        &mut self,
        props: &RunProps,
        paragraph: &str,
        look: TitleLook<'_>,
        limit: Length,
    ) -> Option<Vec<ChartText>> {
        let letters = look.letters;
        let trimmed = paragraph.trim_end_matches(' ');
        let fits =
            trimmed.is_empty() || self.downward_text(letters, props, trimmed)?.width() <= limit;
        if fits {
            return Some(vec![self.downward_text(letters, props, trimmed)?]);
        }
        let spans = wrap_word_spans(trimmed, limit, look.breaks, |start, end| {
            self.downward_text(letters, props, trimmed.get(start..end)?)
                .map(|shaped| shaped.width())
        })?;
        spans
            .into_iter()
            .map(|(start, end, _)| self.downward_text(letters, props, trimmed.get(start..end)?))
            .collect()
    }

    /// The lines of the mixed-format paragraphs `paragraphs` of an axis title.
    fn styled_axis_title_lines(
        &mut self,
        paragraphs: &[TitleParagraph],
        look: TitleLook<'_>,
        limit: Length,
    ) -> Option<Vec<StyledTitleLine>> {
        let mut lines = Vec::with_capacity(paragraphs.len());
        for paragraph in paragraphs {
            let language = paragraph.runs.iter().find_map(|run| run.complex.breaks_as);
            let look = TitleLook {
                breaks: WordBreaks::BesideLetters(language),
                ..look
            };
            self.push_styled_paragraph(paragraph, look, limit, &mut lines)?;
        }
        Some(lines)
    }

    /// The items of [`Self::axis_title_items_beside`] with the value axis' title at the left, or
    /// at the right for a chart that has it there ([`value_title_at_right`]).
    pub(super) fn axis_title_items(
        &mut self,
        chart: &Columns,
        (axis, plot): (&ValueAxis, Edges<Length>),
        frame: Edges<Length>,
    ) -> Option<Vec<Item>> {
        self.axis_title_items_beside(chart, (axis, plot, value_title_at_right(chart)), frame)
    }

    /// The items of the chart's axis titles beside its plot area `plot` in the frame `frame`, the
    /// title of the values that go up at its right when `at_right`, or `None` when F-Office does
    /// not shape or place a title.
    pub(super) fn axis_title_items_beside(
        &mut self,
        chart: &Columns,
        (axis, plot, at_right): (&ValueAxis, Edges<Length>, bool),
        frame: Edges<Length>,
    ) -> Option<Vec<Item>> {
        let (_, bottom) = chart.axis_titles.sides(&chart.group)?;
        let mut items = self.value_title_items(chart, (axis, plot, at_right), frame)?;
        if let Some(title) = bottom {
            let above = title.corner.is_none() && category_title_above(chart, axis);
            let side = if above {
                TitleSide::Above
            } else {
                TitleSide::Below
            };
            let laid = self.side_title(title, side, frame)?;
            let places = (axis, plot, frame);
            let (start, corner) = if above {
                (self.top_axis_title_start(chart, places, laid.size())?, None)
            } else {
                self.bottom_axis_title_anchor(chart, title.corner, places, laid.size())?
            };
            let lines = laid.lines_at(start, corner, ((plot.left, plot.right), title.along));
            self.push_side_title(laid, (lines, frame), &mut items)?;
        }
        Some(items)
    }

    /// Computes `(box_left, manual_box_top)` for a title of the primary value axis at the left, or
    /// at the right when `at_right`, `inset` further from the frame's side unless it has a corner
    /// of its own.
    fn value_title_anchor(
        &mut self,
        chart: &Columns,
        corner: Option<LayoutCorner>,
        (axis, plot, at_right): (&ValueAxis, Edges<Length>, bool),
        (frame, size, inset): (Edges<Length>, (Length, Length), Length),
    ) -> Option<(Length, Option<Length>)> {
        let ((start, corner), inset) = if at_right {
            let places = (self.left_labels_room(chart, axis)?, plot, frame);
            let anchor = self.right_axis_title_anchor(chart, corner, places, size)?;
            (anchor, -inset)
        } else {
            let places = (axis, plot, frame);
            let anchor = self.left_axis_title_anchor(chart, corner, places, size)?;
            (anchor, inset)
        };
        Some((corner.map_or(start + inset, |_| start), corner))
    }

    /// The items of the primary value axis' title and any enabled display unit label of `chart`
    /// beside its plot area `plot`, at its right when `at_right`.
    fn value_title_items(
        &mut self,
        chart: &Columns,
        (axis, plot, at_right): (&ValueAxis, Edges<Length>, bool),
        frame: Edges<Length>,
    ) -> Option<Vec<Item>> {
        let (title, _) = chart.axis_titles.sides(&chart.group)?;
        let mut items = Vec::new();
        let side = if at_right {
            TitleSide::Right
        } else {
            TitleSide::Left
        };
        let unit = chart
            .unit_label
            .as_deref()
            .filter(|_| chart.draw_unit_labels);
        let inset = match unit {
            Some(_) => self.axis_title_room(title, side, true, frame)?,
            None => Length::ZERO,
        };
        for (title, inset) in [(title, Length::ZERO), (unit, inset)] {
            let Some(title) = title else { continue };
            let laid = self.side_title(title, side, frame)?;
            let places = (axis, plot, at_right);
            let (start, corner) =
                self.value_title_anchor(chart, title.corner, places, (frame, laid.size(), inset))?;
            let lines = laid.lines_at(start, corner, ((plot.top, plot.bottom), title.along));
            self.push_side_title(laid, (lines, frame), &mut items)?;
        }
        Some(items)
    }

    /// The items of the secondary right value-axis title and any enabled display unit label
    /// beside `plot` in `frame`, or empty without either.
    pub(super) fn secondary_axis_title_items(
        &mut self,
        chart: &Columns,
        secondary: Option<&ValueAxis>,
        plot: Edges<Length>,
        frame: Edges<Length>,
    ) -> Option<Vec<Item>> {
        let mut items = Vec::new();
        let Some(axis) = chart.secondary_axis.as_deref() else {
            return Some(items);
        };
        let unit = axis
            .unit_label
            .as_deref()
            .filter(|_| chart.draw_unit_labels);
        let inset = self.axis_title_room(axis.title.as_ref(), TitleSide::Right, true, frame)?;
        for (title, inset) in [(axis.title.as_ref(), Length::ZERO), (unit, inset)] {
            let Some(title) = title else { continue };
            let laid = self.side_title(title, TitleSide::Right, frame)?;
            let labels = match self.right_labels_room(chart, secondary)? {
                RightLabels::Shown(room) => room,
                RightLabels::Absent => Length::ZERO,
            };
            let (start, corner) = self.right_axis_title_anchor(
                chart,
                title.corner,
                (labels, plot, frame),
                laid.size(),
            )?;
            let start = corner.map_or(start - inset, |_| start);
            let lines = laid.lines_at(start, corner, ((plot.top, plot.bottom), title.along));
            self.push_side_title(laid, (lines, frame), &mut items)?;
        }
        Some(items)
    }

    /// Appends the items of `title` with its lines at `at`: level lines go down from the box's
    /// top, upward ones go right from its left edge, and downward ones left from its right edge.
    fn push_side_title(
        &self,
        title: SideTitle,
        (at, frame): (TitleLines, Edges<Length>),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let turn = title.turn;
        // The way of the lines, one after another, and that of the text along each.
        let across = |length: Length| {
            if turn.reads_downward() {
                -length
            } else {
                length
            }
        };
        let ahead = |length: Length| if turn.reads_upward() { -length } else { length };
        let mut edge = if turn.reads_downward() {
            at.from + title.block
        } else {
            at.from
        };
        for line in title.lines {
            let baseline = edge + across(self.boxed_top(line.height - line.descent));
            let (line, reached) = self.title_line_steps(line);
            let half = self.boxed_half(line.width, &reached);
            let mut cursor = at.middle_twice.div_toward_zero(2) - ahead(half);
            if matches!(turn, AxisTitleTurn::Level) {
                cursor += self.start_move(frame, line.width, CHART_TITLE_START_SHARE);
            }
            for run in line.runs {
                let width = run.text.width();
                self.push_title_run(run, (cursor, baseline), turn, items)?;
                cursor += ahead(width);
            }
            edge += across(line.height);
        }
        Some(())
    }

    /// Appends the items of the run `run` of a title that reads as `turn`, from `cursor` along
    /// its line of the baseline `baseline`.
    fn push_title_run(
        &self,
        run: ShapedTitleRun,
        (cursor, baseline): (Length, Length),
        turn: AxisTitleTurn,
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let color = run.color;
        match turn {
            AxisTitleTurn::Level => {
                run.text
                    .push_items(cursor, baseline - run.y_lift, color, items)
            }
            AxisTitleTurn::Upward | AxisTitleTurn::FlowUpward => run.text.push_turned_items(
                (baseline - run.y_lift, cursor),
                (UPWARD, color),
                |reached| Some((Length::ZERO, -reached)),
                items,
            ),
            AxisTitleTurn::Downward | AxisTitleTurn::FlowDownward => run.text.push_turned_items(
                (baseline + run.y_lift, cursor),
                (DOWNWARD, color),
                |reached| Some((Length::ZERO, reached)),
                items,
            ),
            AxisTitleTurn::Stacked => self.push_downward_items(
                run.text,
                (baseline + run.y_lift, cursor),
                (DownwardLetters::Upright, color),
                items,
            ),
        }
    }

    /// Computes `(box_left, manual_box_top)` for the title of a value axis at the right, whose
    /// labels take `labels` there.
    fn right_axis_title_anchor(
        &mut self,
        chart: &Columns,
        corner: Option<LayoutCorner>,
        (labels, plot, frame): (Length, Edges<Length>, Edges<Length>),
        (max_width, block): (Length, Length),
    ) -> Option<(Length, Option<Length>)> {
        if let Some(corner) = corner {
            let (left, top) = layout_corner(frame, corner)?;
            let box_left =
                left.min(frame.right - block - CHART_TITLE_CORNER_TOP - CHART_TITLE_CORNER_TOP);
            let box_top = top
                .min(frame.bottom - max_width - CHART_TITLE_CORNER_LEFT - CHART_TITLE_CORNER_LEFT);
            return Some((box_left + CHART_TITLE_CORNER_TOP, Some(box_top)));
        }
        let box_right = match chart.plot_place {
            PlotPlace::Automatic => {
                let right_legend = if chart.legend_reserves_room()
                    && matches!(
                        chart.legend,
                        Some(LegendPlace::Right | LegendPlace::TopRight)
                    ) {
                    let leg_lines = self.legend_lines(chart)?;
                    self.side_legend(chart, leg_lines, frame)?
                } else {
                    Length::ZERO
                };
                frame.right - right_legend - CHART_CATEGORY_TITLE_BOTTOM
            }
            PlotPlace::Manual(_) => {
                let beside = plot.right + labels + (block + CHART_AXIS_TITLE_GAP)
                    - (CHART_CATEGORY_TITLE_BOTTOM - CHART_LINES_LABEL_START);
                beside.min(frame.right - CHART_TITLE_CORNER_TOP)
            }
            PlotPlace::Other => return None,
        };
        Some((box_right - block, None))
    }

    /// Computes `(box_left, manual_box_top)` for a left upward axis title. Beside a manual plot
    /// area the box stays [`CHART_TITLE_CORNER_TOP`] inside the frame, as a right and a bottom
    /// title's do, also where the labels then reach into it.
    pub(super) fn left_axis_title_anchor(
        &mut self,
        chart: &Columns,
        corner: Option<LayoutCorner>,
        (axis, plot, frame): (&ValueAxis, Edges<Length>, Edges<Length>),
        (max_width, block): (Length, Length),
    ) -> Option<(Length, Option<Length>)> {
        if let Some(corner) = corner {
            let (left, top) = layout_corner(frame, corner)?;
            let box_left =
                left.min(frame.right - block - CHART_TITLE_CORNER_TOP - CHART_TITLE_CORNER_TOP);
            let box_top = top
                .min(frame.bottom - max_width - CHART_TITLE_CORNER_LEFT - CHART_TITLE_CORNER_LEFT);
            return Some((box_left + CHART_TITLE_CORNER_TOP, Some(box_top)));
        }
        let box_left = match chart.plot_place {
            PlotPlace::Automatic => {
                let left_legend =
                    if chart.legend_reserves_room() && chart.legend == Some(LegendPlace::Left) {
                        let leg_lines = self.legend_lines(chart)?;
                        self.side_legend(chart, leg_lines, frame)?
                    } else {
                        Length::ZERO
                    };
                frame.left + left_legend + CHART_VALUE_TITLE_LEFT
            }
            PlotPlace::Manual(_) => {
                let labels = self.left_labels_room(chart, axis)?;
                let beside = if labels == Length::ZERO {
                    plot.left - block - CHART_TITLE_CORNER_TOP
                } else {
                    (plot.left - labels) - (block + CHART_AXIS_TITLE_GAP)
                        + (CHART_VALUE_TITLE_LEFT - CHART_LINES_LABEL_START)
                };
                beside.max(frame.left + CHART_TITLE_CORNER_TOP)
            }
            PlotPlace::Other => return None,
        };
        Some((box_left, None))
    }

    /// The top of the box, `size` along and across its side, of the title of the axis that stands
    /// above the plot area `plot` in `frame`: as far below the frame's top, or the chart's title or
    /// a legend at the top, as a title below ends above the frame's bottom.
    fn top_axis_title_start(
        &mut self,
        chart: &Columns,
        (axis, plot, frame): (&ValueAxis, Edges<Length>, Edges<Length>),
        (_, block): (Length, Length),
    ) -> Option<Length> {
        match chart.plot_place {
            PlotPlace::Automatic => {
                let bare = self.top_beyond_axis_title(chart, frame)?;
                Some(frame.top + bare + CHART_CATEGORY_TITLE_BOTTOM)
            }
            PlotPlace::Manual(_) => {
                let labels = if super::category_labels_above(chart, axis) {
                    self.below_base(chart)? - self.label_lines(chart)?.legend_room()?
                } else {
                    Length::ZERO
                };
                Some((plot.top - labels - block).max(frame.top + CHART_TITLE_CORNER_TOP))
            }
            PlotPlace::Other => None,
        }
    }

    /// Computes `(box_top, manual_box_left)` for a bottom upright axis title.
    fn bottom_axis_title_anchor(
        &mut self,
        chart: &Columns,
        corner: Option<LayoutCorner>,
        (axis, plot, frame): (&ValueAxis, Edges<Length>, Edges<Length>),
        (max_width, block): (Length, Length),
    ) -> Option<(Length, Option<Length>)> {
        if let Some(corner) = corner {
            let (left, top) = layout_corner(frame, corner)?;
            let box_left = left
                .min(frame.right - max_width - CHART_TITLE_CORNER_LEFT - CHART_TITLE_CORNER_LEFT);
            let box_top =
                top.min(frame.bottom - block - CHART_TITLE_CORNER_TOP - CHART_TITLE_CORNER_TOP);
            return Some((box_top + CHART_TITLE_CORNER_TOP, Some(box_left)));
        }
        let box_bottom = match chart.plot_place {
            PlotPlace::Automatic => {
                let legend =
                    if chart.legend_reserves_room() && chart.legend == Some(LegendPlace::Bottom) {
                        let leg_lines = self.legend_lines(chart)?;
                        self.horizontal_legend_room(chart, leg_lines, frame)?
                    } else {
                        Length::ZERO
                    };
                frame.bottom - legend - CHART_CATEGORY_TITLE_BOTTOM
            }
            PlotPlace::Manual(_) => {
                let below = self.below_labels_room(chart, axis, plot, frame)?;
                let under = if below == Length::ZERO {
                    plot.bottom + block + CHART_TITLE_CORNER_TOP
                } else {
                    plot.bottom + below + (block + CHART_AXIS_TITLE_GAP)
                        - CHART_CATEGORY_TITLE_BOTTOM
                };
                under.min(frame.bottom - CHART_TITLE_CORNER_TOP)
            }
            PlotPlace::Other => return None,
        };
        Some((box_bottom - block, None))
    }
}
