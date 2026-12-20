//! The text of a drawn chart's own title and of its axis titles where the target's quirk
//! `ChartPlotArea` is `FontLines` and the reader keeps the title's text. Each paragraph of the
//! chart's title goes on as many lines as its width needs: a line holds the most whole words
//! that are not wider than a share of the frame's width less a length. Each line stands
//! centered on the frame in the title's face at its size, below the frame's top, or, for a
//! title at the corner of its manual layout, centered on its widest line in a box at that
//! corner. An axis title of one or more paragraphs stands beside its side of the plot area,
//! with each line centered on it (or on its widest line at a manual corner) and empty paragraphs
//! keeping their line slot ([`Layout::axis_title_items`]).

use f_office_paint::{Item, Rgb};
use f_office_units::scale::{DRAWING_WHOLE, THOUSANDTHS};
use f_office_units::{Edges, Length};

use crate::chart::{
    AxisTitle, Columns, LayoutCorner, LayoutMode, LegendPlace, PlotPlace, Title, TitleAlong,
    TitleParagraph, TitleRun, TitleText, title_size_length,
};
use crate::layout::Layout;
use crate::params::{
    CHART_AXIS_TITLE_GAP, CHART_CATEGORY_TITLE_BOTTOM, CHART_LINES_LABEL_START,
    CHART_TITLE_CORNER_LEFT, CHART_TITLE_CORNER_TOP, CHART_TITLE_LINE_INSET,
    CHART_TITLE_LINE_SHARE, CHART_TITLE_LINE_TOP, CHART_TRENDLINE_SCRIPT_SCALE,
    CHART_UNIT_LABEL_END, CHART_VALUE_TITLE_LEFT,
};
use crate::props::RunProps;

use super::categories::{DOWNWARD, UPWARD};
use super::labels::ChartText;
use super::wrap::wrap_word_spans;
use super::{LabelLines, ONE, RightLabels, ValueAxis, layout_corner, share};

impl Layout<'_> {
    /// The lines of the chart's title `title` in the frame `frame`, or `None` when F-Office does
    /// not draw its text ([`Title::text`]) or does not break it ([`Self::title_lines`]). Each
    /// line is centered by the sum of its advances in the title's face at its size: on the
    /// frame, or on the title's widest line at the corner of its manual layout
    /// ([`corner_place`]). The first baseline lies the face's single line, less its win
    /// descent, below the line's top: [`CHART_TITLE_LINE_TOP`] below the frame's top, or
    /// [`CHART_TITLE_CORNER_TOP`] below the corner. Each further line lies one single line
    /// lower. An empty line draws nothing and keeps its place.
    pub(super) fn chart_title(&mut self, title: &Title, frame: Edges<Length>) -> Option<Vec<Item>> {
        let text = title.text.as_ref()?;
        if let Some(styled) = text.styled_lines.as_deref() {
            return self.styled_chart_title(title, styled, frame);
        }
        let lines = self.title_lines(title, frame)?;
        let props = title_props(title.size, title.exact_size, text);
        let face = self.shaper.face(&props, true)?;
        let face = self.shaper.faces().get(face)?;
        let line = face.line_height();
        let descent = face.win_line() - face.win_top();
        let color = self.label_color(text.fill.as_ref());
        let (middle, top) = match title.corner {
            None => (
                (frame.left + frame.right).div_toward_zero(2),
                frame.top + CHART_TITLE_LINE_TOP,
            ),
            Some(corner) => corner_place(frame, corner, &lines, line)?,
        };
        let mut box_top = top;
        let mut items = Vec::with_capacity(lines.len());
        for shaped in lines {
            let (line_top, height) = title_line(shaped.iter(), (line - descent, line));
            if let Some(shaped) = shaped {
                let width = shaped.width();
                shaped.push_items(
                    middle - width.div_toward_zero(2),
                    box_top + line_top,
                    color,
                    &mut items,
                )?;
            }
            box_top += height;
        }
        Some(items)
    }

    /// Lays out a mixed-format chart title whose styled paragraphs are `paragraphs`.
    fn styled_chart_title(
        &mut self,
        title: &Title,
        paragraphs: &[TitleParagraph],
        frame: Edges<Length>,
    ) -> Option<Vec<Item>> {
        let lines = self.styled_title_lines(title, paragraphs, frame)?;
        let widest = lines.iter().map(|l| l.width).max().unwrap_or_default();
        let block_h: Length = lines.iter().map(|l| l.height).sum();
        let (middle, top) = match title.corner {
            None => (
                (frame.left + frame.right).div_toward_zero(2),
                frame.top + CHART_TITLE_LINE_TOP,
            ),
            Some(corner) => corner_place_width(frame, corner, widest, block_h)?,
        };
        let mut box_top = top;
        let mut items = Vec::with_capacity(lines.len());
        for line in lines {
            let (line_top, height) = title_line(
                line.runs.iter().map(|run| &run.text),
                (line.height - line.descent, line.height),
            );
            let baseline = box_top + line_top;
            let mut cursor = middle - line.width.div_toward_zero(2);
            for run in line.runs {
                let width = run.text.width();
                run.text
                    .push_items(cursor, baseline - run.y_lift, run.color, &mut items)?;
                cursor += width;
            }
            box_top += height;
        }
        Some(items)
    }

    /// The rooms that the chart's axis titles (and any enabled primary left display unit label)
    /// take from the plot area, at its left and at its bottom: each the sum of its lines'
    /// single-line heights (including empty paragraphs) plus [`CHART_AXIS_TITLE_GAP`], or nothing
    /// without the title. Manual-layout axis titles and unit labels still reserve this room from
    /// an automatic plot area.
    pub(super) fn axis_title_rooms(&mut self, chart: &Columns) -> Option<(Length, Length)> {
        let (left, bottom) = chart.axis_titles.sides(&chart.group)?;
        let mut left_room = self.single_axis_title_room(left)?;
        if chart.draw_unit_labels
            && let Some(unit) = chart.unit_label.as_deref()
        {
            left_room += self.axis_title_block_height(unit)? + CHART_AXIS_TITLE_GAP;
        }
        Some((left_room, self.single_axis_title_room(bottom)?))
    }

    /// Room reserved by one optional non-overlaid axis title (`block_height + gap`, or zero).
    fn single_axis_title_room(&mut self, title: Option<&AxisTitle>) -> Option<Length> {
        let Some(title) = title.filter(|title| !title.overlay) else {
            return Some(Length::ZERO);
        };
        Some(self.axis_title_block_height(title)? + CHART_AXIS_TITLE_GAP)
    }

    /// Total line-box stack height of an axis title (`N * single_line` for uniform titles, or the
    /// sum of per-line heights for mixed-format titles).
    fn axis_title_block_height(&mut self, title: &AxisTitle) -> Option<Length> {
        if let Some(styled) = title.text.styled_lines.as_deref() {
            let lines = self.styled_axis_title_lines(title, styled)?;
            return lines
                .iter()
                .try_fold(Length::ZERO, |acc, line| acc.checked_add(line.height));
        }
        let count = i64::try_from(title.text.lines.len()).ok()?;
        let single = self.lines_of(&axis_title_props(title))?.single_line;
        single.checked_mul(count)
    }

    /// The room that the chart's secondary right value-axis title and any enabled display unit
    /// label take from `plot.right`: the sum of each element's lines' heights plus
    /// [`CHART_AXIS_TITLE_GAP`], or zero without either.
    pub(super) fn secondary_axis_title_room(&mut self, chart: &Columns) -> Option<Length> {
        let Some(sec) = chart.secondary_axis.as_deref() else {
            return Some(Length::ZERO);
        };
        let mut room = self.single_axis_title_room(sec.title.as_ref().map(|t| &t.title))?;
        if chart.draw_unit_labels
            && let Some(unit) = sec.unit_label.as_deref()
        {
            room += self.axis_title_block_height(unit)? + CHART_AXIS_TITLE_GAP;
        }
        Some(room)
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
        let Some(sec) = chart.secondary_axis.as_deref() else {
            return Some(Vec::new());
        };
        let mut items = Vec::new();
        if let Some(sec_title) = sec.title.as_ref() {
            items.extend(self.paint_secondary_vertical_title(
                chart,
                (&sec_title.title, sec_title.upward, Length::ZERO),
                (secondary, plot, frame),
            )?);
        }
        if chart.draw_unit_labels
            && let Some(unit) = sec.unit_label.as_deref()
        {
            let inset = self.single_axis_title_room(sec.title.as_ref().map(|t| &t.title))?;
            items.extend(self.paint_secondary_vertical_title(
                chart,
                (unit, true, inset),
                (secondary, plot, frame),
            )?);
        }
        Some(items)
    }

    /// Paints one secondary right vertical title or display unit label, shifted inward by `inset`
    /// when positioned automatically.
    fn paint_secondary_vertical_title(
        &mut self,
        chart: &Columns,
        (title, upward, inset): (&AxisTitle, bool, Length),
        (secondary, plot, frame): (Option<&ValueAxis>, Edges<Length>, Edges<Length>),
    ) -> Option<Vec<Item>> {
        let lines = self.axis_title_all_lines(title)?;
        let (max_width, block) = styled_block_size(&lines)?;
        let (box_left, corner_top) = self.right_axis_title_anchor(
            chart,
            title.corner,
            (secondary, plot, frame),
            (max_width, block),
        )?;
        let placed_left = if corner_top.is_some() {
            box_left
        } else {
            box_left - inset
        };
        paint_vertical_axis_title(
            lines,
            (placed_left, block, max_width),
            (plot, corner_top),
            (upward, title.along),
        )
    }

    /// Computes `(box_left, manual_box_top)` for a secondary right value-axis title.
    fn right_axis_title_anchor(
        &mut self,
        chart: &Columns,
        corner: Option<LayoutCorner>,
        (secondary, plot, frame): (Option<&ValueAxis>, Edges<Length>, Edges<Length>),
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
        if max_width > plot.bottom - plot.top {
            return None;
        }
        let box_right = match chart.plot_place {
            PlotPlace::Automatic => {
                let right_legend = if chart.legend_reserves_room()
                    && matches!(
                        chart.legend,
                        Some(LegendPlace::Right | LegendPlace::TopRight)
                    ) {
                    let leg_lines = self.legend_lines(chart)?;
                    self.side_legend(chart, leg_lines)?
                } else {
                    Length::ZERO
                };
                frame.right - right_legend - CHART_CATEGORY_TITLE_BOTTOM
            }
            PlotPlace::Manual(_) => {
                let right_room = match self.right_labels_room(chart, secondary)? {
                    RightLabels::Shown(room) => room,
                    RightLabels::Absent => Length::ZERO,
                };
                plot.right + right_room + (block + CHART_AXIS_TITLE_GAP)
                    - (CHART_CATEGORY_TITLE_BOTTOM - CHART_LINES_LABEL_START)
            }
            PlotPlace::Other => return None,
        };
        Some((box_right - block, None))
    }

    /// Shapes an axis title (uniform or mixed-format) into [`StyledTitleLine`]s.
    fn axis_title_all_lines(&mut self, title: &AxisTitle) -> Option<Vec<StyledTitleLine>> {
        if let Some(styled) = title.text.styled_lines.as_deref() {
            return self.styled_axis_title_lines(title, styled);
        }
        let (shaped_lines, metrics, color) = self.axis_title_lines(title)?;
        let descent = metrics.single_line - metrics.single_top;
        let out = shaped_lines
            .into_iter()
            .map(|shaped| match shaped {
                Some(text) => {
                    let width = text.width();
                    StyledTitleLine {
                        runs: vec![ShapedTitleRun {
                            text,
                            color,
                            y_lift: Length::ZERO,
                        }],
                        width,
                        height: metrics.single_line,
                        descent,
                    }
                }
                None => StyledTitleLine {
                    runs: Vec::new(),
                    width: Length::ZERO,
                    height: metrics.single_line,
                    descent,
                },
            })
            .collect();
        Some(out)
    }

    /// The items of the chart's axis titles beside its plot area `plot` in the frame `frame`,
    /// or `None` when a title does not shape in one face or an automatic title has a line longer
    /// than its side of the plot area, which F-Office does not break.
    pub(super) fn axis_title_items(
        &mut self,
        chart: &Columns,
        (axis, plot): (&ValueAxis, Edges<Length>),
        frame: Edges<Length>,
    ) -> Option<Vec<Item>> {
        let (left, bottom) = chart.axis_titles.sides(&chart.group)?;
        let mut items = Vec::new();
        if let Some(title) = left {
            items.extend(self.left_axis_title_items(
                chart,
                (title, Length::ZERO),
                (axis, plot),
                frame,
            )?);
        }
        if chart.draw_unit_labels
            && let Some(unit) = chart.unit_label.as_deref()
        {
            let inset = self.single_axis_title_room(left)?;
            items.extend(self.left_axis_title_items(chart, (unit, inset), (axis, plot), frame)?);
        }
        if let Some(title) = bottom {
            items.extend(self.bottom_axis_title_items(chart, title, (axis, plot), frame)?);
        }
        Some(items)
    }

    /// The upward-rotated items of the left axis title `title`: at its manual layout corner
    /// (the `-90°` transpose of [`corner_place`]), at [`CHART_VALUE_TITLE_LEFT`] plus `inset` on
    /// an automatic plot area, or beside the left tick labels on a manual plot area; along the
    /// plot area's side as its place along says ([`TitleAlong`]). Each further line advances
    /// rightward by `single_line`; empty lines keep their slot and draw nothing.
    fn left_axis_title_items(
        &mut self,
        chart: &Columns,
        (title, inset): (&AxisTitle, Length),
        (axis, plot): (&ValueAxis, Edges<Length>),
        frame: Edges<Length>,
    ) -> Option<Vec<Item>> {
        if let Some(styled) = title.text.styled_lines.as_deref() {
            return self.styled_left_axis_title_items(
                chart,
                (title, inset),
                styled,
                (axis, plot),
                frame,
            );
        }
        let (shaped_lines, lines, color) = self.axis_title_lines(title)?;
        let (max_width, block, _) = title_block_size(&shaped_lines, lines.single_line)?;
        let (box_left, corner_top) = self.left_axis_title_anchor(
            chart,
            title.corner,
            (axis, plot, frame),
            (max_width, block),
        )?;
        let placed_left = if corner_top.is_some() {
            box_left
        } else {
            box_left + inset
        };
        let mut items = Vec::with_capacity(shaped_lines.len());
        let mut baseline_x = placed_left + lines.single_top;
        for shaped in shaped_lines {
            if let Some(shaped) = shaped {
                let along =
                    left_title_along(title.along, plot, corner_top, (max_width, shaped.width()));
                shaped.push_turned_items(
                    (baseline_x, along),
                    (UPWARD, color),
                    |reached| Some((Length::ZERO, -reached)),
                    &mut items,
                )?;
            }
            baseline_x += lines.single_line;
        }
        Some(items)
    }

    /// Upward-rotated items for a mixed-format left axis title.
    fn styled_left_axis_title_items(
        &mut self,
        chart: &Columns,
        (title, inset): (&AxisTitle, Length),
        paragraphs: &[TitleParagraph],
        (axis, plot): (&ValueAxis, Edges<Length>),
        frame: Edges<Length>,
    ) -> Option<Vec<Item>> {
        let lines = self.styled_axis_title_lines(title, paragraphs)?;
        let (max_width, block) = styled_block_size(&lines)?;
        let (box_left, corner_top) = self.left_axis_title_anchor(
            chart,
            title.corner,
            (axis, plot, frame),
            (max_width, block),
        )?;
        let placed_left = if corner_top.is_some() {
            box_left
        } else {
            box_left + inset
        };
        paint_upward_axis_title(
            lines,
            (placed_left, max_width),
            (plot, corner_top),
            title.along,
        )
    }

    /// Computes `(box_left, manual_box_top)` for a left upward axis title.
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
        if max_width > plot.bottom - plot.top {
            return None;
        }
        let box_left = match chart.plot_place {
            PlotPlace::Automatic => {
                let left_legend =
                    if chart.legend_reserves_room() && chart.legend == Some(LegendPlace::Left) {
                        let leg_lines = self.legend_lines(chart)?;
                        self.side_legend(chart, leg_lines)?
                    } else {
                        Length::ZERO
                    };
                frame.left + left_legend + CHART_VALUE_TITLE_LEFT
            }
            PlotPlace::Manual(_) => {
                let labels = self.left_labels_room(chart, axis)?;
                (plot.left - labels) - (block + CHART_AXIS_TITLE_GAP)
                    + (CHART_VALUE_TITLE_LEFT - CHART_LINES_LABEL_START)
            }
            PlotPlace::Other => return None,
        };
        Some((box_left, None))
    }

    /// The upright items of the bottom axis title `title`: at its manual layout corner
    /// ([`CHART_TITLE_CORNER_LEFT`], [`CHART_TITLE_CORNER_TOP`]), above any bottom legend at
    /// [`CHART_CATEGORY_TITLE_BOTTOM`] on an automatic plot area, or below the bottom tick labels
    /// on a manual plot area. Each further line advances downward by its line-box height; empty
    /// lines keep their slot and draw nothing.
    fn bottom_axis_title_items(
        &mut self,
        chart: &Columns,
        title: &AxisTitle,
        (axis, plot): (&ValueAxis, Edges<Length>),
        frame: Edges<Length>,
    ) -> Option<Vec<Item>> {
        if let Some(styled) = title.text.styled_lines.as_deref() {
            return self.styled_bottom_axis_title_items(chart, title, styled, (axis, plot), frame);
        }
        let (shaped_lines, lines, color) = self.axis_title_lines(title)?;
        let (max_width, block, _) = title_block_size(&shaped_lines, lines.single_line)?;
        let (box_top, corner_left) = self.bottom_axis_title_anchor(
            chart,
            title.corner,
            (axis, plot, frame),
            (max_width, block),
        )?;
        let mut items = Vec::with_capacity(shaped_lines.len());
        let mut baseline = box_top + lines.single_top;
        for shaped in shaped_lines {
            if let Some(shaped) = shaped {
                let width = shaped.width();
                let start = bottom_title_start(plot, corner_left, (max_width, width));
                shaped.push_items(start, baseline, color, &mut items)?;
            }
            baseline += lines.single_line;
        }
        Some(items)
    }

    /// Upright items for a mixed-format bottom axis title.
    fn styled_bottom_axis_title_items(
        &mut self,
        chart: &Columns,
        title: &AxisTitle,
        paragraphs: &[TitleParagraph],
        (axis, plot): (&ValueAxis, Edges<Length>),
        frame: Edges<Length>,
    ) -> Option<Vec<Item>> {
        let lines = self.styled_axis_title_lines(title, paragraphs)?;
        let (max_width, block) = styled_block_size(&lines)?;
        let (mut box_y, corner_left) = self.bottom_axis_title_anchor(
            chart,
            title.corner,
            (axis, plot, frame),
            (max_width, block),
        )?;
        let mut items = Vec::with_capacity(lines.len());
        for line in lines {
            let baseline = box_y + line.height - line.descent;
            let mut cursor_x = bottom_title_start(plot, corner_left, (max_width, line.width));
            for run in line.runs {
                let width = run.text.width();
                run.text
                    .push_items(cursor_x, baseline - run.y_lift, run.color, &mut items)?;
                cursor_x += width;
            }
            box_y += line.height;
        }
        Some(items)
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
        if max_width > plot.right - plot.left {
            return None;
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
                plot.bottom + below + (block + CHART_AXIS_TITLE_GAP) - CHART_CATEGORY_TITLE_BOTTOM
            }
            PlotPlace::Other => return None,
        };
        Some((box_bottom - block, None))
    }

    /// The lines of the axis title `title` shaped in its face at its size (`None` for an empty
    /// paragraph), with the win line and top of that face and the title's color.
    fn axis_title_lines(
        &mut self,
        title: &AxisTitle,
    ) -> Option<(Vec<Option<ChartText>>, LabelLines, Rgb)> {
        let props = axis_title_props(title);
        let mut shaped = Vec::with_capacity(title.text.lines.len());
        for line in &title.text.lines {
            if line.is_empty() {
                shaped.push(None);
            } else {
                shaped.push(Some(self.chart_text(&props, line)?));
            }
        }
        let lines = self.lines_of(&props)?;
        Some((shaped, lines, self.label_color(title.text.fill.as_ref())))
    }

    /// Total height of the chart's title `title` in `frame`, measured in each line's own face and
    /// style (`bold`/`italic`), including any taller complex-script line growth. Falls back to
    /// `fallback_font` when the target does not draw the title's text (`title.text` is `None`).
    pub(super) fn title_block_height(
        &mut self,
        title: &Title,
        fallback_font: &crate::props::FontRef,
        frame: Edges<Length>,
    ) -> Option<Length> {
        if let Some(styled) = title
            .text
            .as_ref()
            .and_then(|text| text.styled_lines.as_deref())
            && let Some(lines) = self.styled_title_lines(title, styled, frame)
        {
            return lines.iter().try_fold(Length::ZERO, |acc, line| {
                let (_, height) = title_line(
                    line.runs.iter().map(|run| &run.text),
                    (line.height - line.descent, line.height),
                );
                acc.checked_add(height)
            });
        }
        let line = match title.text.as_ref() {
            Some(text) => self.line_of(&title_props(title.size, title.exact_size, text))?,
            None => self.line_of(&RunProps {
                font_ascii: Some(fallback_font.clone()),
                font_hansi: Some(fallback_font.clone()),
                exact_size: Some(title.size_length()),
                ..RunProps::default()
            })?,
        };
        let growth = self.title_growth(title, frame).unwrap_or(Length::ZERO);
        Some(line.checked_mul(self.title_line_count(title, frame)?)? + growth)
    }

    /// How much taller the lines of the title's text are than lines of its face: for each line
    /// of Arabic or Hebrew letters, the growth of its line by the faces that draw it
    /// ([`title_line`]).
    fn title_growth(&mut self, title: &Title, frame: Edges<Length>) -> Option<Length> {
        let text = title.text.as_ref()?;
        let props = title_props(title.size, title.exact_size, text);
        let face = self.shaper.face(&props, true)?;
        let face = self.shaper.faces().get(face)?;
        let (line, descent) = (face.line_height(), face.win_line() - face.win_top());
        let lines = self.title_lines(title, frame)?;
        Some(
            lines
                .iter()
                .map(|shaped| title_line(shaped.iter(), (line - descent, line)).1 - line)
                .sum(),
        )
    }

    /// The number of lines of the title `title` in the frame `frame`: the lines of its text as
    /// [`Self::title_lines`] (or [`Self::styled_title_lines`]) breaks them, or the number that
    /// the reader gives ([`Title::lines`]) when F-Office does not draw its text.
    pub(super) fn title_line_count(&mut self, title: &Title, frame: Edges<Length>) -> Option<i64> {
        let count = if let Some(styled) = title
            .text
            .as_ref()
            .and_then(|text| text.styled_lines.as_deref())
        {
            self.styled_title_lines(title, styled, frame)
                .map_or(title.lines, |lines| lines.len())
        } else {
            self.title_lines(title, frame)
                .map_or(title.lines, |lines| lines.len())
        };
        i64::try_from(count).ok()
    }

    /// Lays out mixed-format chart title paragraphs in `frame` with greedy word wrapping.
    fn styled_title_lines(
        &mut self,
        title: &Title,
        paragraphs: &[TitleParagraph],
        frame: Edges<Length>,
    ) -> Option<Vec<StyledTitleLine>> {
        let limit = (frame.right - frame.left)
            .checked_mul(CHART_TITLE_LINE_SHARE)?
            .div_toward_zero(THOUSANDTHS)
            - CHART_TITLE_LINE_INSET;
        let default_font = &title.font;
        let mut out = Vec::with_capacity(paragraphs.len());
        for para in paragraphs {
            self.wrap_styled_paragraph(para, default_font, limit, &mut out)?;
        }
        Some(out)
    }

    /// Shapes one mixed-format paragraph, wrapping at ASCII spaces when wider than `limit`.
    fn wrap_styled_paragraph(
        &mut self,
        para: &TitleParagraph,
        default_font: &crate::props::FontRef,
        limit: Length,
        out: &mut Vec<StyledTitleLine>,
    ) -> Option<()> {
        let (full, run_of_byte) = flatten_runs(&para.runs);
        let trimmed = full.trim_end_matches(' ');
        if trimmed.is_empty() {
            let (height, descent) = self.paragraph_empty_metrics(para, default_font)?;
            out.push(StyledTitleLine {
                runs: Vec::new(),
                width: Length::ZERO,
                height,
                descent,
            });
            return Some(());
        }
        let whole = self.shape_styled_range(
            para,
            (&full, &run_of_byte),
            (0, trimmed.len(), full.len()),
            default_font,
        )?;
        if whole.width <= limit {
            out.push(whole);
            return Some(());
        }
        let spans = wrap_word_spans(trimmed, limit, |s, e| {
            self.measure_styled_slice(para, (trimmed, &run_of_byte), (s, e))
        })?;
        for (line_start, line_end, next_start) in spans {
            let metric_end = next_start.unwrap_or(full.len());
            out.push(self.shape_styled_range(
                para,
                (&full, &run_of_byte),
                (line_start, line_end, metric_end),
                default_font,
            )?);
        }
        Some(())
    }

    /// Lays out mixed-format axis title paragraphs (one line per paragraph, no wrapping).
    fn styled_axis_title_lines(
        &mut self,
        title: &AxisTitle,
        paragraphs: &[TitleParagraph],
    ) -> Option<Vec<StyledTitleLine>> {
        let mut out = Vec::with_capacity(paragraphs.len());
        for para in paragraphs {
            let (full, run_of_byte) = flatten_runs(&para.runs);
            if full.is_empty() {
                let (height, descent) = self.paragraph_empty_metrics(para, &title.text.font)?;
                out.push(StyledTitleLine {
                    runs: Vec::new(),
                    width: Length::ZERO,
                    height,
                    descent,
                });
            } else {
                out.push(self.shape_styled_range(
                    para,
                    (&full, &run_of_byte),
                    (0, full.len(), full.len()),
                    &title.text.font,
                )?);
            }
        }
        Some(out)
    }

    /// Computes total advance width of `text[start..end]` across contiguous same-run slices.
    fn measure_styled_slice(
        &mut self,
        para: &TitleParagraph,
        (text, run_of_byte): (&str, &[usize]),
        (start, end): (usize, usize),
    ) -> Option<Length> {
        let mut total = Length::ZERO;
        let mut pos = start;
        while pos < end {
            let run_idx = *run_of_byte.get(pos)?;
            let mut seg_end = pos + 1;
            while seg_end < end && run_of_byte.get(seg_end) == Some(&run_idx) {
                seg_end += 1;
            }
            let run = para.runs.get(run_idx)?;
            let (props, _) = styled_run_drawn_props(run);
            total += self.chart_text(&props, text.get(pos..seg_end)?)?.width();
            pos = seg_end;
        }
        Some(total)
    }

    /// Shapes visible slices in `full[start..draw_end]` and computes line-box metrics across
    /// `full[start..metric_end]` (so trailing break spaces contribute to this line's height).
    fn shape_styled_range(
        &mut self,
        para: &TitleParagraph,
        (full, run_of_byte): (&str, &[usize]),
        (start, draw_end, metric_end): (usize, usize, usize),
        default_font: &crate::props::FontRef,
    ) -> Option<StyledTitleLine> {
        let mut runs = Vec::new();
        let mut width = Length::ZERO;
        let mut pos = start;
        while pos < draw_end {
            let run_idx = *run_of_byte.get(pos)?;
            let mut seg_end = pos + 1;
            while seg_end < draw_end && run_of_byte.get(seg_end) == Some(&run_idx) {
                seg_end += 1;
            }
            let run = para.runs.get(run_idx)?;
            let (props, y_lift) = styled_run_drawn_props(run);
            let shaped = self.chart_text(&props, full.get(pos..seg_end)?)?;
            width += shaped.width();
            runs.push(ShapedTitleRun {
                text: shaped,
                color: self.label_color(run.fill.as_ref()),
                y_lift,
            });
            pos = seg_end;
        }
        let (height, descent) =
            self.range_line_metrics(para, run_of_byte, (start, metric_end), default_font)?;
        Some(StyledTitleLine {
            runs,
            width,
            height,
            descent,
        })
    }

    /// Returns `(line_height, descent)` of the run with the largest single-line height overlapping
    /// `run_of_byte[start..end]`, falling back to `para`'s default metrics when empty.
    fn range_line_metrics(
        &mut self,
        para: &TitleParagraph,
        run_of_byte: &[usize],
        (start, end): (usize, usize),
        default_font: &crate::props::FontRef,
    ) -> Option<(Length, Length)> {
        let mut best: Option<(Length, Length)> = None;
        let mut pos = start;
        while pos < end {
            let run_idx = *run_of_byte.get(pos)?;
            let run = para.runs.get(run_idx)?;
            let (line_height, descent) = self.face_line_metrics(&styled_run_props(run))?;
            if best.is_none_or(|(b_height, _)| line_height > b_height) {
                best = Some((line_height, descent));
            }
            pos += 1;
            while pos < end && run_of_byte.get(pos) == Some(&run_idx) {
                pos += 1;
            }
        }
        match best {
            Some(metrics) => Some(metrics),
            None => self.paragraph_empty_metrics(para, default_font),
        }
    }

    /// Returns `(line_height, descent)` for a blank or space-only styled paragraph.
    fn paragraph_empty_metrics(
        &mut self,
        para: &TitleParagraph,
        default_font: &crate::props::FontRef,
    ) -> Option<(Length, Length)> {
        let mut best: Option<(Length, Length)> = None;
        for run in &para.runs {
            let (line_height, descent) = self.face_line_metrics(&styled_run_props(run))?;
            if best.is_none_or(|(b_height, _)| line_height > b_height) {
                best = Some((line_height, descent));
            }
        }
        match best {
            Some(metrics) => Some(metrics),
            None => self.face_line_metrics(&empty_paragraph_props(para, default_font)),
        }
    }

    /// Returns `(line_height, win_descent)` of the shaped face for `props`.
    fn face_line_metrics(&mut self, props: &RunProps) -> Option<(Length, Length)> {
        let face = self.shaper.face(props, true)?;
        let face = self.shaper.faces().get(face)?;
        Some((face.line_height(), face.win_line() - face.win_top()))
    }

    /// The lines of the title's text in the frame `frame`, each shaped, or `None` for an empty
    /// or space-only line: each paragraph (with trailing spaces trimmed) goes on one line when the
    /// sum of its advances is at most [`CHART_TITLE_LINE_SHARE`] of the frame's width less
    /// [`CHART_TITLE_LINE_INSET`], else broken at its spaces so that each line holds the most
    /// whole words that fit that width (preserving leading spaces on line 0 and internal
    /// consecutive spaces). `None` when F-Office does not draw the text, when a line does not
    /// shape in one face, or when a word alone is wider than the limit.
    fn title_lines(
        &mut self,
        title: &Title,
        frame: Edges<Length>,
    ) -> Option<Vec<Option<ChartText>>> {
        let text = title.text.as_ref()?;
        let props = title_props(title.size, title.exact_size, text);
        let limit = (frame.right - frame.left)
            .checked_mul(CHART_TITLE_LINE_SHARE)?
            .div_toward_zero(THOUSANDTHS)
            - CHART_TITLE_LINE_INSET;
        let mut lines = Vec::with_capacity(text.lines.len());
        for paragraph in &text.lines {
            let trimmed = paragraph.trim_end_matches(' ');
            if trimmed.is_empty() {
                lines.push(None);
                continue;
            }
            let whole = self.chart_text(&props, trimmed)?;
            if whole.width() <= limit {
                lines.push(Some(whole));
                continue;
            }
            for broken in self.broken_lines(&props, trimmed, limit)? {
                lines.push(Some(broken));
            }
        }
        Some(lines)
    }

    /// The paragraph `paragraph` (already stripped of trailing spaces) in `props` broken at its
    /// ASCII spaces: each line holds the most whole words whose sum of advances is at most
    /// `limit`, preserving any leading spaces on the first line and consecutive spaces between
    /// words on the same line, or `None` when a word alone is wider than `limit`.
    fn broken_lines(
        &mut self,
        props: &RunProps,
        paragraph: &str,
        limit: Length,
    ) -> Option<Vec<ChartText>> {
        let spans = wrap_word_spans(paragraph, limit, |s, e| {
            self.chart_text(props, paragraph.get(s..e)?)
                .map(|shaped| shaped.width())
        })?;
        spans
            .into_iter()
            .map(|(s, e, _)| self.chart_text(props, paragraph.get(s..e)?))
            .collect()
    }
}

/// The top and the height of a line of a chart's title from the top and the height of the
/// title's face (`face`): a line that holds Arabic or Hebrew letters takes the larger top and
/// the larger descent of the face and of the faces that draw its texts
/// ([`TextHeights::with_lines`](super::labels::TextHeights::with_lines)), and another line
/// those of the face.
fn title_line<'a>(
    texts: impl IntoIterator<Item = &'a ChartText>,
    face: (Length, Length),
) -> (Length, Length) {
    texts
        .into_iter()
        .filter_map(|text| text.heights)
        .fold(face, |line, heights| heights.with_lines(line))
}

/// The middle of a title's widest line and the top of its first line, for a title of the
/// shaped lines `lines` at the corner `corner` of its manual layout in the frame `frame`. The
/// title's box starts at the corner, or further left when its widest line, with
/// [`CHART_TITLE_CORNER_LEFT`] on each side, would end past the frame's right edge; the widest
/// line starts [`CHART_TITLE_CORNER_LEFT`] right of the box's left. The line's top lies
/// [`CHART_TITLE_CORNER_TOP`] below the corner.
fn corner_place(
    frame: Edges<Length>,
    corner: LayoutCorner,
    lines: &[Option<ChartText>],
    line_height: Length,
) -> Option<(Length, Length)> {
    let widest = lines
        .iter()
        .flatten()
        .map(ChartText::width)
        .max()
        .unwrap_or_default();
    let block_h = line_height.checked_mul(i64::try_from(lines.len().max(1)).ok()?)?;
    corner_place_width(frame, corner, widest, block_h)
}

/// Manual corner or factor-offset `(middle_x, top_y)` for a title whose widest line has advance
/// `widest` and total line-box height `block_h`.
fn corner_place_width(
    frame: Edges<Length>,
    corner: LayoutCorner,
    widest: Length,
    block_h: Length,
) -> Option<(Length, Length)> {
    let half_w = widest.div_toward_zero(2);
    let max_start = frame.right - widest - CHART_TITLE_CORNER_LEFT - CHART_TITLE_CORNER_LEFT;
    let dx = share(frame.right - frame.left, corner.x, ONE)?;
    let middle = match corner.modes[0] {
        LayoutMode::Edge => {
            let start = (frame.left + dx).min(max_start);
            start + CHART_TITLE_CORNER_LEFT + half_w
        }
        LayoutMode::Factor => {
            let auto_mid = (frame.left + frame.right).div_toward_zero(2);
            (auto_mid + dx).min(max_start + CHART_TITLE_CORNER_LEFT + half_w)
        }
    };
    let dy = share(frame.bottom - frame.top, corner.y, ONE)?;
    let top = match corner.modes[1] {
        LayoutMode::Edge => frame.top + dy + CHART_TITLE_CORNER_TOP,
        LayoutMode::Factor => match corner.h {
            Some(h) => {
                let auto_cy = frame.top + CHART_TITLE_LINE_TOP + block_h.div_toward_zero(2);
                let box_h = share(frame.bottom - frame.top, h, ONE)?;
                auto_cy + dy - box_h.div_toward_zero(2) + CHART_TITLE_CORNER_TOP
            }
            None => frame.top + CHART_TITLE_LINE_TOP + dy,
        },
    };
    Some((middle, top))
}

/// One shaped run within a [`StyledTitleLine`].
struct ShapedTitleRun {
    text: ChartText,
    color: Rgb,
    /// Perpendicular baseline shift: positive lifts toward ascent, negative lowers toward descent.
    y_lift: Length,
}

/// One laid-out line of a mixed-format chart or axis title.
struct StyledTitleLine {
    runs: Vec<ShapedTitleRun>,
    width: Length,
    height: Length,
    descent: Length,
}

/// Concatenates the texts of `runs` and returns a parallel per-byte run index vector.
fn flatten_runs(runs: &[TitleRun]) -> (String, Vec<usize>) {
    let total: usize = runs.iter().map(|r| r.text.len()).sum();
    let mut full = String::with_capacity(total);
    let mut map = Vec::with_capacity(total);
    for (idx, run) in runs.iter().enumerate() {
        full.push_str(&run.text);
        map.resize(full.len(), idx);
    }
    (full, map)
}

/// Returns `(max_line_width, total_line_block)` for mixed-format axis title lines.
fn styled_block_size(lines: &[StyledTitleLine]) -> Option<(Length, Length)> {
    let block = lines
        .iter()
        .try_fold(Length::ZERO, |acc, line| acc.checked_add(line.height))?;
    let max_width = lines
        .iter()
        .map(|line| line.width)
        .max()
        .unwrap_or(Length::ZERO);
    Some((max_width, block))
}

/// Returns the upright start `x` coordinate for a bottom axis title line of `width`.
fn bottom_title_start(
    plot: Edges<Length>,
    corner_left: Option<Length>,
    (max_width, width): (Length, Length),
) -> Length {
    match corner_left {
        Some(box_left) => {
            box_left + CHART_TITLE_CORNER_LEFT + (max_width - width).div_toward_zero(2)
        }
        None => (plot.left + plot.right - width).div_toward_zero(2),
    }
}

/// Paints a vertical axis title whose horizontal line-box span is `box_left..box_left + block`,
/// reading upward (`-90°`, lines stepping rightward) when `upward` is `true`, or downward
/// (`+90°`, lines stepping leftward from `box_left + block`) when `upward` is `false`.
fn paint_vertical_axis_title(
    lines: Vec<StyledTitleLine>,
    (box_left, block, max_width): (Length, Length, Length),
    (plot, corner_top): (Edges<Length>, Option<Length>),
    (upward, along): (bool, TitleAlong),
) -> Option<Vec<Item>> {
    if upward {
        paint_upward_axis_title(lines, (box_left, max_width), (plot, corner_top), along)
    } else {
        paint_downward_axis_title(lines, (box_left + block, max_width), (plot, corner_top))
    }
}

/// Paints an upward (`-90°`) vertical axis title starting at `box_left` and stepping rightward.
fn paint_upward_axis_title(
    lines: Vec<StyledTitleLine>,
    (mut box_x, max_width): (Length, Length),
    (plot, corner_top): (Edges<Length>, Option<Length>),
    along: TitleAlong,
) -> Option<Vec<Item>> {
    let mut items = Vec::with_capacity(lines.len());
    for line in lines {
        let baseline_x = box_x + line.height - line.descent;
        let mut cursor_y = left_title_along(along, plot, corner_top, (max_width, line.width));
        for run in line.runs {
            let width = run.text.width();
            run.text.push_turned_items(
                (baseline_x - run.y_lift, cursor_y),
                (UPWARD, run.color),
                |reached| Some((Length::ZERO, -reached)),
                &mut items,
            )?;
            cursor_y -= width;
        }
        box_x += line.height;
    }
    Some(items)
}

/// Paints a downward (`+90°`) vertical axis title starting at `box_right` and stepping leftward.
fn paint_downward_axis_title(
    lines: Vec<StyledTitleLine>,
    (mut box_x, max_width): (Length, Length),
    (plot, corner_top): (Edges<Length>, Option<Length>),
) -> Option<Vec<Item>> {
    let mut items = Vec::with_capacity(lines.len());
    for line in lines {
        let baseline_x = box_x - (line.height - line.descent);
        let mut cursor_y = match corner_top {
            Some(top) => {
                top + CHART_TITLE_CORNER_LEFT + (max_width - line.width).div_toward_zero(2)
            }
            None => (plot.top + plot.bottom - line.width).div_toward_zero(2),
        };
        for run in line.runs {
            let width = run.text.width();
            run.text.push_turned_items(
                (baseline_x + run.y_lift, cursor_y),
                (DOWNWARD, run.color),
                |reached| Some((Length::ZERO, reached)),
                &mut items,
            )?;
            cursor_y += width;
        }
        box_x -= line.height;
    }
    Some(items)
}

/// The run properties of a styled title paragraph `para` without runs: the title's default
/// font `default_font` at the paragraph's default size.
fn empty_paragraph_props(para: &TitleParagraph, default_font: &crate::props::FontRef) -> RunProps {
    RunProps {
        font_ascii: Some(default_font.clone()),
        font_hansi: Some(default_font.clone()),
        size: Some(para.default_size),
        exact_size: para.default_exact_size,
        ..RunProps::default()
    }
}

/// The looks of the title text `text` with the texts that the layout measures in each, for
/// [`super::chart_text_looks`]: the runs of its styled paragraphs in their own looks, with the
/// look of an empty paragraph in the title's default font `default_font`, or its lines in the
/// title's look at `size` half-points (or `exact_size`).
pub(super) fn title_text_looks(
    text: &TitleText,
    default_font: &crate::props::FontRef,
    (size, exact_size): (i64, Option<Length>),
    visit: &mut dyn FnMut(&RunProps, Option<&str>),
) {
    let Some(paragraphs) = text.styled_lines.as_deref() else {
        let props = title_props(size, exact_size, text);
        visit(&props, None);
        for line in &text.lines {
            visit(&props, Some(line));
        }
        return;
    };
    for para in paragraphs {
        visit(&empty_paragraph_props(para, default_font), None);
        for run in &para.runs {
            let base = styled_run_props(run);
            visit(&base, None);
            let (drawn, _) = styled_run_drawn_props(run);
            if run.baseline != 0 {
                visit(&drawn, None);
            }
            visit(&drawn, Some(&run.text));
        }
    }
}

/// The looks of the axis title `title` with its texts ([`title_text_looks`]).
pub(super) fn axis_title_looks(title: &AxisTitle, visit: &mut dyn FnMut(&RunProps, Option<&str>)) {
    title_text_looks(&title.text, &title.text.font, (title.size, None), visit);
}

/// Returns `(drawn_size, baseline_lift)` for a chart text run with base size `base` and OOXML
/// `a:rPr/@baseline` shift `baseline` (in thousandths of a percent).
///
/// Non-zero `baseline` scales the drawn glyph size to `2/3` of `base`
/// ([`CHART_TRENDLINE_SCRIPT_SCALE`]) and shifts the baseline perpendicular to the reading
/// direction by `base * baseline / DRAWING_WHOLE` (positive lifts toward ascent, negative lowers
/// toward descent). Line-box height keeps the unscaled `base` size.
pub(super) fn script_run_size_and_lift(base: Length, baseline: i64) -> (Length, Length) {
    if baseline == 0 {
        return (base, Length::ZERO);
    }
    let (scale_num, scale_den) = CHART_TRENDLINE_SCRIPT_SCALE;
    let scaled_units = (i128::from(base.units()) * i128::from(scale_num)
        + i128::from(scale_den) / 2)
        / i128::from(scale_den);
    let lift_units = (i128::from(base.units()) * i128::from(baseline)) / i128::from(DRAWING_WHOLE);
    let drawn = i64::try_from(scaled_units).map_or(base, Length::from_units);
    let lift = i64::try_from(lift_units).map_or(Length::ZERO, Length::from_units);
    (drawn, lift)
}

/// Converts a [`TitleRun`] into its unscaled [`RunProps`] for line-box metrics.
fn styled_run_props(run: &TitleRun) -> RunProps {
    let (caps, small_caps, small_caps_form) = run.caps.run_caps();
    RunProps {
        font_ascii: Some(run.font.clone()),
        font_hansi: Some(run.font.clone()),
        font_cs: run.complex.font.clone().map(Box::new),
        lang: run.complex.lang.as_deref().map(Box::from),
        size: Some(run.size),
        exact_size: run.exact_size,
        bold: run.bold.then_some(true),
        italic: run.italic.then_some(true),
        caps,
        small_caps,
        small_caps_form,
        kern: Some(run.kern),
        ..RunProps::default()
    }
}

/// Converts a [`TitleRun`] into its drawn [`RunProps`] and perpendicular baseline shift `y_lift`,
/// scaling non-zero `baseline` runs to `2/3` of their base size via [`script_run_size_and_lift`].
fn styled_run_drawn_props(run: &TitleRun) -> (RunProps, Length) {
    let mut props = styled_run_props(run);
    if run.baseline == 0 {
        return (props, Length::ZERO);
    }
    let base = title_size_length(run.size, run.exact_size);
    let (drawn, y_lift) = script_run_size_and_lift(base, run.baseline);
    let (scale_num, scale_den) = CHART_TRENDLINE_SCRIPT_SCALE;
    props.size = Some((run.size * scale_num + scale_den / 2) / scale_den);
    props.exact_size = Some(drawn);
    (props, y_lift)
}

/// Returns `(max_line_width, total_line_block, line_count)` for an axis title's shaped lines.
fn title_block_size(
    shaped_lines: &[Option<ChartText>],
    single_line: Length,
) -> Option<(Length, Length, i64)> {
    let count = i64::try_from(shaped_lines.len()).ok()?;
    let block = single_line.checked_mul(count)?;
    let max_width = shaped_lines
        .iter()
        .flatten()
        .map(ChartText::width)
        .max()
        .unwrap_or(Length::ZERO);
    Some((max_width, block, count))
}

/// Returns the upward start `y` coordinate along the left axis for a line of `width`.
fn left_title_along(
    along: TitleAlong,
    plot: Edges<Length>,
    corner_top: Option<Length>,
    (max_width, width): (Length, Length),
) -> Length {
    if let Some(box_top) = corner_top {
        box_top + CHART_TITLE_CORNER_LEFT + (max_width + width).div_toward_zero(2)
    } else {
        match along {
            TitleAlong::Middle => (plot.top + plot.bottom + width).div_toward_zero(2),
            TitleAlong::BelowTop => plot.top + CHART_UNIT_LABEL_END + width,
        }
    }
}

/// The run properties of the axis title `title`: its font, bold and italic at its size.
fn axis_title_props(title: &AxisTitle) -> RunProps {
    title_props(title.size, None, &title.text)
}

/// The run properties of a title's text `text` at `size` half-points (or `exact_size` when finer
/// than half-points): its font, bold, italic and capitals as it says.
fn title_props(size: i64, exact_size: Option<Length>, text: &TitleText) -> RunProps {
    let (caps, small_caps, small_caps_form) = text.caps.run_caps();
    RunProps {
        font_ascii: Some(text.font.clone()),
        font_hansi: Some(text.font.clone()),
        font_cs: text.complex.font.clone().map(Box::new),
        lang: text.complex.lang.as_deref().map(Box::from),
        size: Some(size),
        exact_size,
        bold: text.bold.then_some(true),
        italic: text.italic.then_some(true),
        caps,
        small_caps,
        small_caps_form,
        kern: Some(text.kern),
        ..RunProps::default()
    }
}
