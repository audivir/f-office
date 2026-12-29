//! The data labels of a drawn chart's bars where the target's quirk `ChartDataLabels` is
//! `OuterEnd`, and the labels of its axes where the target's quirk `ChartPlotArea` is
//! `FontLines`:
//! the value labels, whose width at the label size ends at one place before the plot area and
//! which stand at their values, and the category labels, each centered by that width in its
//! category width below the plot area. The glyphs of a label step by their advances at the
//! label size in the markup and are drawn at the size on the device.

use std::borrow::Cow;

use f_office_drawingml::color::{DrawColor, SchemeSlot, on_white};
use f_office_drawingml::theme::ShapeTheme;
use f_office_fonts::FontId;
use f_office_paint::{Glyph, GlyphRun, Item, Point, Rgb};
use f_office_units::{Edges, Length};

use super::bars::{BarSpans, stacked_line_values};
use super::categories;
use super::leaders::{LabelLeader, label_text_box};
use super::legend::{KeyFill, filled_key_item};
use super::order::{self, LetterScript};
use super::pie::SlicePercents;
use super::wrap::{WrapOutcome, WrapRules, wrap_text};
use super::{
    Across, BarDirection, Clusters, LabelLines, ONE, ValueAxis, category_props, chart_props,
    marker_size, share, styled_props,
};
use crate::chart::{
    Columns, DataLabelAlign, DataLabelAnchor, DataLabelPosition, DataLabelText, DataLabelTextAlign,
    DataLabelTurn, Decimal, LabelFormat, LabelPiece, LineLook, PointLabelLayout,
    PointLabelOverride, PointLabelSize, RichLabelParagraph, RichLabelPart, SecondaryValueAxis,
    SeriesLabels,
};
use crate::grid::Device;
use crate::layout::{Layout, decisions};
use crate::params::{
    CHART_BAR_LEADER_WIDTH, CHART_DATA_LABEL_GAP, CHART_LABEL_KEY_GAP, CHART_LABEL_KEY_LEAD,
    CHART_LABEL_START_SHARE, CHART_LEGEND_KEY, CHART_LINE_DATA_LABEL_MARKER_MIN, CHART_TEXT_UNIT,
};
use crate::props::{FontRef, RunProps, ThemeBidiScript};
use crate::quirks::Quirks;
use crate::styles::Theme;

impl Layout<'_> {
    /// The labels of the chart's value axis unless it is deleted and of the axis across
    /// (`across`): the category labels below `plot.bottom` (when the category axis crosses at the
    /// value axis' lowest value or the labels stand low) or below `crossing` inside the plot area
    /// (when the category axis crosses inside and its labels stand next to it), or a scatter
    /// chart's x labels ([`Self::x_labels`]); and whether they are all the labels of the two axes.
    pub(super) fn axis_labels(
        &mut self,
        chart: &Columns,
        (axis, secondary, across): (&ValueAxis, Option<&ValueAxis>, Across<'_>),
        (plot, crossing, frame): (Edges<Length>, Length, Edges<Length>),
    ) -> (Vec<Item>, bool) {
        let (Some(lines), Some(value_lines)) = (self.label_lines(chart), self.value_lines(chart))
        else {
            return (Vec::new(), false);
        };
        let x_axis_ref = match &across {
            Across::Values(x_axis, _) => Some(x_axis),
            Across::Bands => None,
        };
        let (mut items, mut all) =
            self.shown_value_labels(chart, (axis, x_axis_ref), plot, value_lines);
        if let (Some(sec), Some(sec_axis)) = (chart.secondary_axis.as_deref(), secondary) {
            let (sec_items, sec_all) = self.shown_secondary_value_labels(sec, sec_axis, plot);
            items.extend(sec_items);
            all &= sec_all;
        }
        if chart.axis_forms.category_hidden || chart.data_table.is_some() {
            return (items, all);
        }
        let above_plot = super::category_labels_above(chart, axis);
        let (anchor, above) = if above_plot {
            (plot.top, true)
        } else if axis.crossing_at_start() || chart.axis_forms.low_labels {
            (plot.bottom, false)
        } else {
            (crossing, axis.reversed)
        };
        if let Across::Values(x_axis, _) = across {
            let general = LabelFormat::all_digits();
            let format = chart.x_format.as_ref().unwrap_or(&general);
            let props = category_props(chart, chart.label_size);
            let color = self.label_color(chart.category_label_fill.as_ref());
            let x_labels = self.x_labels(
                (&x_axis, format, &props, color),
                (plot, anchor, above),
                lines,
            );
            all &= x_labels.is_some();
            items.extend(x_labels.into_iter().flatten());
        } else {
            // A chart without cached category names shows numbers, which these rules do not
            // draw.
            let categories = self.category_labels(chart, (plot, anchor, frame, above), lines);
            all &= categories.is_some();
            items.extend(categories.into_iter().flatten());
        }
        (items, all)
    }

    /// The value labels ([`Self::value_labels`]) and whether each label of the axis has one,
    /// or none for a deleted value axis, which draws no labels.
    pub(super) fn shown_value_labels(
        &mut self,
        chart: &Columns,
        (axis, x_axis): (&ValueAxis, Option<&ValueAxis>),
        plot: Edges<Length>,
        lines: LabelLines,
    ) -> (Vec<Item>, bool) {
        if chart.axis_forms.value_labels.absent() {
            return (Vec::new(), true);
        }
        self.value_labels(chart, (axis, x_axis), plot, lines)
    }

    /// Left-aligned labels of a combination chart's secondary right value axis, starting one label
    /// gap right of `plot.right`.
    fn shown_secondary_value_labels(
        &mut self,
        sec: &SecondaryValueAxis,
        axis: &ValueAxis,
        plot: Edges<Length>,
    ) -> (Vec<Item>, bool) {
        if sec.labels_hidden {
            return (Vec::new(), true);
        }
        let props = styled_props(&sec.font, sec.label_size, sec.style);
        let Some(lines) = self.lines_of(&props) else {
            return (Vec::new(), false);
        };
        let (Some(gap), Some(down)) = (lines.label_gap(), lines.value_baseline()) else {
            return (Vec::new(), false);
        };
        let color = self.label_color(sec.label_fill.as_ref());
        let x = plot.right + gap;
        let mut items = Vec::new();
        let mut drawn = 0_usize;
        let mut total = 0_usize;
        for value in axis.labels() {
            total += 1;
            if let Some((shaped, own)) = self.written_text(&props, (&sec.format, value))
                && let Some(y) = axis.along((plot.bottom, plot.top), value)
                && shaped
                    .push_items(x, y + down, own.unwrap_or(color), &mut items)
                    .is_some()
            {
                drawn += 1;
            }
        }
        (items, drawn == total)
    }

    /// One label for each value of the axis' labels, in the chart's label format
    /// ([`Columns::value_format`]), none when the target does not write it: it starts its width
    /// at the label size before the labels' gap before the plot area, and its baseline lies
    /// [`LabelLines::value_baseline`] below the exact place of its value, not the place on the
    /// device of its gridline.
    fn value_labels(
        &mut self,
        chart: &Columns,
        (axis, x_axis): (&ValueAxis, Option<&ValueAxis>),
        plot: Edges<Length>,
        lines: LabelLines,
    ) -> (Vec<Item>, bool) {
        let (Some(gap), Some(down), Some(format)) = (
            lines.label_gap(),
            lines.value_baseline(),
            chart.value_format.as_ref(),
        ) else {
            return (Vec::new(), false);
        };
        let (edge, left_aligned) = if let Some(x_ax) = x_axis
            && !x_ax.crossing_at_start()
            && chart.axis_forms.value_labels == crate::chart::ValueLabels::Shown
            && let Some(axis_x) = x_ax.along((plot.left, plot.right), x_ax.crossing)
        {
            if super::y_turns_away(chart, x_ax) {
                (axis_x + gap, true)
            } else {
                (axis_x - gap, false)
            }
        } else {
            match super::vertical_value_label_side(chart) {
                super::ValueLabelSide::LeftEdge => (plot.left - gap, false),
                super::ValueLabelSide::RightEdge => (plot.right + gap, true),
                super::ValueLabelSide::Interior => {
                    let axis_x = super::value_axis_at(chart, plot, super::BarDirection::Up);
                    if super::primary_value_at_right(chart) {
                        (axis_x + gap, true)
                    } else {
                        (axis_x - gap, false)
                    }
                }
            }
        };
        let color = self.label_color(chart.value_label_fill.as_ref());
        let props = chart_props(chart, chart.value_label_size);
        let mut items = Vec::new();
        let mut drawn = 0_usize;
        let mut total = 0_usize;
        for value in axis.labels() {
            total += 1;
            if let Some(at) = axis.along((plot.bottom, plot.top), value)
                && let Some(label_items) =
                    self.value_label(&props, (format, value), color, |room| {
                        let x = if left_aligned { edge } else { edge - room };
                        Some((x, at + down))
                    })
            {
                items.extend(label_items);
                drawn += 1;
            }
        }
        (items, drawn == total)
    }

    /// Shapes one resolved data label, computes its automatic place through `auto_place`,
    /// applies any per-point manual layout, and pushes its painted items into `items`: the
    /// leader line of `leader` when the manual layout moves an upright label and the target
    /// draws one ([`Self::label_leader_items`]), the legend key in `key_fill` where the label
    /// shows it ([`LabelKey`]), and its text. An upright label keeps its text box ([`label_text_box`]) inside the chart frame `frame`
    /// ([`kept_in_frame`]). `None` when the label shows a key and `key_fill` is `None`.
    pub(super) fn push_resolved_label(
        &mut self,
        items: &mut Vec<Item>,
        (labels, point, key_fill): (&DataLabelText, &LabelPoint<'_>, Option<KeyFill<'_>>),
        (layout, frame, leader): (PointLabelLayout, Edges<Length>, Option<LabelLeader<'_>>),
        auto_place: impl FnOnce(LabelExtent, LabelLines) -> Option<(Length, Length)>,
    ) -> Option<()> {
        let label = self.shaped_label((labels, point), (frame, key_fill))?;
        let placed = auto_place(label.extent(), label.lines)?;
        let place = apply_point_layout(
            placed,
            layout,
            frame,
            (label.width(), label.line_count, label.turn),
            (labels.insets, label.lines),
            label.manual_height(),
        )?;
        let mut place = place;
        if label.turn == DataLabelTurn::None {
            let text_box = label.text_box_rect(place)?;
            let (text_box, (across, down)) = kept_in_frame(text_box, frame);
            place = (place.0 + across, place.1 + down);
            if let Some(leader) = leader.filter(|_| layout != PointLabelLayout::Automatic) {
                items.extend(self.label_leader_items(leader, text_box, CHART_BAR_LEADER_WIDTH));
            }
        }
        if let Some(box_look) = labels.box_look.as_deref()
            && let Some(rect) = label.label_box_rect(place, labels.insets)
        {
            self.push_label_box(box_look, rect, frame, items);
        }
        label.push(items, place, self.label_looks())
    }

    /// The theme's shapes and the target's quirks, with which a data label paints its box and
    /// its legend key.
    pub(super) fn label_looks(&self) -> (&ShapeTheme, &Quirks) {
        (&self.shaper.theme().shapes, &self.context.quirks)
    }

    /// The data label `labels` of the point `point`, shaped into its lines in a chart frame
    /// `frame` ([`Self::data_label_lines`]), with its legend key painted by `key_fill`
    /// ([`LabelKey::shown`]). `None` when a line cannot be shaped, or the label shows a key
    /// without a paint.
    pub(super) fn shaped_label<'a>(
        &mut self,
        (labels, point): (&DataLabelText, &LabelPoint<'_>),
        (frame, key_fill): (Edges<Length>, Option<KeyFill<'a>>),
    ) -> Option<ShapedLabel<'a>> {
        self.shaped_label_wrapped((labels, point), (frame, key_fill), None)
    }

    /// Like [`Self::shaped_label`], optionally overriding the automatic line-wrap width with
    /// `wrap_override` (used by pie `bestFit` slice-interior re-wrapping when a multi-word label
    /// does not fit inside its slice at the default fifth-of-frame width).
    pub(super) fn shaped_label_wrapped<'a>(
        &mut self,
        (labels, point): (&DataLabelText, &LabelPoint<'_>),
        (frame, key_fill): (Edges<Length>, Option<KeyFill<'a>>),
        wrap_override: Option<Length>,
    ) -> Option<ShapedLabel<'a>> {
        let props = data_label_props(labels);
        let lines = self.lines_of(&props)?;
        let color = self.label_color(labels.fill.as_ref());
        let manual_box = labels
            .manual_size
            .and_then(|size| resolve_manual_box(size, frame, labels.turn));
        let shaped = self.data_label_lines(
            &props,
            labels,
            point,
            (frame.right - frame.left, manual_box, lines),
            wrap_override,
        )?;
        let exact: Vec<_> = shaped.iter().flatten().map(|(t, _)| t.width()).collect();
        let max_width = exact.iter().copied().max()?;
        let mut exact = exact.into_iter();
        let level = |width| match labels.turn {
            DataLabelTurn::None => self.start_move(frame, width, CHART_LABEL_START_SHARE),
            DataLabelTurn::Upward | DataLabelTurn::Downward => Length::ZERO,
        };
        let shaped: Vec<_> = (shaped.into_iter())
            .map(|line| {
                let (text, own) = line?;
                let mut reached = LineDots::default();
                let text = self.boxed_steps(text, &mut reached);
                Some(BoxedLine {
                    exact: exact.next()?,
                    half: self.boxed_half(text.width(), &reached) - level(text.width()),
                    text,
                    own,
                })
            })
            .collect();
        Some(ShapedLabel {
            baseline_move: self.boxed_top(lines.single_top) - lines.single_top,
            line_count: i64::try_from(shaped.len()).ok()?,
            key: LabelKey::shown(labels, key_fill, lines)?,
            turn: labels.turn,
            insets: labels.insets,
            manual_box,
            text_align: labels.text_align,
            shaped,
            lines,
            color,
            max_width,
        })
    }

    /// The data labels of the series of a bar or column chart whose data labels show their
    /// values ([`SeriesLabels::Values`]): at the outer end of each bar for a clustered chart
    /// ([`data_label_place`]), and centered inside each bar segment for a stacked or
    /// 100%-stacked chart ([`centered_data_label_place`]), the bar's place in the plot area
    /// `plot` as [`Self::bars`] gives it before the device for bars that run in the direction
    /// `direction`. `None` when a label needs more than one face or a bar has no place.
    pub(super) fn data_labels(
        &mut self,
        chart: &Columns,
        (gap, overlap): (i64, i64),
        (axis, direction): (&ValueAxis, BarDirection),
        (plot, frame): (Edges<Length>, Edges<Length>),
    ) -> Option<Vec<Item>> {
        let clusters = Clusters::of(chart, (gap, overlap), direction.run(plot))?;
        let spans = BarSpans::of(chart)?;
        let half = clusters.thickness.div_toward_zero(2);
        let mut items = Vec::new();
        for (index, one) in (0_i64..).zip(chart.bar_series()) {
            let SeriesLabels::Values(series_labels) = &one.labels else {
                continue;
            };
            for (category, value) in (0_i64..).zip(&one.values) {
                let Some(value) = *value else {
                    continue;
                };
                let cat_idx = usize::try_from(category).ok()?;
                let Some((labels, rich_lines, layout)) =
                    resolve_point_label(series_labels, cat_idx)
                else {
                    continue;
                };
                let (first, last) = direction.part_in(
                    plot,
                    clusters.start((category, index))?,
                    clusters.thickness,
                    chart.axis_forms.is_reversed(),
                );
                let start = match direction {
                    BarDirection::Up => first,
                    BarDirection::Right => last,
                };
                let leader = series_labels.leader_lines.as_ref().and_then(|lines| {
                    bar_leader_start(
                        (axis, direction, plot),
                        (&spans, value),
                        ((first, last), (start, half)),
                    )
                    .map(|(start, bar)| LabelLeader::bar(lines, start, bar))
                });
                let key_fill = KeyFill::of_point(&one.fill, cat_idx);
                let point = LabelPoint {
                    series_name: one.name.as_deref(),
                    category_name: category_name_at(chart, cat_idx),
                    category_index: cat_idx,
                    value,
                    bubble_size: None,
                    percent: None,
                    rich_lines,
                };
                self.push_resolved_label(
                    &mut items,
                    (labels, &point, key_fill),
                    (layout, frame, leader),
                    |extent, lines| {
                        bar_data_label_place(
                            (axis, direction, plot, frame),
                            (start, half),
                            (&spans, index, category, value),
                            (labels.position, labels.turn, extent),
                            (labels.insets, lines),
                        )
                    },
                )?;
            }
        }
        Some(items)
    }

    /// The data labels of the line series of a line or combo chart whose data labels show their
    /// values ([`SeriesLabels::Values`]): placed relative to each point `(x, y)` at `ctr`, `t`,
    /// `b`, `l`, or `r` (`Default` = `r`), offset by half of `max(marker_size,
    /// CHART_LINE_DATA_LABEL_MARKER_MIN)` plus [`CHART_DATA_LABEL_GAP`].
    pub(super) fn line_data_labels(
        &mut self,
        chart: &Columns,
        looks: &[LineLook],
        (axis, secondary): (&ValueAxis, Option<&ValueAxis>),
        (plot, frame): (Edges<Length>, Edges<Length>),
    ) -> Option<Vec<Item>> {
        let stacked = stacked_line_values(chart)?;
        let offset = chart.bar_series().len();
        let mut items = Vec::new();
        for (index, (one, look)) in chart.line_series().iter().zip(looks).enumerate() {
            let SeriesLabels::Values(series_labels) = &one.labels else {
                continue;
            };
            let series_axis = super::line_axis_for(chart, index, axis, secondary);
            let clearance = line_label_clearance(look, &self.shaper.theme().shapes);
            let plotted = stacked
                .get(index)
                .map_or(one.values.as_slice(), Vec::as_slice);
            for (category, (value, place_value)) in
                (0_i64..).zip(one.values.iter().zip(plotted.iter()))
            {
                let (Some(value), Some(place_value)) = (*value, *place_value) else {
                    continue;
                };
                let cat_idx = usize::try_from(category).ok()?;
                let Some((labels, rich_lines, layout)) =
                    resolve_point_label(series_labels, cat_idx)
                else {
                    continue;
                };
                let (_, x) =
                    self.point_across(chart, Across::Bands, plot, (offset + index, category))?;
                let y = series_axis.along((plot.bottom, plot.top), place_value)?;
                let point = LabelPoint {
                    series_name: one.name.as_deref(),
                    category_name: category_name_at(chart, cat_idx),
                    category_index: cat_idx,
                    value,
                    bubble_size: None,
                    percent: None,
                    rich_lines,
                };
                let leader = series_labels
                    .leader_lines
                    .as_ref()
                    .map(|lines| LabelLeader::point(lines, Point { x, y }));
                self.push_resolved_label(
                    &mut items,
                    (labels, &point, None),
                    (layout, frame, leader),
                    |extent, lines| {
                        line_data_label_place(
                            (x, y),
                            (labels.position, labels.turn, clearance),
                            extent,
                            (labels.insets, lines),
                        )
                    },
                )?;
            }
        }
        Some(items)
    }

    /// Data labels for a scatter chart (`ChartGroup::Scatter`), placing each label relative to
    /// its `(x, y)` point using [`line_data_label_place`] and exposing the formatted X value as
    /// `category_name` when `showCatName` is enabled.
    pub(super) fn scatter_data_labels(
        &mut self,
        chart: &Columns,
        looks: &[LineLook],
        (axis, x_axis, x_values): (&ValueAxis, &ValueAxis, &[Vec<Option<Decimal>>]),
        (plot, frame): (Edges<Length>, Edges<Length>),
    ) -> Option<Vec<Item>> {
        let mut items = Vec::new();
        for (index, (one, look)) in chart.series.iter().zip(looks).enumerate() {
            let SeriesLabels::Values(series_labels) = &one.labels else {
                continue;
            };
            let Some(xs) = x_values.get(index) else {
                continue;
            };
            let clearance = line_label_clearance(look, &self.shaper.theme().shapes);
            for (pt_idx, point) in xs.iter().zip(&one.values).enumerate() {
                let (&Some(x_val), &Some(value)) = point else {
                    continue;
                };
                let Some((labels, rich_lines, layout)) = resolve_point_label(series_labels, pt_idx)
                else {
                    continue;
                };
                let x = x_axis.along_unclamped((plot.left, plot.right), x_val)?;
                let y = axis.along_unclamped((plot.bottom, plot.top), value)?;
                let x_text = crate::chart::all_digits(x_val);
                let point = LabelPoint {
                    series_name: one.name.as_deref(),
                    category_name: Some(x_text.as_str()),
                    category_index: pt_idx,
                    value,
                    bubble_size: None,
                    percent: None,
                    rich_lines,
                };
                let leader = series_labels
                    .leader_lines
                    .as_ref()
                    .map(|lines| LabelLeader::point(lines, Point { x, y }));
                self.push_resolved_label(
                    &mut items,
                    (labels, &point, None),
                    (layout, frame, leader),
                    |extent, lines| {
                        line_data_label_place(
                            (x, y),
                            (labels.position, labels.turn, clearance),
                            extent,
                            (labels.insets, lines),
                        )
                    },
                )?;
            }
        }
        Some(items)
    }

    /// Shapes one point's data label into one or more lines according to `point.rich_lines` or
    /// `labels.parts`. Both custom rich-text labels (expanding `<a:fld>` fields) and part-built
    /// labels break at `\n` and wrap each non-empty line as the target's quirk `ChartLabelWrap`
    /// says in a chart frame `frame_width` wide ([`Self::label_rows`]). Empty rich-text
    /// paragraphs produce `None` slots so they occupy one line height in vertical centering
    /// without emitting glyphs.
    pub(super) fn data_label_lines(
        &mut self,
        props: &RunProps,
        labels: &DataLabelText,
        point: &LabelPoint<'_>,
        (frame_width, manual_box, lines): (Length, Option<(Length, Length)>, LabelLines),
        wrap_override: Option<Length>,
    ) -> Option<Vec<LabelLine>> {
        let sides = labels.insets.left + labels.insets.right;
        let (wrap, rules) = self.label_breaks((frame_width, sides), manual_box, wrap_override);
        let overflow = manual_box.map(|(box_w, box_h)| {
            let inner_w = (box_w - sides).max(Length::ZERO);
            let inner_h = (box_h - labels.insets.top - labels.insets.bottom).max(Length::ZERO);
            let max_lines = if lines.single_line > Length::ZERO {
                usize::try_from((inner_h.units() / lines.single_line.units()).max(1))
                    .unwrap_or(usize::MAX)
            } else {
                usize::MAX
            };
            (inner_w, max_lines)
        });
        if let Some(rich) = point.rich_lines {
            return self.shape_rich_label_lines(
                props,
                (labels, point, rich),
                (wrap, rules),
                overflow,
            );
        }
        if labels.parts.is_value_only() && manual_box.is_none() {
            let format = labels.format_for(point.category_index);
            let whole = self.written_text(props, (format, point.value))?;
            if wrap.is_none_or(|wrap| whole.0.width() <= wrap) {
                return Some(vec![Some(whole)]);
            }
        }
        let (joined, own_color) = format_label_parts(labels, point)?;
        let mut raw_rows = Vec::new();
        for raw_line in joined.split('\n') {
            let line = raw_line.trim_end_matches('\r');
            for row in self.label_rows(props, line, (wrap, rules))? {
                raw_rows.push((!row.is_empty()).then_some((row, own_color)));
            }
        }
        self.shape_raw_label_rows(props, raw_rows, overflow)
    }

    /// The widest line of a data label whose left and right insets together are `sides`, in a chart
    /// frame `frame_width` wide, and how its lines break: a label whose room the file or the
    /// slice of a pie gives breaks at its spaces alone, and any other label also inside a word.
    fn label_breaks(
        &self,
        (frame_width, sides): (Length, Length),
        manual_box: Option<(Length, Length)>,
        wrap_override: Option<Length>,
    ) -> (Option<Length>, WrapRules) {
        let given = manual_box.map(|(box_w, _)| (box_w - sides).max(Length::ZERO));
        match given.or(wrap_override) {
            Some(room) => (Some(room), WrapRules::CATEGORY_OR_DATA),
            None => (
                decisions::chart_label_wrap(&self.context.quirks, frame_width, sides),
                WrapRules::DATA_LABEL,
            ),
        }
    }

    /// Expands, splits, wraps, and shapes the paragraphs of a custom rich-text data label.
    fn shape_rich_label_lines(
        &mut self,
        props: &RunProps,
        (labels, point, rich): (&DataLabelText, &LabelPoint<'_>, &[RichLabelParagraph]),
        (wrap, rules): (Option<Length>, WrapRules),
        overflow: Option<(Length, usize)>,
    ) -> Option<Vec<LabelLine>> {
        let mut raw_rows = Vec::with_capacity(rich.len());
        for para in rich {
            let (expanded, own_color) = expand_rich_paragraph(para, labels, point)?;
            for raw_line in expanded.split('\n') {
                let line = raw_line.trim_end_matches(['\r', ' ']);
                if line.is_empty() {
                    raw_rows.push(None);
                } else {
                    for row in self.label_rows(props, line, (wrap, rules))? {
                        raw_rows.push((!row.is_empty()).then_some((row, own_color)));
                    }
                }
            }
        }
        self.shape_raw_label_rows(props, raw_rows, overflow)
    }

    /// Shapes raw wrapped label rows into [`LabelLine`]s, applying vertical ellipsis truncation
    /// when a manual box holds fewer lines than `raw_rows`.
    fn shape_raw_label_rows(
        &mut self,
        props: &RunProps,
        mut raw_rows: Vec<Option<(String, Option<Rgb>)>>,
        overflow: Option<(Length, usize)>,
    ) -> Option<Vec<LabelLine>> {
        if let Some((inner_w, max_lines)) = overflow
            && raw_rows.len() > max_lines
        {
            raw_rows.truncate(max_lines);
            if let Some(Some((last, _))) = raw_rows.last_mut() {
                *last = self.ellipsize_label_row(props, last, inner_w);
            }
        }
        let mut shaped = Vec::with_capacity(raw_rows.len());
        for row in raw_rows {
            match row {
                None => shaped.push(None),
                Some((text, own_color)) => {
                    shaped.push(Some((self.chart_text(props, &text)?, own_color)));
                }
            }
        }
        shaped.iter().any(Option::is_some).then_some(shaped)
    }

    /// Appends `…` to `row`, trimming trailing characters if needed to fit within `max_width`.
    fn ellipsize_label_row(&mut self, props: &RunProps, row: &str, max_width: Length) -> String {
        let mut end = row.len();
        loop {
            let mut candidate = String::with_capacity(end + '\u{2026}'.len_utf8());
            candidate.push_str(row[..end].trim_end());
            candidate.push('\u{2026}');
            let fits = self
                .chart_text(props, &candidate)
                .is_some_and(|t| t.width() <= max_width);
            if fits || end == 0 {
                return candidate;
            }
            let Some((prev, _)) = row[..end].char_indices().next_back() else {
                return "\u{2026}".to_owned();
            };
            end = prev;
        }
    }

    /// The rows of one line of a data label's text: the line broken as `rules` say into rows
    /// whose width at the label's size is at most `wrap` ([`wrap_text`]), or the line itself
    /// without a width, or when `rules` break it nowhere and one of its words is wider. A blank
    /// before a word that is wider alone keeps a row of its own, which is empty.
    fn label_rows(
        &mut self,
        props: &RunProps,
        line: &str,
        (wrap, rules): (Option<Length>, WrapRules),
    ) -> Option<Vec<String>> {
        let Some(width) = wrap else {
            return Some(vec![line.to_owned()]);
        };
        let wrap = wrap_text(line, width, rules, |text| {
            if text.is_empty() {
                return Some(Length::ZERO);
            }
            Some(self.chart_text(props, text)?.width())
        })?;
        Some(match wrap {
            WrapOutcome::Lines(wrapped) if wrapped.lines.len() > 1 => {
                let rows = wrapped.lines.iter().map(|row| row.trim_end_matches(' '));
                rows.map(str::to_owned).collect()
            }
            WrapOutcome::Lines(_) | WrapOutcome::Wider => vec![line.to_owned()],
        })
    }

    /// The color of a label's text: its fill, or the theme's text color for the automatic color.
    pub(super) fn label_color(&self, fill: Option<&DrawColor>) -> Rgb {
        let theme = &self.shaper.theme().shapes;
        fill.and_then(|fill| fill.resolve(&theme.colors))
            .map_or_else(
                || theme.colors.get(SchemeSlot::Dark1).unwrap_or(Rgb::BLACK),
                |(rgb, alpha)| on_white(rgb, alpha),
            )
    }

    /// The glyph run(s) of a label's `text` in the chart's font at the label size, drawn at the
    /// size on the device ([`Self::chart_text`]); `place` gives, from its width, where the first
    /// glyph starts and the baseline, or `None` when the label is not drawn.
    pub(super) fn chart_label(
        &mut self,
        chart: &Columns,
        text: &str,
        color: Rgb,
        place: impl FnOnce(Length) -> Option<(Length, Length)>,
    ) -> Option<Vec<Item>> {
        let shaped = self.chart_text(&category_props(chart, chart.label_size), text)?;
        let (x, baseline) = place(shaped.width())?;
        let mut items = shaped.into_items(x, baseline, color)?;
        if !chart.group.is_3d() {
            self.on_writer_steps(&mut items);
        }
        Some(items)
    }

    /// [`Self::chart_label`] for an upright category label below the plot area, which stands its
    /// own top below the top of its row: a label of Arabic or Hebrew letters, whose top comes
    /// from the faces that draw it ([`ChartText::heights`]), stands lower than `place` gives by
    /// the amount by which that top passes that of `lines`, the category axis' face, or higher
    /// where it falls short ([`ChartText::category_lower`]).
    pub(super) fn category_label(
        &mut self,
        chart: &Columns,
        (text, lines): (&str, super::LabelLines),
        color: Rgb,
        place: impl FnOnce(Length) -> Option<(Length, Length)>,
    ) -> Option<Vec<Item>> {
        let shaped = self.chart_text(&category_props(chart, chart.label_size), text)?;
        let (x, baseline) = place(shaped.width())?;
        let lower = shaped.category_lower(lines, &self.device);
        let mut items = shaped.into_items(x, baseline + lower, color)?;
        if !chart.group.is_3d() {
            self.on_writer_steps(&mut items);
        }
        Some(items)
    }

    /// The label of `value` in the label format `format` in the look `props`, placed by
    /// `place` from its width and drawn in `color`, or in the color that the format's section
    /// names ([`Self::written_text`]).
    pub(super) fn value_label(
        &mut self,
        props: &RunProps,
        (format, value): (&LabelFormat, Decimal),
        color: Rgb,
        place: impl FnOnce(Length) -> Option<(Length, Length)>,
    ) -> Option<Vec<Item>> {
        let (shaped, own) = self.written_text(props, (format, value))?;
        let (x, baseline) = place(shaped.room())?;
        shaped.into_items(x, baseline, own.unwrap_or(color))
    }

    /// The text of `value` in the label format `format` in the look `props`, as
    /// [`LabelFormat::write`] writes it: its text pieces in one chart text, each blank as wide
    /// as a space, whatever its character, before the text, between its pieces or after it
    /// (its trail), with the color that the format's section names, if any. `None` when the
    /// format does not write the value, or when the text has no glyphs.
    pub(super) fn written_text(
        &mut self,
        props: &RunProps,
        (format, value): (&LabelFormat, Decimal),
    ) -> Option<(ChartText, Option<Rgb>)> {
        let written = format.write(value)?;
        let mut text: Option<ChartText> = None;
        let mut blank = Length::ZERO;
        for piece in &written.pieces {
            match piece {
                // The target leaves the room of a space for the blank of any character.
                LabelPiece::Blank(_) => blank += self.chart_text(props, " ")?.width(),
                LabelPiece::Text(own) => {
                    let mut next = self.number_text(props, own)?;
                    next.lead = blank;
                    blank = Length::ZERO;
                    text = Some(match text {
                        Some(before) => before.joined(next),
                        None => next,
                    });
                }
            }
        }
        let mut text = text?;
        text.trail = blank;
        Some((text, written.color))
    }

    /// The text `text` that a number format writes, in the look `props`. A number in Persian digits
    /// stands in its own order with what is beside it on the other side
    /// ([`order::beside_persian_numbers`]), and its separators and its percent sign take the glyphs
    /// of the Persian ones, in the face's forms for that language.
    pub(super) fn number_text(&mut self, props: &RunProps, text: &str) -> Option<ChartText> {
        if !text.chars().any(order::is_persian_digit) || order::holds_right_to_left(text) {
            return self.chart_text(props, text);
        }
        let shown = order::beside_persian_numbers(text);
        let mut shaped = self.chart_text(props, &shown)?;
        let signs = order::persian_signs(&shown);
        let fonts = self.shaper.fonts();
        let mut at = 0;
        for run in &mut shaped.runs {
            for ((id, own), advance) in run.glyphs.iter_mut().zip(&mut run.advances) {
                let sign = signs.get(at).copied().flatten();
                at += own.chars().count();
                if let Some(taken) =
                    sign.and_then(|sign| persian_glyph(fonts, (run.font, *id, *advance), sign))
                {
                    (*id, *advance) = taken;
                }
            }
        }
        Some(shaped)
    }

    /// A chart text in the look `props`, as [`Self::measured_text`] measures it. A text that
    /// holds an Arabic or Hebrew letter is measured in its pieces ([`text_pieces`]), each alone,
    /// a piece from right to left with its glyphs in the reverse of its text's order. `None`
    /// when the text has no glyphs.
    pub(super) fn chart_text(&mut self, props: &RunProps, text: &str) -> Option<ChartText> {
        if !order::holds_right_to_left(text) {
            return self.measured_text(props, text).map(|shaped| ChartText {
                heights: None,
                ..shaped
            });
        }
        let mut out: Option<ChartText> = None;
        for piece in text_pieces(self.shaper.theme(), props, text) {
            let Some(mut shaped) = self.measured_text(&piece.props, &piece.text) else {
                continue;
            };
            if piece.reversed {
                shaped.reverse();
            }
            out = Some(match out {
                Some(before) => before.joined(shaped),
                None => shaped,
            });
        }
        out
    }

    /// A chart text in the look `props` in the order of `text`: its glyphs step by their
    /// advances in their font face at the size in the markup, not at the drawn size, with the
    /// pair kerning of a kerned run at that size, grouped into contiguous runs by
    /// `(font, size)`. A part of a ligature draws nothing and takes no room: its character
    /// follows the character of the glyph before it in that glyph's text. `None` when the text
    /// has no glyphs.
    fn measured_text(&mut self, props: &RunProps, text: &str) -> Option<ChartText> {
        let mut measured = Vec::new();
        self.shaper.measure(props, text, &mut measured);
        if measured.is_empty() {
            return None;
        }
        let mut runs: Vec<ChartTextRun> = Vec::with_capacity(1);
        let mut heights: Option<TextHeights> = None;
        let mut roomy: Option<TextHeights> = None;
        let mut east_asian = false;
        for glyph in &measured {
            let face = *self.shaper.faces().get(glyph.face)?;
            heights = Some(TextHeights::of(&face).joined(heights));
            roomy = Some(TextHeights::with_east_asian_room(&face).joined(roomy));
            east_asian |= face.east_asian_side().is_some();
            let size = self.device.snap(face.size);
            if glyph.part
                && let Some(run) = runs
                    .last_mut()
                    .filter(|r| (r.font, r.size) == (face.font, size))
                && let Some((_, chars)) = run.glyphs.last_mut()
            {
                chars.push(glyph.ch);
                continue;
            }
            let per_em = i64::from(face.metrics.units_per_em.max(1));
            let units = self.shaper.font_advance(face.font, glyph.id)?;
            let steps = RunSteps {
                font: face.font,
                size,
                written: face.size,
                per_em,
            };
            let advance = if decisions::chart_boxes_on_dots(&self.context.quirks) {
                steps.counted(units, glyph.kerning)
            } else {
                steps.advance(units) + glyph.kerning
            };
            if runs
                .last()
                .is_none_or(|r| (r.font, r.size) != (face.font, size))
            {
                runs.push(ChartTextRun {
                    font: face.font,
                    size,
                    steps,
                    cell: TextHeights {
                        top: face.win_top(),
                        descent: face.win_descent(),
                    },
                    glyphs: Vec::new(),
                    advances: Vec::new(),
                });
            }
            let run = runs.last_mut()?;
            run.glyphs.push((glyph.id, glyph.ch.to_string()));
            run.advances.push(advance);
        }
        Some(ChartText {
            runs,
            lead: Length::ZERO,
            trail: Length::ZERO,
            heights,
            east_asian: roomy.filter(|_| east_asian),
        })
    }
}

/// The glyph of the Persian sign `sign` in the face's form for that language, in the place of the
/// glyph `usual` of `font`, whose advance is `advance`, and its own advance. `None` when the face
/// has no such glyph.
fn persian_glyph(
    fonts: &dyn crate::Fonts,
    (font, usual, advance): (FontId, u32, Length),
    sign: char,
) -> Option<(u32, Length)> {
    let glyph = fonts.glyph(font, sign)?;
    let glyph = fonts.persian_form(font, glyph).unwrap_or(glyph);
    let width = |id| fonts.advance(font, id).filter(|width| *width > 0);
    let advance = advance
        .checked_mul(i64::from(width(glyph)?))?
        .div_toward_zero(i64::from(width(usual)?));
    Some((glyph, advance))
}

/// Clearance from a line point's center to its data label's text box: half of the marker size
/// (floored at [`CHART_LINE_DATA_LABEL_MARKER_MIN`]) plus [`CHART_DATA_LABEL_GAP`].
fn line_label_clearance(look: &LineLook, theme: &f_office_drawingml::theme::ShapeTheme) -> Length {
    let diameter = look
        .marker
        .as_ref()
        .and_then(|marker| marker_size(marker, theme))
        .unwrap_or(Length::ZERO)
        .max(CHART_LINE_DATA_LABEL_MARKER_MIN);
    diameter.div_toward_zero(2) + CHART_DATA_LABEL_GAP
}

/// A piece of a chart text in the look in which the layout measures it ([`text_pieces`]).
pub(super) struct TextPiece<'p> {
    /// The look of the piece.
    pub(super) props: Cow<'p, RunProps>,
    /// The text of the piece, with its brackets mirrored when it reads from right to left.
    pub(super) text: String,
    /// Whether the piece reads from right to left, so that its glyphs stand in the reverse of
    /// its text's order.
    reversed: bool,
}

/// The pieces in which the layout measures the chart text `text` in the look `props`, with
/// `theme`: the whole text when it holds no Arabic or Hebrew letter, else the pieces of the
/// chart text order ([`order::pieces`]), a piece from right to left with its brackets mirrored,
/// and a piece of complex script text in the complex script face of its script
/// ([`complex_props`]).
pub(super) fn text_pieces<'p>(
    theme: &Theme,
    props: &'p RunProps,
    text: &str,
) -> Vec<TextPiece<'p>> {
    if !order::holds_right_to_left(text) {
        return vec![TextPiece {
            props: Cow::Borrowed(props),
            text: text.to_owned(),
            reversed: false,
        }];
    }
    order::pieces(text, props.lang.as_deref())
        .into_iter()
        .filter_map(|piece| {
            let part = text.get(piece.range.clone())?;
            Some(TextPiece {
                props: match piece.complex {
                    Some(script) => Cow::Owned(complex_props(theme, props, script)),
                    None => Cow::Borrowed(props),
                },
                text: if piece.reversed {
                    part.chars().map(crate::text::mirror).collect()
                } else {
                    part.to_owned()
                },
                reversed: piece.reversed,
            })
        })
        .collect()
}

/// The look `props` of chart text for its complex script text of `script`: every character in
/// the complex script face of `theme` ([`complex_face`]), at the run's size, bold and italic.
fn complex_props(theme: &Theme, props: &RunProps, script: LetterScript) -> RunProps {
    let face = complex_face(
        theme,
        props.font_cs.as_deref(),
        props.lang.as_deref(),
        script,
    );
    RunProps {
        font_cs: Some(Box::new(FontRef::Name(face))),
        complex: Some(true),
        size_cs: props.size,
        bold_cs: props.bold,
        italic_cs: props.italic,
        ..props.clone()
    }
}

/// The looks of the data labels of the series of `chart` with the texts that the layout
/// measures in them, for [`super::chart_text_looks`]: the label that each point of a series
/// shows ([`resolve_point_label`]) in its look ([`data_label_props`]) with its texts
/// ([`point_label_texts`]), its percent as a pie's labels write it ([`SlicePercents`]).
pub(super) fn data_label_looks(chart: &Columns, visit: &mut dyn FnMut(&RunProps, Option<&str>)) {
    for (ser_idx, series) in chart.series.iter().enumerate() {
        let SeriesLabels::Values(series_labels) = &series.labels else {
            continue;
        };
        let percents = SlicePercents::of(series, series_labels);
        for (idx, value) in series.values.iter().enumerate() {
            let Some(value) = *value else {
                continue;
            };
            let Some((labels, rich_lines, _)) = resolve_point_label(series_labels, idx) else {
                continue;
            };
            let modes = (&labels.parts.percent, &series_labels.parts.percent);
            let bubble_size = match &chart.group {
                crate::chart::ChartGroup::Bubble(b) => b
                    .sizes
                    .get(ser_idx)
                    .and_then(|s| s.get(idx))
                    .copied()
                    .flatten(),
                _ => None,
            };
            let point = LabelPoint {
                series_name: series.name.as_deref(),
                category_name: category_name_at(chart, idx),
                category_index: idx,
                value,
                bubble_size,
                percent: percents.at(modes, (&series.values, idx)).ok().flatten(),
                rich_lines,
            };
            let props = data_label_props(labels);
            visit(&props, None);
            for text in point_label_texts(labels, &point) {
                visit(&props, Some(&text));
            }
        }
    }
}

/// The texts of the data label of `point` in the labels `labels` before the layout breaks
/// them into lines: each paragraph of its custom rich text ([`expand_rich_paragraph`]), else
/// its value alone in its number format, or its parts joined ([`format_label_parts`]).
pub(super) fn point_label_texts(labels: &DataLabelText, point: &LabelPoint<'_>) -> Vec<String> {
    if let Some(rich) = point.rich_lines {
        return rich
            .iter()
            .filter_map(|para| expand_rich_paragraph(para, labels, point))
            .map(|(text, _)| text)
            .collect();
    }
    let written = if labels.parts.is_value_only() {
        written_plain_text(labels.format_for(point.category_index), point.value)
    } else {
        format_label_parts(labels, point)
    };
    written.map(|(text, _)| text).into_iter().collect()
}

/// Context of one data point used to build multi-part or custom rich-text data label lines.
pub(super) struct LabelPoint<'a> {
    pub(super) series_name: Option<&'a str>,
    pub(super) category_name: Option<&'a str>,
    pub(super) category_index: usize,
    pub(super) value: Decimal,
    pub(super) bubble_size: Option<Decimal>,
    pub(super) percent: Option<String>,
    pub(super) rich_lines: Option<&'a [RichLabelParagraph]>,
}

/// Resolves the effective label specification, optional rich-text paragraphs, and manual layout
/// for point `index`, returning `None` if this point's label is deleted or hidden.
pub(super) fn resolve_point_label(
    labels: &DataLabelText,
    index: usize,
) -> Option<(
    &DataLabelText,
    Option<&[RichLabelParagraph]>,
    PointLabelLayout,
)> {
    if let Some((_, over)) = labels.point_overrides.iter().find(|(i, _)| *i == index) {
        return match over {
            PointLabelOverride::Deleted => None,
            PointLabelOverride::Custom(spec) => {
                Some((&spec.label, spec.rich_lines.as_deref(), spec.layout))
            }
        };
    }
    labels
        .show_default
        .then_some((labels, None, PointLabelLayout::Automatic))
}

/// Applies a per-point manual layout (`Offset` or `Edge`) in chart-frame fractions to the
/// automatic text anchor `placed`.
pub(super) fn apply_point_layout(
    placed: (Length, Length),
    layout: PointLabelLayout,
    frame: Edges<Length>,
    (width, line_count, turn): (Length, i64, DataLabelTurn),
    (insets, lines): (Edges<Length>, LabelLines),
    manual_height: Option<Length>,
) -> Option<(Length, Length)> {
    let frame_w = frame.right - frame.left;
    let frame_h = frame.bottom - frame.top;
    match layout {
        PointLabelLayout::Automatic => Some(placed),
        PointLabelLayout::Offset { dx, dy } => Some((
            placed.0 + share(frame_w, dx, ONE)?,
            placed.1 + share(frame_h, dy, ONE)?,
        )),
        PointLabelLayout::Edge { x, y } => {
            let box_size = label_box_size_with_manual(
                (width, line_count),
                (insets, lines),
                turn,
                manual_height,
            )?;
            let top_left = (
                frame.left + share(frame_w, x, ONE)?,
                frame.top + share(frame_h, y, ONE)?,
            );
            Some(turned_box_origin(
                top_left,
                box_size,
                (width, insets, lines),
                turn,
            ))
        }
    }
}

/// Resolves an upright manual box size (`c15:layout`) into screen-space `(box_w, box_h)`.
fn resolve_manual_box(
    size: PointLabelSize,
    frame: Edges<Length>,
    turn: DataLabelTurn,
) -> Option<(Length, Length)> {
    if turn != DataLabelTurn::None {
        return None;
    }
    let box_w = share(frame.right - frame.left, size.width, ONE)?;
    let box_h = share(frame.bottom - frame.top, size.height, ONE)?;
    Some((box_w, box_h))
}

/// Dimensions of a shaped data label used by automatic placement helpers.
#[derive(Clone, Copy)]
pub(super) struct LabelExtent {
    /// Total slot width (`key.width() + inner_width`), matching `width` when auto-sized.
    pub(super) width: Length,
    /// Number of text lines.
    pub(super) line_count: i64,
    /// Explicit manual box height (`c15:layout`) for upright labels, if any.
    pub(super) manual_height: Option<Length>,
}

/// The box `text_box` of a data label moved the least way that keeps it inside the chart
/// frame `frame`, its left and top sides first when it is wider or taller than the frame, and
/// the `(across, down)` shift that takes a place of the label along.
pub(super) fn kept_in_frame(
    text_box: Edges<Length>,
    frame: Edges<Length>,
) -> (Edges<Length>, (Length, Length)) {
    let (width, height) = (
        text_box.right - text_box.left,
        text_box.bottom - text_box.top,
    );
    let left = text_box.left.min(frame.right - width).max(frame.left);
    let top = text_box.top.min(frame.bottom - height).max(frame.top);
    let shift = (left - text_box.left, top - text_box.top);
    (
        Edges {
            left,
            top,
            right: left + width,
            bottom: top + height,
        },
        shift,
    )
}

/// Returns the cached category name at `index`, if present.
pub(super) fn category_name_at(chart: &Columns, index: usize) -> Option<&str> {
    chart
        .category_names
        .as_deref()
        .and_then(|names| names.get(index))
        .map(String::as_str)
}

/// Formats `value` through `format` into a plain string (each blank as one space) and its
/// optional section color.
pub(super) fn written_plain_text(
    format: &LabelFormat,
    value: Decimal,
) -> Option<(String, Option<Rgb>)> {
    let written = format.write(value)?;
    let mut text = String::new();
    for piece in &written.pieces {
        match piece {
            LabelPiece::Blank(_) => text.push(' '),
            LabelPiece::Text(part) => text.push_str(part),
        }
    }
    Some((text, written.color))
}

/// Joins the enabled label parts for `point` in OOXML order (`serName`, `catName`, `val`,
/// `percent`) using `labels.parts.effective_separator()`.
pub(super) fn format_label_parts(
    labels: &DataLabelText,
    point: &LabelPoint<'_>,
) -> Option<(String, Option<Rgb>)> {
    let parts_cfg = &labels.parts;
    let mut pieces = Vec::new();
    let mut own_color = None;
    if parts_cfg.show_ser_name {
        pieces.push(point.series_name?.to_owned());
    }
    if parts_cfg.show_cat_name {
        let cat = point
            .category_name
            .map_or_else(|| (point.category_index + 1).to_string(), str::to_owned);
        pieces.push(cat);
    }
    if parts_cfg.show_val {
        let (val_text, color) =
            written_plain_text(labels.format_for(point.category_index), point.value)?;
        own_color = color;
        pieces.push(val_text);
    }
    if parts_cfg.bubble_size == crate::chart::BubbleSizeMode::Shown
        && let Some(sz) = point.bubble_size
    {
        let (sz_text, _) = written_plain_text(labels.format_for(point.category_index), sz)?;
        pieces.push(sz_text);
    }
    if parts_cfg.percent.is_shown() {
        pieces.push(point.percent.clone()?);
    }
    (!pieces.is_empty()).then(|| (pieces.join(parts_cfg.effective_separator()), own_color))
}

/// Expands one custom rich-text paragraph `para` for `point`, substituting dynamic `<a:fld>`
/// parts (`VALUE`, `CATEGORYNAME`, `PERCENTAGE`, `SERIESNAME`) alongside literal text runs.
fn expand_rich_paragraph(
    para: &RichLabelParagraph,
    labels: &DataLabelText,
    point: &LabelPoint<'_>,
) -> Option<(String, Option<Rgb>)> {
    let mut text = String::new();
    let mut own_color = None;
    for part in &para.parts {
        match part {
            RichLabelPart::Text(literal) => text.push_str(literal),
            RichLabelPart::Value => {
                let (val_text, color) =
                    written_plain_text(labels.format_for(point.category_index), point.value)?;
                own_color = color;
                text.push_str(&val_text);
            }
            RichLabelPart::CategoryName => {
                if let Some(cat) = point.category_name {
                    text.push_str(cat);
                } else {
                    text.push_str(&(point.category_index + 1).to_string());
                }
            }
            RichLabelPart::Percentage => text.push_str(point.percent.as_deref()?),
            RichLabelPart::SeriesName => text.push_str(point.series_name?),
        }
    }
    Some((text, own_color))
}

/// One shaped line of a data label (or `None` for an empty paragraph line that occupies vertical
/// height without emitting glyphs), paired with its optional format-section color.
pub(super) type LabelLine = Option<(ChartText, Option<Rgb>)>;

/// Where a line of an upright data label reaches across, from the left side of the label's line:
/// from its left side to its right side, or `None` for an empty line
/// ([`ShapedLabel::line_spans`]).
pub(super) type LineSpan = Option<(Length, Length)>;

/// A line of a data label as it is drawn.
struct BoxedLine {
    /// The text with the steps that the target draws.
    text: ChartText,
    /// Its own color, where it has one.
    own: Option<Rgb>,
    /// Its width by the exact advances.
    exact: Length,
    /// How far a centered line starts before its middle.
    half: Length,
}

/// A data label's text shaped into its lines, with the lines of its face, its color, its widest
/// line, its legend key, its text alignment, its optional manual box size, and its quarter-turn
/// orientation ([`Layout::shaped_label`]).
pub(super) struct ShapedLabel<'a> {
    /// Each line, or `None` for an empty paragraph line.
    shaped: Vec<Option<BoxedLine>>,
    /// How far the baselines lie below the places that the exact top of the face's single line
    /// gives.
    baseline_move: Length,
    /// The lines of the label's face.
    pub(super) lines: LabelLines,
    /// The color of a line without its own.
    color: Rgb,
    /// The width of the widest line by its exact advances, which places the label's box.
    max_width: Length,
    /// The number of lines.
    pub(super) line_count: i64,
    /// The legend key left of the text.
    key: LabelKey<'a>,
    /// Quarter-turn orientation of the label's text box.
    pub(super) turn: DataLabelTurn,
    /// Text box insets.
    insets: Edges<Length>,
    /// Explicit upright manual box `(box_w, box_h)` from `c15:layout`, if any.
    manual_box: Option<(Length, Length)>,
    /// Text anchoring and horizontal paragraph alignment.
    text_align: DataLabelTextAlign,
}

impl ShapedLabel<'_> {
    /// Inner text-area width: `box_w - lIns - rIns` for a manually sized box, else `max_width`.
    fn inner_width(&self) -> Length {
        self.manual_box.map_or(self.max_width, |(box_w, _)| {
            (box_w - self.insets.left - self.insets.right).max(Length::ZERO)
        })
    }

    /// The width of the label's slot: its key's plus its inner text-area width.
    pub(super) fn width(&self) -> Length {
        self.key.width() + self.inner_width()
    }

    /// The widest shaped text line (excluding legend key and insets).
    pub(super) const fn text_width(&self) -> Length {
        self.max_width
    }

    /// The explicit manual height of an upright resized box, if any.
    pub(super) fn manual_height(&self) -> Option<Length> {
        self.manual_box.map(|(_, box_h)| box_h)
    }

    /// The explicit manual `(outer_w, box_h)` of an upright resized box (including key width), if any.
    pub(super) fn manual_outer_size(&self) -> Option<(Length, Length)> {
        self.manual_box
            .map(|(box_w, box_h)| (self.key.width() + box_w, box_h))
    }

    /// Placement extent passed to automatic placement functions.
    pub(super) fn extent(&self) -> LabelExtent {
        LabelExtent {
            width: self.width(),
            line_count: self.line_count,
            manual_height: self.manual_height(),
        }
    }

    /// Horizontal offset of a line of width `line_width` inside the inner text area.
    fn line_x_offset(&self, line_width: Length) -> Length {
        let inner_w = self.inner_width();
        if self.text_align.anchor_center {
            let block_left = (inner_w - self.max_width).div_toward_zero(2);
            match self.text_align.horizontal {
                DataLabelAlign::Left => block_left,
                DataLabelAlign::Center => {
                    block_left + (self.max_width - line_width).div_toward_zero(2)
                }
                DataLabelAlign::Right => block_left + (self.max_width - line_width),
            }
        } else {
            match self.text_align.horizontal {
                DataLabelAlign::Left => Length::ZERO,
                DataLabelAlign::Center => (inner_w - line_width).div_toward_zero(2),
                DataLabelAlign::Right => inner_w - line_width,
            }
        }
    }

    /// Where the drawn text of the line `line` starts inside the inner text area: a centered line
    /// half its steps before the middle of its place by the exact advances.
    fn line_start(&self, line: &BoxedLine) -> Length {
        match self.text_align.horizontal {
            DataLabelAlign::Center => {
                self.line_x_offset(line.exact) + line.exact.div_toward_zero(2) - line.half
            }
            DataLabelAlign::Left | DataLabelAlign::Right => self.line_x_offset(line.text.width()),
        }
    }

    /// Vertical shift from the box's top-anchored baseline (`place.1`) to the first line's
    /// baseline, applying `a:bodyPr/@anchor` inside a manually sized box.
    pub(super) fn vertical_text_offset(&self) -> Option<Length> {
        let Some((_, box_h)) = self.manual_box else {
            return Some(Length::ZERO);
        };
        let inner_h = (box_h - self.insets.top - self.insets.bottom).max(Length::ZERO);
        let text_h = self.lines.single_line.checked_mul(self.line_count)?;
        Some(match self.text_align.vertical {
            DataLabelAnchor::Top => Length::ZERO,
            DataLabelAnchor::Center => (inner_h - text_h).div_toward_zero(2),
            DataLabelAnchor::Bottom => inner_h - text_h,
        })
    }

    /// Where each line of the upright label reaches across, from the left side of the label's
    /// slot ([`Self::width`]): from its text's left side to its right side, as [`Self::push`]
    /// places it, the first line from the key's left side when the label has a key; `None` for an
    /// empty line.
    pub(super) fn line_spans(&self) -> Vec<LineSpan> {
        let key = self.key.width();
        (0..)
            .zip(&self.shaped)
            .map(|(idx, slot)| {
                let line = slot.as_ref()?;
                let left = key + self.line_x_offset(line.exact);
                let start = if idx == 0 && key > Length::ZERO {
                    Length::ZERO
                } else {
                    left
                };
                Some((start, left + line.exact))
            })
            .collect()
    }

    /// The full outer text box of an upright label (including any legend key), used for frame
    /// clamping and bar/line leader attachment.
    pub(super) fn text_box_rect(&self, place: (Length, Length)) -> Option<Edges<Length>> {
        if let Some((box_w, box_h)) = self.manual_box {
            let left = place.0 - self.insets.left;
            let top = place.1 - self.insets.top - self.lines.single_top;
            return Some(Edges {
                left,
                top,
                right: left + self.key.width() + box_w,
                bottom: top + box_h,
            });
        }
        label_text_box(
            place,
            (self.width(), self.line_count),
            (self.insets, self.lines),
        )
    }

    /// The screen-space rectangle of the label's painted shape box around its text (excluding any
    /// legend key, which stands to the left of the box), using the manual `(box_w, box_h)` when
    /// present or the win line height `lines.line` and `insets` otherwise.
    pub(super) fn label_box_rect(
        &self,
        place: (Length, Length),
        insets: Edges<Length>,
    ) -> Option<Edges<Length>> {
        if let Some((box_w, box_h)) = self.manual_box {
            let left = place.0 + self.key.width() - insets.left;
            let top = place.1 - insets.top - self.lines.single_top;
            return Some(Edges {
                left,
                top,
                right: left + box_w,
                bottom: top + box_h,
            });
        }
        let win_lines = LabelLines {
            single_line: self.lines.line,
            single_top: self.lines.top,
            ..self.lines
        };
        let (box_w, box_h) = label_box_size(
            (self.max_width, self.line_count),
            (insets, win_lines),
            self.turn,
        )?;
        let origin = match self.turn {
            DataLabelTurn::None => (place.0 + self.key.width(), place.1),
            DataLabelTurn::Upward | DataLabelTurn::Downward => place,
        };
        let (left, top) = turned_box_top_left(
            origin,
            (box_w, box_h),
            (self.max_width, insets, win_lines),
            self.turn,
        );
        Some(Edges {
            left,
            top,
            right: left + box_w,
            bottom: top + box_h,
        })
    }

    /// Appends the key and the lines of the label, painted against `theme` as the target paints
    /// a color (`quirks`), placed at `place`.
    pub(super) fn push(
        self,
        items: &mut Vec<Item>,
        place: (Length, Length),
        looks: (&ShapeTheme, &Quirks),
    ) -> Option<()> {
        if self.turn != DataLabelTurn::None {
            return push_turned_label_lines(
                items,
                self.shaped,
                place,
                (self.max_width, self.lines, self.turn, self.baseline_move),
                (self.color, self.key),
            );
        }
        let dy = self.vertical_text_offset()?;
        let x_offsets: Vec<Option<Length>> = self
            .shaped
            .iter()
            .map(|slot| slot.as_ref().map(|line| self.line_start(line)))
            .collect();
        self.key.push(items, place, (self.lines, looks))?;
        let text_x = place.0 + self.key.width();
        let first_baseline = place.1 + dy + self.baseline_move;
        for (line_idx, (slot, x_off)) in (0_i64..).zip(self.shaped.into_iter().zip(x_offsets)) {
            let (Some(BoxedLine { text, own, .. }), Some(x_off)) = (slot, x_off) else {
                continue;
            };
            let baseline = first_baseline + self.lines.single_line.checked_mul(line_idx)?;
            text.push_items(text_x + x_off, baseline, own.unwrap_or(self.color), items)?;
        }
        Some(())
    }
}

/// Emits one rotated glyph run per non-empty line of a `-90°` (`Upward`) or `+90°` (`Downward`)
/// data label anchored at `place = (first_baseline_x, start_y)`. Returns `None` if a rotated label
/// also requests a legend key.
fn push_turned_label_lines(
    items: &mut Vec<Item>,
    shaped: Vec<Option<BoxedLine>>,
    (first_x, start_y): (Length, Length),
    (max_width, lines, turn, baseline_move): (Length, LabelLines, DataLabelTurn, Length),
    (color, key): (Rgb, LabelKey<'_>),
) -> Option<()> {
    if !matches!(key.fill, KeyFill::None) {
        return None;
    }
    let (glyph_turn, along_sign, across_sign) = match turn {
        DataLabelTurn::Upward => (categories::UPWARD, -1_i64, 1_i64),
        DataLabelTurn::Downward => (categories::DOWNWARD, 1_i64, -1_i64),
        DataLabelTurn::None => return None,
    };
    for (line_idx, slot) in (0_i64..).zip(shaped) {
        let Some(BoxedLine {
            text, own, half, ..
        }) = slot
        else {
            continue;
        };
        let x = first_x
            + baseline_move.checked_mul(across_sign)?
            + lines
                .single_line
                .checked_mul(line_idx.checked_mul(across_sign)?)?;
        let center_shift = (max_width.div_toward_zero(2) - half).checked_mul(along_sign)?;
        let y = start_y + center_shift;
        text.push_turned_items(
            (x, y),
            (glyph_turn, own.unwrap_or(color)),
            |reached| Some((Length::ZERO, reached.checked_mul(along_sign)?)),
            items,
        )?;
    }
    Some(())
}

/// Screen-space `(box_w, box_h)` of a data label's text box, using `manual_height` for an upright
/// box when set.
pub(super) fn label_box_size_with_manual(
    (width, line_count): (Length, i64),
    (insets, lines): (Edges<Length>, LabelLines),
    turn: DataLabelTurn,
    manual_height: Option<Length>,
) -> Option<(Length, Length)> {
    let (box_w, auto_h) = label_box_size((width, line_count), (insets, lines), turn)?;
    let box_h = match (turn, manual_height) {
        (DataLabelTurn::None, Some(h)) => h,
        _ => auto_h,
    };
    Some((box_w, box_h))
}

/// Screen-space `(box_w, box_h)` of a data label's text box around text of width `width` and
/// `line_count` lines with insets `insets`: unrotated `(along, across)` for upright text, swapped
/// `(across, along)` for quarter-turned (`Upward` / `Downward`) text.
pub(super) fn label_box_size(
    (width, line_count): (Length, i64),
    (insets, lines): (Edges<Length>, LabelLines),
    turn: DataLabelTurn,
) -> Option<(Length, Length)> {
    let along = insets.left + width + insets.right;
    let across = insets.top + lines.single_line.checked_mul(line_count)? + insets.bottom;
    Some(match turn {
        DataLabelTurn::None => (along, across),
        DataLabelTurn::Upward | DataLabelTurn::Downward => (across, along),
    })
}

/// First-line text origin inside a screen-space text box whose top-left corner is `(box_left,
/// box_top)` and whose size is `(box_w, box_h)`:
/// - `None`: `(box_left + insets.left, box_top + insets.top + lines.single_top)`
/// - `Upward` (`-90°`): local `+y` points right and text starts at the bottom inset (`insets.left`),
///   giving `(box_left + insets.top + lines.single_top, box_top + insets.right + width)`.
/// - `Downward` (`+90°`): local `+y` points left and text starts at the top inset (`insets.left`),
///   giving `(box_left + box_w - insets.top - lines.single_top, box_top + insets.left)`.
pub(super) fn turned_box_origin(
    (box_left, box_top): (Length, Length),
    (box_w, _box_h): (Length, Length),
    (width, insets, lines): (Length, Edges<Length>, LabelLines),
    turn: DataLabelTurn,
) -> (Length, Length) {
    match turn {
        DataLabelTurn::None => (
            box_left + insets.left,
            box_top + insets.top + lines.single_top,
        ),
        DataLabelTurn::Upward => (
            box_left + insets.top + lines.single_top,
            box_top + insets.right + width,
        ),
        DataLabelTurn::Downward => (
            box_left + box_w - insets.top - lines.single_top,
            box_top + insets.left,
        ),
    }
}

/// Recovers the screen-space top-left `(box_left, box_top)` of a text box of `(box_w, box_h)` from
/// its first-line text origin `origin` (inverse of [`turned_box_origin`]).
pub(super) fn turned_box_top_left(
    (origin_x, origin_y): (Length, Length),
    (box_w, _box_h): (Length, Length),
    (width, insets, lines): (Length, Edges<Length>, LabelLines),
    turn: DataLabelTurn,
) -> (Length, Length) {
    match turn {
        DataLabelTurn::None => (
            origin_x - insets.left,
            origin_y - insets.top - lines.single_top,
        ),
        DataLabelTurn::Upward => (
            origin_x - insets.top - lines.single_top,
            origin_y - insets.right - width,
        ),
        DataLabelTurn::Downward => (
            origin_x - box_w + insets.top + lines.single_top,
            origin_y - insets.left,
        ),
    }
}

/// Places a data label centered on `(x, y)` inside its `insets` text box.
pub(super) fn centered_label_place(
    (x, y): (Length, Length),
    (extent, turn): (LabelExtent, DataLabelTurn),
    (insets, lines): (Edges<Length>, LabelLines),
) -> Option<(Length, Length)> {
    let (box_w, box_h) = label_box_size_with_manual(
        (extent.width, extent.line_count),
        (insets, lines),
        turn,
        extent.manual_height,
    )?;
    let top_left = (x - box_w.div_toward_zero(2), y - box_h.div_toward_zero(2));
    Some(turned_box_origin(
        top_left,
        (box_w, box_h),
        (extent.width, insets, lines),
        turn,
    ))
}

/// Places one line point's data label relative to `(x, y)` at `position` (`Default` = `Right`).
pub(super) fn line_data_label_place(
    (x, y): (Length, Length),
    (position, turn, clearance): (DataLabelPosition, DataLabelTurn, Length),
    extent: LabelExtent,
    (insets, lines): (Edges<Length>, LabelLines),
) -> Option<(Length, Length)> {
    if turn != DataLabelTurn::None {
        return turned_line_data_label_place(
            (x, y),
            (position, turn, clearance),
            (extent.width, extent.line_count),
            (insets, lines),
        );
    }
    let (center_x, center_y) = centered_label_place((x, y), (extent, turn), (insets, lines))?;
    let extra_height = lines.single_line.checked_mul(extent.line_count - 1)?;
    let top_y = match extent.manual_height {
        Some(box_h) => y - clearance - box_h + insets.top + lines.single_top,
        None => y - clearance - insets.top - (lines.line - lines.top) - extra_height,
    };
    let place = match position {
        DataLabelPosition::Center => (center_x, center_y),
        DataLabelPosition::Right | DataLabelPosition::Default => {
            (x + clearance + insets.left, center_y)
        }
        DataLabelPosition::Left => (x - clearance - insets.right - extent.width, center_y),
        DataLabelPosition::Top => (center_x, top_y),
        DataLabelPosition::Bottom => (center_x, y + clearance + insets.top + lines.single_top),
        _ => return None,
    };
    Some(place)
}

/// Places a quarter-turned line data label relative to `(x, y)` using its swapped screen-space box.
fn turned_line_data_label_place(
    (x, y): (Length, Length),
    (position, turn, clearance): (DataLabelPosition, DataLabelTurn, Length),
    (width, line_count): (Length, i64),
    (insets, lines): (Edges<Length>, LabelLines),
) -> Option<(Length, Length)> {
    let (box_w, box_h) = label_box_size((width, line_count), (insets, lines), turn)?;
    let top_left = match position {
        DataLabelPosition::Center => (x - box_w.div_toward_zero(2), y - box_h.div_toward_zero(2)),
        DataLabelPosition::Right | DataLabelPosition::Default => {
            (x + clearance, y - box_h.div_toward_zero(2))
        }
        DataLabelPosition::Left => (x - clearance - box_w, y - box_h.div_toward_zero(2)),
        DataLabelPosition::Top => (x - box_w.div_toward_zero(2), y - clearance - box_h),
        DataLabelPosition::Bottom => (x - box_w.div_toward_zero(2), y + clearance),
        _ => return None,
    };
    Some(turned_box_origin(
        top_left,
        (box_w, box_h),
        (width, insets, lines),
        turn,
    ))
}

/// Where the leader line of a moved data label of a clustered bar starts, and the bar's box: the
/// middle of the outer end of the bar that runs in the direction `direction` from the value
/// axis' crossing to `value` on the axis `axis` in the plot area `plot`, across the edges
/// `(first, last)` of its run, which start at `start` and are twice `half` thick as
/// [`data_label_place`] takes them. `None` for a stacked bar, whose line these rules do not
/// start, or when a value has no place.
fn bar_leader_start(
    (axis, direction, plot): (&ValueAxis, BarDirection, Edges<Length>),
    (spans, value): (&BarSpans, Decimal),
    ((first, last), (start, half)): ((Length, Length), (Length, Length)),
) -> Option<(Point, Edges<Length>)> {
    let BarSpans::Clustered = spans else {
        return None;
    };
    let span = direction.values(plot);
    let from = axis.along(span, axis.crossing)?;
    let to = axis.along(span, value)?;
    let (low, high) = (from.min(to), from.max(to));
    Some(match direction {
        BarDirection::Up => (
            Point {
                x: start + half,
                y: to,
            },
            Edges {
                left: first,
                top: low,
                right: last,
                bottom: high,
            },
        ),
        BarDirection::Right => (
            Point {
                x: to,
                y: start - half,
            },
            Edges {
                left: low,
                top: first,
                right: high,
                bottom: last,
            },
        ),
    })
}

/// Resolves the `(from, to, position)` endpoints and effective label position of one bar.
fn resolve_bar_label_span(
    axis: &ValueAxis,
    (spans, series, category, value): (&BarSpans, i64, i64, Decimal),
    position: DataLabelPosition,
) -> Option<(Decimal, Decimal, DataLabelPosition)> {
    match spans {
        BarSpans::Clustered => {
            let resolved = if position == DataLabelPosition::Default {
                DataLabelPosition::OutsideEnd
            } else {
                position
            };
            Some((axis.crossing, value, resolved))
        }
        BarSpans::Stacked(segments) => {
            let (from, to) = segments.get(series, category)?;
            let resolved = if position == DataLabelPosition::Default {
                DataLabelPosition::Center
            } else {
                position
            };
            Some((from, to, resolved))
        }
    }
}

/// Places one bar's data label at `position` (`Default` resolves to `OutsideEnd` for clustered
/// bars and `Center` for stacked/100%-stacked bars).
fn bar_data_label_place(
    (axis, direction, plot, frame): (&ValueAxis, BarDirection, Edges<Length>, Edges<Length>),
    bar_run: (Length, Length),
    (spans, series, category, value): (&BarSpans, i64, i64, Decimal),
    (position, turn, extent): (DataLabelPosition, DataLabelTurn, LabelExtent),
    box_look: (Edges<Length>, LabelLines),
) -> Option<(Length, Length)> {
    let (from, to, resolved) =
        resolve_bar_label_span(axis, (spans, series, category, value), position)?;
    let span = direction.values(plot);
    let from_px = axis.along(span, from)?;
    let to_px = axis.along(span, to)?;
    let beyond = (to >= from) ^ axis.reversed;
    let place = match resolved {
        DataLabelPosition::OutsideEnd => data_label_place(
            direction,
            bar_run,
            (to_px, beyond, frame),
            (extent, turn),
            box_look,
        )?,
        DataLabelPosition::InsideEnd => data_label_place(
            direction,
            bar_run,
            (to_px, !beyond, frame),
            (extent, turn),
            box_look,
        )?,
        DataLabelPosition::InsideBase => data_label_place(
            direction,
            bar_run,
            (from_px, beyond, frame),
            (extent, turn),
            box_look,
        )?,
        DataLabelPosition::Center => {
            let value_mid = from_px + (to_px - from_px).div_toward_zero(2);
            centered_data_label_place(direction, bar_run, value_mid, (extent, turn), box_look)?
        }
        _ => return None,
    };
    clamp_clustered_inside((spans, resolved), (direction, beyond), place, || {
        data_label_place(
            direction,
            bar_run,
            (from_px, beyond, frame),
            (extent, turn),
            box_look,
        )
    })
}

/// Clamps a clustered bar's `InsideEnd` or `Center` data label so it never crosses closer to (or
/// past) the bar's base than the corresponding `InsideBase` place along the value axis.
fn clamp_clustered_inside(
    (spans, resolved): (&BarSpans, DataLabelPosition),
    (direction, beyond): (BarDirection, bool),
    place: (Length, Length),
    in_base: impl FnOnce() -> Option<(Length, Length)>,
) -> Option<(Length, Length)> {
    if !matches!(spans, BarSpans::Clustered)
        || !matches!(
            resolved,
            DataLabelPosition::InsideEnd | DataLabelPosition::Center
        )
    {
        return Some(place);
    }
    let base = in_base()?;
    Some(match (direction, beyond) {
        (BarDirection::Up, true) => (place.0, place.1.min(base.1)),
        (BarDirection::Up, false) => (place.0, place.1.max(base.1)),
        (BarDirection::Right, true) => (place.0.max(base.0), place.1),
        (BarDirection::Right, false) => (place.0.min(base.0), place.1),
    })
}

/// Where the text of a stacked bar segment's centered data label (`ctr` or default) starts and
/// where its baseline lies: the text box of `insets` around `width` and `lines.single_line` is
/// centered horizontally and vertically on the segment's midpoint.
pub(super) fn centered_data_label_place(
    direction: BarDirection,
    (start, half): (Length, Length),
    value_mid: Length,
    (extent, turn): (LabelExtent, DataLabelTurn),
    box_look: (Edges<Length>, LabelLines),
) -> Option<(Length, Length)> {
    let mid = match direction {
        BarDirection::Up => (start + half, value_mid),
        BarDirection::Right => (value_mid, start - half),
    };
    centered_label_place(mid, (extent, turn), box_look)
}

/// Where the text of a bar's data label starts and where its baseline lies, for a bar that
/// runs in the direction `direction`, starts at `start` along the run and is twice `half`
/// thick, and that ends at `end` on the value axis, at or beyond the axis' crossing when
/// `beyond`: for a text `width` wide in a text box with the insets `insets` and of a face with
/// the lines `lines`.
///
/// For upright bars that run up, the box is centered on the bar. Above a bar at or above the
/// axis' crossing, the baseline lies [`CHART_DATA_LABEL_GAP`], the box's top inset and the face's
/// win descent above the bar's end; below a bar under it, the gap, the box's top inset and the
/// ascent of the face's single line below the bar's end. The bottom inset does not move an upright
/// label.
///
/// For quarter-turned (`Upward` / `Downward`) bars, the box swaps its screen width and height so
/// the text box stands [`CHART_DATA_LABEL_GAP`] outside the bar end, centered across the bar and
/// clamped inside `frame`.
pub(super) fn data_label_place(
    direction: BarDirection,
    (start, half): (Length, Length),
    (end, beyond, frame): (Length, bool, Edges<Length>),
    (extent, turn): (LabelExtent, DataLabelTurn),
    (insets, lines): (Edges<Length>, LabelLines),
) -> Option<(Length, Length)> {
    if turn != DataLabelTurn::None {
        return turned_bar_data_label_place(
            direction,
            (start, half),
            (end, beyond, frame),
            (extent.width, extent.line_count, turn),
            (insets, lines),
        );
    }
    let place = match direction {
        BarDirection::Up => {
            let room = insets.left + extent.width + insets.right;
            let x = start + half - room.div_toward_zero(2) + insets.left;
            let extra = lines.single_line.checked_mul(extent.line_count - 1)?;
            let baseline = if beyond {
                match extent.manual_height {
                    Some(box_h) => {
                        end - CHART_DATA_LABEL_GAP - box_h + insets.top + lines.single_top
                    }
                    None => {
                        end - CHART_DATA_LABEL_GAP - insets.top - (lines.line - lines.top) - extra
                    }
                }
            } else {
                end + CHART_DATA_LABEL_GAP + insets.top + lines.single_top
            };
            (x, baseline)
        }
        BarDirection::Right => {
            let x = if beyond {
                end + CHART_DATA_LABEL_GAP + insets.left
            } else {
                end - CHART_DATA_LABEL_GAP - insets.right - extent.width
            };
            let room = match extent.manual_height {
                Some(box_h) => box_h,
                None => {
                    insets.top + lines.single_line.checked_mul(extent.line_count)? + insets.bottom
                }
            };
            let middle = start - half;
            (
                x,
                middle - room.div_toward_zero(2) + insets.top + lines.single_top,
            )
        }
    };
    Some(place)
}

/// Places a quarter-turned (`Upward` / `Downward`) bar data label at [`CHART_DATA_LABEL_GAP`]
/// beyond `end`, centered across the bar and clamped within `frame`.
fn turned_bar_data_label_place(
    direction: BarDirection,
    (start, half): (Length, Length),
    (end, beyond, frame): (Length, bool, Edges<Length>),
    (width, line_count, turn): (Length, i64, DataLabelTurn),
    (insets, lines): (Edges<Length>, LabelLines),
) -> Option<(Length, Length)> {
    let (box_w, box_h) = label_box_size((width, line_count), (insets, lines), turn)?;
    let (raw_left, raw_top) = match direction {
        BarDirection::Up => {
            let box_left = start + half - box_w.div_toward_zero(2);
            let box_top = if beyond {
                end - CHART_DATA_LABEL_GAP - box_h
            } else {
                end + CHART_DATA_LABEL_GAP
            };
            (box_left, box_top)
        }
        BarDirection::Right => {
            let box_left = if beyond {
                end + CHART_DATA_LABEL_GAP
            } else {
                end - CHART_DATA_LABEL_GAP - box_w
            };
            let box_top = (start - half) - box_h.div_toward_zero(2);
            (box_left, box_top)
        }
    };
    let top_left = (
        raw_left.clamp(frame.left, (frame.right - box_w).max(frame.left)),
        raw_top.clamp(frame.top, (frame.bottom - box_h).max(frame.top)),
    );
    Some(turned_box_origin(
        top_left,
        (box_w, box_h),
        (width, insets, lines),
        turn,
    ))
}

/// The legend key that a data label shows left of its text (`c:showLegendKey`): a square of the
/// legend key's side, [`CHART_LEGEND_KEY`] of the label's win line, with a lead of half the side
/// and [`CHART_LABEL_KEY_LEAD`] left of it and a gap of half the side and
/// [`CHART_LABEL_KEY_GAP`] between it and the text. The label's line of lead, key, gap and text
/// stands where the label of the text alone stands, and the key's middle lies half the win line
/// below the top of the label's first line. A label without a key has an empty key, of no width
/// and no paint.
#[derive(Clone, Copy)]
pub(super) struct LabelKey<'a> {
    /// The key's side.
    side: Length,
    /// The room left of the key.
    lead: Length,
    /// The room between the key and the text.
    gap: Length,
    /// What paints the key.
    fill: KeyFill<'a>,
}

impl<'a> LabelKey<'a> {
    /// The key of a label that shows none.
    const EMPTY: Self = Self {
        side: Length::ZERO,
        lead: Length::ZERO,
        gap: Length::ZERO,
        fill: KeyFill::None,
    };

    /// The key that the data label `labels` of the lines `lines` shows, painted by `fill`: the
    /// empty key when the label shows no legend key, and `None` when it shows one without a
    /// paint.
    pub(super) fn shown(
        labels: &DataLabelText,
        fill: Option<KeyFill<'a>>,
        lines: LabelLines,
    ) -> Option<Self> {
        if !labels.parts.legend_key.is_shown() {
            return Some(Self::EMPTY);
        }
        let side = lines.of_line(CHART_LEGEND_KEY)?;
        let half = side.div_toward_zero(2);
        Some(Self {
            side,
            lead: half + CHART_LABEL_KEY_LEAD,
            gap: half + CHART_LABEL_KEY_GAP,
            fill: fill?,
        })
    }

    /// The width that the key adds to its label's line: the lead, the side and the gap.
    pub(super) fn width(self) -> Length {
        self.lead + self.side + self.gap
    }

    /// Appends the key, painted against the theme of `looks` as the target paints a color, of a
    /// label whose line starts at `left` and whose first baseline lies at `baseline`, in a face of
    /// the lines `lines`; a key without a paint appends nothing.
    fn push(
        self,
        items: &mut Vec<Item>,
        (left, baseline): (Length, Length),
        (lines, looks): (LabelLines, (&ShapeTheme, &Quirks)),
    ) -> Option<()> {
        if matches!(self.fill, KeyFill::None) {
            return Some(());
        }
        let middle = baseline - lines.single_top + lines.line.div_toward_zero(2);
        let top = middle - self.side.div_toward_zero(2);
        items.push(filled_key_item(
            self.fill,
            (left + self.lead, top),
            (self.side, self.side),
            looks,
        )?);
        Some(())
    }
}

/// One contiguous glyph run inside a [`ChartText`] shaped in a single font face.
pub(super) struct ChartTextRun {
    /// The face's font.
    pub(super) font: FontId,
    /// The size that the run is drawn at, on the device.
    pub(super) size: Length,
    /// What the steps of its glyphs in whole dots take from its face.
    pub(super) steps: RunSteps,
    /// The face's win top and win descent at the size in the markup.
    pub(super) cell: TextHeights,
    /// Each glyph and the characters it draws: its own, and those of the parts of a ligature
    /// after it.
    pub(super) glyphs: Vec<(u32, String)>,
    /// Each glyph's advance at the size in the markup, with the blanks of a label format after
    /// it.
    pub(super) advances: Vec<Length>,
}

/// `length` in whole [`CHART_TEXT_UNIT`]s, a half up.
pub(super) fn whole_units(length: Length) -> Length {
    CHART_TEXT_UNIT * f_office_units::div_round(length.units(), CHART_TEXT_UNIT.units())
}

/// How far a line of a text box of its own that steps by whole dots reaches.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct LineDots {
    /// By the advances at the size in the markup, each in whole [`CHART_TEXT_UNIT`]s.
    ideal: Length,
    /// In the dots of its glyphs.
    reached: Length,
}

impl LineDots {
    /// What is lost where the line's width by its advances is cut in half to whole
    /// [`CHART_TEXT_UNIT`]s: half a unit for an odd number of them, else nothing.
    pub(super) fn half_rest(&self) -> Length {
        let units = self.ideal.units() / CHART_TEXT_UNIT.units();
        CHART_TEXT_UNIT.div_toward_zero(2) * (units % 2)
    }
}

/// The font and the sizes of a run of chart text, from which its glyphs step by whole dots.
#[derive(Clone, Copy)]
pub(super) struct RunSteps {
    /// The font of the face.
    pub(super) font: FontId,
    /// The size that the run is drawn at, on the device.
    pub(super) size: Length,
    /// The size in the markup.
    pub(super) written: Length,
    /// The font units of an em of the face.
    pub(super) per_em: i64,
}

impl RunSteps {
    /// The advance of `units` font units at the size in the markup.
    pub(super) fn advance(&self, units: u16) -> Length {
        (self.written * i64::from(units)).div_toward_zero(self.per_em)
    }

    /// The advance of `units` font units with the kerning `kerning` at the size in the markup, in
    /// whole [`CHART_TEXT_UNIT`]s, a half up: rounded once, from the exact fraction.
    pub(super) fn counted(&self, units: u16, kerning: Length) -> Length {
        let parts = self.written.units() * i64::from(units) + kerning.units() * self.per_em;
        let count = f_office_units::div_round(parts, self.per_em * CHART_TEXT_UNIT.units());
        CHART_TEXT_UNIT * count
    }

    /// `length` at the size in the markup taken to the size that the run is drawn at.
    pub(super) fn drawn(&self, length: Length) -> Length {
        if self.written <= Length::ZERO {
            return length;
        }
        length
            .checked_mul(self.size.units())
            .map_or(length, |product| product.div_round(self.written.units()))
    }
}

/// The top and the descent of a line of chart text that takes them from the faces that draw
/// its glyphs: the largest line top ([`crate::text::Face::line_top`]) and the largest win
/// descent of those faces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TextHeights {
    /// The part of the line above the baseline.
    pub(super) top: Length,
    /// The part of the line below the baseline.
    pub(super) descent: Length,
}

impl TextHeights {
    /// The heights of one face at its size.
    fn of(face: &crate::text::Face) -> Self {
        Self {
            top: face.line_top(),
            descent: face.win_descent(),
        }
    }

    /// The heights of one face at its size, with the win top, and with the room that a font made
    /// for East Asian text gets above its text and below it.
    fn with_east_asian_room(face: &crate::text::Face) -> Self {
        let side = face.east_asian_side().unwrap_or(Length::ZERO);
        Self {
            top: face.win_top() + side,
            descent: face.win_descent() + side,
        }
    }

    /// The larger top and the larger descent of these heights and `other`.
    pub(super) fn joined(self, other: Option<Self>) -> Self {
        other.map_or(self, |other| Self {
            top: self.top.max(other.top),
            descent: self.descent.max(other.descent),
        })
    }

    /// The line of these heights with the line `lines` of the run's face: the larger of the two
    /// tops and the larger of the two descents, as a top and a line.
    pub(super) fn with_lines(self, (top, line): (Length, Length)) -> (Length, Length) {
        let joined = self.joined(Some(Self {
            top,
            descent: line - top,
        }));
        (joined.top, joined.top + joined.descent)
    }

    /// The lines of a row of category labels that faces of these heights draw, on an axis whose
    /// face has the lines `lines`: a line as tall as the larger top and the larger descent, by
    /// which wrapped labels step too, or by the axis face's single line where that is taller.
    pub(super) fn row(self, lines: LabelLines) -> LabelLines {
        let (_, line) = self.with_lines((lines.top, lines.line));
        LabelLines {
            line,
            single_line: line.max(lines.single_line),
            ..lines
        }
    }
}

/// A chart text shaped in one or more font faces ([`Layout::chart_text`]).
pub(super) struct ChartText {
    /// Contiguous face runs in visual order (one run for single-face text).
    pub(super) runs: Vec<ChartTextRun>,
    /// The blank before the first glyph: the blanks of a label format before its text.
    pub(super) lead: Length,
    /// The blank after the last glyph: the blanks of a label format after its text, which a
    /// value label's room counts and a data label's width does not.
    pub(super) trail: Length,
    /// The heights of a text that holds Arabic or Hebrew letters, from the faces that draw it,
    /// or `None` for a text on the lines of its run's face.
    pub(super) heights: Option<TextHeights>,
    /// The heights of a text of which a font made for East Asian text draws a part, from the
    /// faces that draw it with that font's room, or `None` for another text.
    pub(super) east_asian: Option<TextHeights>,
}

impl ChartText {
    /// How far the baseline of an upright category label lies below that of a label in the face
    /// of `lines`, by the faces that draw it: for a text in East Asian letters, the dots by which
    /// its top passes that of `lines`.
    pub(super) fn category_lower(&self, lines: super::LabelLines, device: &Device) -> Length {
        if let Some(own) = self.east_asian.filter(|_| self.heights.is_none()) {
            return device.snap(own.top.max(lines.top)) - lines.dot_top;
        }
        self.heights
            .map_or(Length::ZERO, |heights| heights.top - lines.top)
    }

    /// The same for a legend entry, whose line is centered on its key: a text in East Asian
    /// letters centers the line of the faces that draw it.
    pub(super) fn legend_lower(&self, lines: super::LabelLines, device: &Device) -> Length {
        if let Some(own) = self.east_asian.filter(|_| self.heights.is_none()) {
            let (top, line) = own.with_lines((lines.top, lines.line));
            let center = |top: Length, line: Length| (top + top - line).div_toward_zero(2);
            return center(top, line) - center(lines.top, lines.line) + device.snap(top)
                - top
                - (lines.dot_top - lines.top);
        }
        self.heights
            .map_or(Length::ZERO, |heights| heights.top - lines.top)
    }

    /// The blank before the first glyph and the sum of the advances: the width by which a
    /// data label is placed, without its trail.
    pub(super) fn width(&self) -> Length {
        self.lead
            + self
                .runs
                .iter()
                .flat_map(|run| run.advances.iter().copied())
                .sum()
    }

    /// The width and the blank after the last glyph: the room by which a value label of an axis
    /// is placed.
    pub(super) fn room(&self) -> Length {
        self.width() + self.trail
    }

    /// The text with steps of whole dots of `device`: each glyph takes the dots that `width`
    /// gives for its run, itself and its advance, and the last space before a word takes what
    /// brings the word to the dot nearest its place by the advances at the size in the markup.
    /// The places count from the start of the line, of which `line` holds what lies before the
    /// text and takes the text too.
    pub(super) fn on_dots(
        mut self,
        device: &Device,
        line: &mut LineDots,
        width: impl Fn(&RunSteps, u32, Length) -> Length,
    ) -> Self {
        if self.lead != Length::ZERO {
            line.ideal += self.lead;
            self.lead = device.snap(line.ideal) - line.reached;
            line.reached += self.lead;
        }
        for run in &mut self.runs {
            for ((glyph, text), advance) in run.glyphs.iter().zip(&mut run.advances) {
                line.ideal += *advance;
                *advance = if text == " " {
                    device.snap(line.ideal) - line.reached
                } else {
                    width(&run.steps, *glyph, *advance)
                };
                line.reached += *advance;
            }
        }
        self
    }

    /// The text without its glyphs and blanks: no width and nothing to draw.
    pub(super) fn without_glyphs(mut self) -> Self {
        self.runs.clear();
        self.lead = Length::ZERO;
        self.trail = Length::ZERO;
        self
    }

    /// Whether the text has no glyphs.
    pub(super) fn is_empty(&self) -> bool {
        self.runs.iter().all(|run| run.glyphs.is_empty())
    }

    /// Concatenated plain characters across all runs (used by unit tests).
    #[cfg(test)]
    pub(super) fn plain_text(&self) -> String {
        self.runs
            .iter()
            .flat_map(|run| run.glyphs.iter().map(|(_, s)| s.as_str()))
            .collect()
    }

    /// The text with its runs, and the glyphs of each run, in the reverse order: a piece of text
    /// from right to left, measured in the order of its text, as it is drawn.
    fn reverse(&mut self) {
        self.runs.reverse();
        for run in &mut self.runs {
            run.glyphs.reverse();
            run.advances.reverse();
        }
    }

    /// The text with a blank `width` wide after its last glyph.
    fn with_blank_after(mut self, width: Length) -> Self {
        match self.runs.last_mut().and_then(|run| run.advances.last_mut()) {
            Some(last) => *last += width,
            None => self.lead += width,
        }
        self
    }

    /// The text followed by `next`, with `next`'s blank before it, merging adjacent runs that
    /// share the same font and size.
    fn joined(self, next: Self) -> Self {
        let heights = match (self.heights, next.heights) {
            (Some(one), other) => Some(one.joined(other)),
            (None, other) => other,
        };
        let east_asian = match (self.east_asian, next.east_asian) {
            (Some(one), other) => Some(one.joined(other)),
            (None, other) => other,
        };
        let mut joined = self.with_blank_after(next.lead);
        joined.heights = heights;
        joined.east_asian = east_asian;
        for run in next.runs {
            if let Some(last) = joined
                .runs
                .last_mut()
                .filter(|r| (r.font, r.size) == (run.font, run.size))
            {
                last.glyphs.extend(run.glyphs);
                last.advances.extend(run.advances);
            } else {
                joined.runs.push(run);
            }
        }
        joined
    }

    /// Appends one [`Item::Glyphs`] per contiguous face run of the text starting at `x` (plus
    /// `self.lead`) on `baseline` in `color`.
    pub(super) fn push_items(
        self,
        mut x: Length,
        baseline: Length,
        color: Rgb,
        items: &mut Vec<Item>,
    ) -> Option<()> {
        x += self.lead;
        for run in self.runs {
            let mut shown = String::new();
            let mut glyphs = Vec::with_capacity(run.glyphs.len());
            for ((id, text), advance) in run.glyphs.into_iter().zip(run.advances) {
                let text_start = u32::try_from(shown.len()).ok()?;
                shown.push_str(&text);
                glyphs.push(Glyph {
                    id,
                    x,
                    y: baseline,
                    text_start,
                    text_end: u32::try_from(shown.len()).ok()?,
                });
                x += advance;
            }
            items.push(Item::Glyphs(GlyphRun {
                font: run.font,
                size: run.size,
                color,
                text: shown,
                glyphs,
                outline: None,
                filled: true,
                effect: false,
                turn: None,
            }));
        }
        Some(())
    }

    /// Returns the glyph run item(s) of the text at `x`, on `baseline`, in `color`.
    pub(super) fn into_items(self, x: Length, baseline: Length, color: Rgb) -> Option<Vec<Item>> {
        let mut items = Vec::with_capacity(self.runs.len());
        self.push_items(x, baseline, color, &mut items)?;
        Some(items)
    }
}

/// The face that Word draws the complex script text of a chart in when no face is found for it:
/// the face of the titles whose run names a language written from left to right.
const CHART_MISSING_COMPLEX: &str = "Arial";

/// The complex script face of a piece of chart text of `script` whose properties name `named`
/// for complex script text (`a:cs`) and whose run names the language `lang`, if any. A named
/// family is that family. The theme's complex script face (`+mn-cs` or `+mj-cs`), or no name,
/// stands for the theme's face for the script of the run's language, or of the letters when
/// the run names no language, by the theme's rules for complex script faces; a language
/// written from left to right, or a script for which the theme has no face, gives
/// [`CHART_MISSING_COMPLEX`].
pub(super) fn complex_face(
    theme: &Theme,
    named: Option<&FontRef>,
    lang: Option<&str>,
    script: LetterScript,
) -> String {
    let slot = match named {
        Some(FontRef::Name(name)) => return name.clone(),
        Some(slot @ (FontRef::MinorBidi | FontRef::MajorBidi)) => slot,
        Some(other) => {
            return theme
                .family(other)
                .unwrap_or(CHART_MISSING_COMPLEX)
                .to_owned();
        }
        None => &FontRef::MinorBidi,
    };
    let script = lang
        .and_then(ThemeBidiScript::of)
        .or_else(|| script.theme_script());
    match script {
        Some(complex @ ThemeBidiScript::Complex(..)) => theme.bidi_family(slot, Some(complex)),
        _ => None,
    }
    .unwrap_or(CHART_MISSING_COMPLEX)
    .to_owned()
}

/// The run properties of the data labels `labels`: their font at their size, bold, italic and
/// in capitals as their text says.
pub(super) fn data_label_props(labels: &DataLabelText) -> RunProps {
    let (caps, small_caps, small_caps_form) = labels.caps.run_caps();
    RunProps {
        font_ascii: Some(labels.font.clone()),
        font_hansi: Some(labels.font.clone()),
        bold: labels.bold.then_some(true),
        italic: labels.italic.then_some(true),
        caps,
        small_caps,
        small_caps_form,
        ..RunProps::of_size(labels.size)
    }
}
