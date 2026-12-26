//! A drawn 3-D column chart, on a target whose quirk `ChartColumns3D` is `Picture`: one picture
//! of the floor, the walls' gridlines and the columns, in an oblique projection, over the plot
//! area of its 2-D twin, and the twin's labels, title and legend placed from the picture's
//! front.
//!
//! The figure's plot area is the plot area of a 2-D column chart of the same text, whose value
//! axis ends at the values without headroom ([`ValueAxis::flush_for_chart`]), with its edges
//! moved by [`CHART_COLUMN_3D_PLOT_MOVES`]. A column's front is a 2-D clustered column's
//! ([`Clusters`]); its depth is its width times the view's depth percentage, and it stands in
//! the middle of the floor, which is the column's depth and the gap depth deep. The figure is
//! scaled to fit the plot area with [`CHART_COLUMN_3D_MARGIN`] at each side and
//! [`CHART_COLUMN_3D_ROOM`] beyond the floor's depth ([`f_office_effects::ColumnChart`]); its
//! box stands in the middle of the plot area, and its picture has the box's pixels at
//! [`CHART_COLUMN_3D_PIXELS_PER_INCH`], rounded up, and one more. The value labels stand at
//! the side wall's front edge as a 2-D chart's stand at its plot area, but their baselines take
//! [`CHART_COLUMN_3D_VALUE_BASELINE_DESCENTS`] win descents off the em and the win top where a
//! 2-D chart's take three; the category labels stand below the floor's front edge,
//! [`CHART_COLUMN_3D_CATEGORY_DROP`] lower than a 2-D chart's below its plot area. Data labels
//! stand centered over each column's projected front-face top `(mid_x, up, front_depth)` using
//! the 2-D outside-end column label gap (`data_label_place`), with per-point `manualLayout`
//! offsets and legend keys when present.

use f_office_drawingml::color::{SchemeColors, on_white};
use f_office_drawingml::gradient::LinearGradient;
use f_office_drawingml::shape::ShapeLook;
use f_office_drawingml::theme::ShapeTheme;
use f_office_effects::{
    Angle, Column, ColumnChart, ColumnShape, Picture, PixelLength, Scene, Share, SliceGradient,
    WallLine, WallSurface,
};
use f_office_paint::{
    Image, ImageColor, ImageFormat, ImageItem, InkConversion, Item, Opacity, Point, Rgb, stroke,
};
use f_office_units::fixed;
use f_office_units::scale::{DEGREE, DRAWING_WHOLE, PERCENT};
use f_office_units::{Edges, Length};

use super::bars::{
    BarSpans, bar_unit_room, horizontal_category_max_lines, horizontal_category_skip,
};
use super::categories::CategoryForm;
use super::labels::{
    LabelExtent, LabelPoint, category_name_at, centered_data_label_place, data_label_place,
    resolve_point_label,
};
use super::leaders::LabelLeader;
use super::legend::KeyFill;
use super::pie::effect_stops;
use super::steps::{UnitRoom, x_units, x_units_in_span};
use super::wrap::WrappedLines;
use super::{
    BarDirection, BelowLines, Clusters, DrawnParts, UnitParts, ValueAxis, ZERO, bar_paint,
    category_tick_offsets, chart_props, holds_all_data_labels, path, share, spare_room_units,
    styled_props, tick_span,
};
use crate::chart::{
    AxisTicks, BarShape, BarStacking, ColumnView, Columns, LegendPlace, PlotPlace, Series,
    SeriesLabels, WallLook,
};
use crate::layout::{Layout, decisions};
use crate::params::{
    CHART_AXIS_STEPS, CHART_COLUMN_3D_CATEGORY_DROP, CHART_COLUMN_3D_LEAST_LINE,
    CHART_COLUMN_3D_LINE_TONE, CHART_COLUMN_3D_MARGIN, CHART_COLUMN_3D_PIXELS_PER_INCH,
    CHART_COLUMN_3D_PLOT_MOVES, CHART_COLUMN_3D_ROOM, CHART_COLUMN_3D_VALUE_BASELINE_DESCENTS,
    CHART_PIE_3D_MARGIN, CHART_PLOT_RIGHT,
};

/// The form of a 3-D column or horizontal bar chart passed through layout helpers.
#[derive(Clone, Copy)]
pub(super) struct Bars3dForm<'a> {
    pub(super) horizontal: bool,
    pub(super) gap: i64,
    pub(super) gap_depth: i64,
    pub(super) stacking: BarStacking,
    pub(super) depth_series: bool,
    pub(super) view: ColumnView,
    pub(super) walls: &'a [WallLook; 3],
    pub(super) shapes: &'a [BarShape],
}

/// Resolved 2-D twin geometry for a 3-D column, horizontal 3-D bar, or 3-D scene chart.
pub(super) struct Twin3d {
    pub(super) axis: ValueAxis,
    pub(super) twin: Edges<Length>,
    pub(super) legend_twin: Edges<Length>,
    pub(super) category_rows: Vec<WrappedLines>,
    pub(super) category_cap: Option<Length>,
}

impl Layout<'_> {
    /// The items of the 3-D column or horizontal bar chart `chart` with `shape` in its frame
    /// `frame`, and the text that they hold, or `None` when these rules do not place it: an
    /// unsupported manual layout mode, a crossing of its axes other than at its lowest value, a
    /// value below zero, a series in a gradient, or no room.
    pub(super) fn columns_3d(
        &mut self,
        chart: &Columns,
        shape: Bars3dForm<'_>,
        frame: Edges<Length>,
    ) -> Option<(Vec<Item>, DrawnParts)> {
        if chart.plot_place == PlotPlace::Other {
            return None;
        }
        let resolved = if shape.horizontal {
            self.flush_horizontal_axis_and_plot(chart, shape, frame)?
        } else {
            self.flush_axis_and_plot(chart, shape, frame)?
        };
        if resolved.axis.crossing != resolved.axis.low || resolved.axis.low != ZERO {
            return None;
        }
        let plot = moved(resolved.twin);
        let front_h = front_height(chart, shape.view, plot, shape.depth_series)?;
        let (picture, floor_depth) = self.column_picture(chart, shape, (&resolved.axis, plot))?;
        let front = picture.front(plot, front_h, shape.view)?;
        let mut items = vec![picture.item()];
        self.paint_3d_axes_and_ticks(
            chart,
            (&resolved.axis, &picture),
            (
                plot.right - plot.left,
                front_h,
                floor_depth,
                shape.view,
                shape.horizontal,
                shape.depth_series,
                false,
            ),
            &mut items,
        );
        let context = self.context;
        let data_labels = decisions::chart_data_labels(&context.quirks, || {
            self.column_3d_data_labels(chart, shape, (&resolved.axis, plot, frame), &picture)
        });
        let all_data_labels = holds_all_data_labels(chart, data_labels.is_some());
        items.extend(data_labels.into_iter().flatten());
        let axes_and_legend = self.columns_3d_texts(
            chart,
            shape,
            (&resolved, plot, front_h, front, &picture),
            frame,
            &mut items,
        );
        Some((
            items,
            DrawnParts {
                axes_and_legend,
                data_labels: all_data_labels,
                slice_outlines: true,
                units: UnitParts::ALL,
            },
        ))
    }

    /// Dispatches axis, category, title, and legend text painting for right-angle vs perspective
    /// 3-D column and horizontal bar charts.
    fn columns_3d_texts(
        &mut self,
        chart: &Columns,
        shape: Bars3dForm<'_>,
        (resolved, plot, front_h, front, picture): (
            &Twin3d,
            Edges<Length>,
            Length,
            Edges<Length>,
            &ColumnPicture,
        ),
        frame: Edges<Length>,
        items: &mut Vec<Item>,
    ) -> bool {
        let mut all = match (shape.view.perspective.is_some(), shape.horizontal) {
            (true, true) => self.perspective_horizontal_3d_texts(
                chart,
                shape,
                (resolved, plot, front_h, front, picture),
                frame,
                items,
            ),
            (true, false) => self.perspective_column_texts(
                chart,
                shape,
                (&resolved.axis, plot, front_h, front, picture),
                (resolved.legend_twin, frame),
                items,
            ),
            (false, true) => self.horizontal_3d_texts(chart, (resolved, front), frame, items),
            (false, false) => self.column_texts(
                chart,
                (&resolved.axis, front),
                (resolved.legend_twin, frame),
                items,
            ),
        };
        if shape.depth_series {
            let width = plot.right - plot.left;
            let ser_ok = Clusters::of(chart, (shape.gap, PERCENT), width)
                .and_then(|c| {
                    let (_, row_depth, _) = shape_depths(chart, shape, (c.thickness, width))?;
                    let depths = super::surface_3d::series_label_depths(
                        chart.bar_series().len(),
                        row_depth.checked_mul(i64::try_from(chart.bar_series().len()).ok()?)?,
                        Some(row_depth),
                    )?;
                    self.paint_series_axis_labels(
                        chart,
                        (width, &depths),
                        (picture, resolved.legend_twin.right),
                        items,
                    )
                })
                .is_some();
            all &= ser_ok;
        }
        all
    }

    /// The labels of a horizontal 3-D bar chart: category labels left of `front.left`, value
    /// labels below `front.bottom`, title, and legend.
    fn horizontal_3d_texts(
        &mut self,
        chart: &Columns,
        (resolved, front): (&Twin3d, Edges<Length>),
        frame: Edges<Length>,
        items: &mut Vec<Item>,
    ) -> bool {
        let (Some(lines), Some(value_lines)) = (self.label_lines(chart), self.value_lines(chart))
        else {
            return false;
        };
        let values = if chart.axis_forms.value_labels.absent() {
            Some(Vec::new())
        } else {
            chart.value_format.as_ref().and_then(|format| {
                let props = chart_props(chart, chart.value_label_size);
                let color = self.label_color(chart.value_label_fill.as_ref());
                let anchor = front.bottom + CHART_COLUMN_3D_CATEGORY_DROP;
                self.x_labels(
                    (&resolved.axis, format, &props, color),
                    (front, anchor, false),
                    value_lines,
                )
            })
        };
        let categories = if chart.axis_forms.category_hidden {
            Some(Vec::new())
        } else {
            lines
                .value_baseline()
                .zip(lines.value_baseline_with(CHART_COLUMN_3D_VALUE_BASELINE_DESCENTS))
                .and_then(|(flat, solid)| {
                    let drop = solid - flat;
                    let lowered = Edges {
                        top: front.top + drop,
                        bottom: front.bottom + drop,
                        ..front
                    };
                    self.left_category_labels(
                        chart,
                        (lowered, front.left),
                        (&resolved.category_rows, resolved.category_cap),
                        lines,
                    )
                })
        };
        let all = values.is_some() && categories.is_some();
        items.extend(values.into_iter().flatten());
        items.extend(categories.into_iter().flatten());
        let title = chart.title.as_ref().map_or(Some(()), |title| {
            self.chart_title(title, frame)
                .map(|lines| items.extend(lines))
        });
        let legend = chart.legend.map_or(Some(()), |_| {
            self.chart_legend(chart, resolved.legend_twin, frame)
                .map(|legend| items.extend(legend))
        });
        all && title.is_some() && legend.is_some()
    }

    /// The labels of `chart`'s axes at the front `front` of its picture with the value axis
    /// `axis`, its title and its legend beside the plot area `twin` of its 2-D twin in `frame`,
    /// added to `items`, and whether they are all its text of these kinds. A value label's
    /// baseline lies [`CHART_COLUMN_3D_VALUE_BASELINE_DESCENTS`] win descents lower below its
    /// value's place on the side wall's front edge than a 2-D chart's, and a category label's
    /// [`CHART_COLUMN_3D_CATEGORY_DROP`] lower below the floor's front edge than a 2-D chart's
    /// below its plot area.
    fn column_texts(
        &mut self,
        chart: &Columns,
        (axis, front): (&ValueAxis, Edges<Length>),
        (twin, frame): (Edges<Length>, Edges<Length>),
        items: &mut Vec<Item>,
    ) -> bool {
        let (Some(lines), Some(value_lines)) = (self.label_lines(chart), self.value_lines(chart))
        else {
            return false;
        };
        let all = self.oblique_front_axes(chart, (axis, front), (lines, value_lines), frame, items);
        let title = chart.title.as_ref().map_or(Some(()), |title| {
            self.chart_title(title, frame)
                .map(|lines| items.extend(lines))
        });
        let legend = chart.legend.map_or(Some(()), |_| {
            self.chart_legend(chart, twin, frame)
                .map(|legend| items.extend(legend))
        });
        all && title.is_some() && legend.is_some()
    }

    /// Paints oblique 3-D value labels (lowered to the 3-D baseline) and either a data table or
    /// front-edge category labels for `chart` over `front`.
    pub(super) fn oblique_front_axes(
        &mut self,
        chart: &Columns,
        (axis, front): (&ValueAxis, Edges<Length>),
        (lines, value_lines): (super::LabelLines, super::LabelLines),
        frame: Edges<Length>,
        items: &mut Vec<Item>,
    ) -> bool {
        let (Some(flat), Some(solid)) = (
            value_lines.value_baseline(),
            value_lines.value_baseline_with(CHART_COLUMN_3D_VALUE_BASELINE_DESCENTS),
        ) else {
            return false;
        };
        let drop = solid - flat;
        let lowered = Edges {
            top: front.top + drop,
            bottom: front.bottom + drop,
            ..front
        };
        let (labels, mut all) = self.shown_value_labels(chart, (axis, None), lowered, value_lines);
        items.extend(labels);
        if let Some(table) = chart.data_table.as_deref() {
            let painted = self.paint_data_table(chart, table, front, frame);
            all &= painted.is_some();
            items.extend(painted.into_iter().flatten());
        } else if !chart.axis_forms.category_hidden {
            let anchor = front.bottom + CHART_COLUMN_3D_CATEGORY_DROP;
            let categories = self.category_labels(chart, (front, anchor, frame, false), lines);
            all &= categories.is_some();
            items.extend(categories.into_iter().flatten());
        }
        all
    }

    /// The labels of a perspective 3-D column chart: value labels following the projected vertical
    /// value-axis edge (`z = 0` for `rotY <= 180°`, `z = floor_depth` for `rotY > 180°`), category
    /// labels following the sloped front bottom edge with half-width slope clearance, title, and
    /// legend.
    fn perspective_column_texts(
        &mut self,
        chart: &Columns,
        shape: Bars3dForm<'_>,
        (axis, plot, front_h, front, picture): (
            &ValueAxis,
            Edges<Length>,
            Length,
            Edges<Length>,
            &ColumnPicture,
        ),
        (twin, frame): (Edges<Length>, Edges<Length>),
        items: &mut Vec<Item>,
    ) -> bool {
        let (Some(lines), Some(value_lines)) = (self.label_lines(chart), self.value_lines(chart))
        else {
            return false;
        };
        let width = plot.right - plot.left;
        let overlap = cluster_overlap(shape.stacking, shape.depth_series);
        let rows = if shape.depth_series {
            chart.bar_series().len().max(1)
        } else {
            1
        };
        let floor_depth = Clusters::of(chart, (shape.gap, overlap), width)
            .and_then(|clusters| shape_depths(chart, shape, (clusters.thickness, width)))
            .and_then(|(_, row_d, _)| row_d.checked_mul(i64::try_from(rows).ok()?))
            .unwrap_or(Length::ZERO);
        let axis_depth = if shape.view.looks_from_left() {
            floor_depth
        } else {
            Length::ZERO
        };
        let (v_items, mut all) = self.perspective_value_labels(
            chart,
            (axis, width, front_h, axis_depth),
            (picture, value_lines),
        );
        items.extend(v_items);
        if let Some(table) = chart.data_table.as_deref() {
            let painted = self.paint_data_table(chart, table, front, frame);
            all &= painted.is_some();
            items.extend(painted.into_iter().flatten());
        } else if !chart.axis_forms.category_hidden {
            let categories =
                self.perspective_category_labels(chart, (width, frame), (picture, lines));
            all &= categories.is_some();
            items.extend(categories.into_iter().flatten());
        }
        let title = chart.title.as_ref().map_or(Some(()), |title| {
            self.chart_title(title, frame)
                .map(|lines| items.extend(lines))
        });
        let legend = chart.legend.map_or(Some(()), |_| {
            self.chart_legend(chart, twin, frame)
                .map(|legend| items.extend(legend))
        });
        all && title.is_some() && legend.is_some()
    }

    /// Value labels along a perspective 3-D column chart's vertical axis edge `(axis_x, up, depth)`.
    pub(super) fn perspective_value_labels(
        &mut self,
        chart: &Columns,
        (axis, width, front_h, axis_depth): (&ValueAxis, Length, Length, Length),
        (picture, value_lines): (&ColumnPicture, super::LabelLines),
    ) -> (Vec<Item>, bool) {
        if chart.axis_forms.value_labels.absent() {
            return (Vec::new(), true);
        }
        let (Some(gap), Some(down), Some(format)) = (
            value_lines.label_gap(),
            value_lines.value_baseline_with(CHART_COLUMN_3D_VALUE_BASELINE_DESCENTS),
            chart.value_format.as_ref(),
        ) else {
            return (Vec::new(), false);
        };
        let at_right = super::primary_value_at_right(chart);
        let axis_x = if at_right { width } else { Length::ZERO };
        let color = self.label_color(chart.value_label_fill.as_ref());
        let props = chart_props(chart, chart.value_label_size);
        let mut items = Vec::new();
        let mut drawn = 0_usize;
        let mut total = 0_usize;
        for value in axis.labels() {
            total += 1;
            if let Some(up) = share(front_h, value, axis.high)
                && let Some((ax, ay)) = picture.page_point_3d(axis_x, up, axis_depth)
                && let Some(label_items) =
                    self.value_label(&props, (format, value), color, |room| {
                        let x = if at_right { ax + gap } else { ax - gap - room };
                        Some((x, ay + down))
                    })
            {
                items.extend(label_items);
                drawn += 1;
            }
        }
        (items, drawn == total)
    }

    /// Category labels along the sloped front bottom edge `(0..width, 0, 0)` of a perspective 3-D
    /// column chart, each cleared below the sloped edge by `(label_width / 2) * |rise / run|`.
    pub(super) fn perspective_category_labels(
        &mut self,
        chart: &Columns,
        (width, frame): (Length, Edges<Length>),
        (picture, lines): (&ColumnPicture, super::LabelLines),
    ) -> Option<Vec<Item>> {
        let names = chart.category_names.as_ref()?;
        let count = i64::try_from(names.len()).ok()?.max(1);
        let (run_units, rise_units, lowest) = perspective_bottom_slope(picture, width)?;
        let span = Length::from_units(run_units);
        let color = self.label_color(chart.category_label_fill.as_ref());
        let (layout, lines) =
            self.drawn_form(chart, names, ((frame.top, span), frame, lowest), lines)?;
        let props = super::category_props(chart, chart.label_size);
        let mut items = Vec::new();
        for (idx, name) in layout.shown(names) {
            self.push_perspective_category(
                chart,
                (&layout, &props, color, lines),
                (idx, name, count, width, (run_units, rise_units)),
                picture,
                &mut items,
            )?;
        }
        Some(items)
    }

    /// Paints one category label along the sloped front bottom edge of a perspective 3-D chart.
    fn push_perspective_category(
        &mut self,
        chart: &Columns,
        (layout, props, color, lines): (
            &super::categories::CategoryLayout,
            &crate::props::RunProps,
            Rgb,
            super::LabelLines,
        ),
        (idx, name, count, width, (run_units, rise_units)): (usize, &str, i64, Length, (i64, i64)),
        picture: &ColumnPicture,
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let index = i64::try_from(idx).ok()?;
        let pos = if chart.axis_forms.is_reversed() {
            count - 1 - index
        } else {
            index
        };
        let x_3d = width
            .checked_mul(pos.checked_mul(2)?.checked_add(1)?)?
            .div_toward_zero(count.checked_mul(2)?);
        let (cx, cy) = picture.page_point_3d(x_3d, Length::ZERO, Length::ZERO)?;
        let widest = self.upright_category_widest(&layout.form, idx, props)?;
        let extra = slope_clearance(widest, run_units, rise_units)?;
        let shift = layout.shift(idx);
        let anchor = cy + extra + CHART_COLUMN_3D_CATEGORY_DROP;
        items.extend(self.category_items(
            chart,
            (&layout.form, index, name),
            color,
            (cx - shift, anchor, lines, false),
        )?);
        Some(())
    }

    /// Widest line of an upright category label at `idx`, or zero for non-upright forms.
    fn upright_category_widest(
        &mut self,
        form: &CategoryForm,
        idx: usize,
        props: &crate::props::RunProps,
    ) -> Option<Length> {
        let CategoryForm::Upright(rows) = form else {
            return Some(Length::ZERO);
        };
        let mut widest = Length::ZERO;
        if let Some(cat_lines) = rows.get(idx) {
            for line in cat_lines {
                widest = widest.max(self.chart_text(props, line)?.width());
            }
        }
        Some(widest)
    }

    /// Labels of a perspective horizontal 3-D bar chart (`barDir="bar"`): category labels along
    /// the vertical left edge (`z = 0` for `rotY <= 180°`, `z = floor_depth` for `rotY > 180°`),
    /// value labels along the sloped front bottom edge `(x, 0, 0)`, title, and legend.
    fn perspective_horizontal_3d_texts(
        &mut self,
        chart: &Columns,
        shape: Bars3dForm<'_>,
        (resolved, plot, front_h, front, picture): (
            &Twin3d,
            Edges<Length>,
            Length,
            Edges<Length>,
            &ColumnPicture,
        ),
        frame: Edges<Length>,
        items: &mut Vec<Item>,
    ) -> bool {
        let (Some(lines), Some(value_lines)) = (self.label_lines(chart), self.value_lines(chart))
        else {
            return false;
        };
        let width = plot.right - plot.left;
        let floor_depth = Clusters::of(
            chart,
            (
                shape.gap,
                cluster_overlap(shape.stacking, shape.depth_series),
            ),
            front_h,
        )
        .and_then(|clusters| shape_depths(chart, shape, (clusters.thickness, front_h)))
        .map_or(Length::ZERO, |(_, fd, _)| fd);
        let axis_depth = if shape.view.looks_from_left() {
            floor_depth
        } else {
            Length::ZERO
        };
        let values =
            self.perspective_hbar_values(chart, (&resolved.axis, width), (picture, value_lines));
        let categories = self.perspective_hbar_categories(
            chart,
            (resolved, front_h, front, axis_depth),
            (picture, lines),
        );
        let all = values.is_some() && categories.is_some();
        items.extend(values.into_iter().flatten());
        items.extend(categories.into_iter().flatten());
        let title = chart.title.as_ref().map_or(Some(()), |title| {
            self.chart_title(title, frame)
                .map(|lines| items.extend(lines))
        });
        let legend = chart.legend.map_or(Some(()), |_| {
            self.chart_legend(chart, resolved.legend_twin, frame)
                .map(|legend| items.extend(legend))
        });
        all && title.is_some() && legend.is_some()
    }

    /// Value labels along the sloped front bottom edge `(0..width, 0, 0)` of a perspective
    /// horizontal 3-D bar chart.
    fn perspective_hbar_values(
        &mut self,
        chart: &Columns,
        (axis, width): (&ValueAxis, Length),
        (picture, value_lines): (&ColumnPicture, super::LabelLines),
    ) -> Option<Vec<Item>> {
        if chart.axis_forms.value_labels.absent() {
            return Some(Vec::new());
        }
        let format = chart.value_format.as_ref()?;
        let cat_base = value_lines.category_baseline()?;
        let (run_units, rise_units, _) = perspective_bottom_slope(picture, width)?;
        let props = chart_props(chart, chart.value_label_size);
        let color = self.label_color(chart.value_label_fill.as_ref());
        let mut items = Vec::new();
        for value in axis.labels() {
            let x_3d = share(width, value, axis.high)?;
            let (vx, vy) = picture.page_point_3d(x_3d, Length::ZERO, Length::ZERO)?;
            items.extend(self.value_label(&props, (format, value), color, |room| {
                let extra = slope_clearance(room, run_units, rise_units)?;
                let baseline = vy + extra + CHART_COLUMN_3D_CATEGORY_DROP + cat_base;
                Some((vx - room.div_toward_zero(2), baseline))
            })?);
        }
        Some(items)
    }

    /// Category labels along the vertical left edge `(0, 0..front_h, axis_depth)` of a
    /// perspective horizontal 3-D bar chart.
    fn perspective_hbar_categories(
        &mut self,
        chart: &Columns,
        (resolved, front_h, front, axis_depth): (&Twin3d, Length, Edges<Length>, Length),
        (picture, lines): (&ColumnPicture, super::LabelLines),
    ) -> Option<Vec<Item>> {
        if chart.axis_forms.category_hidden {
            return Some(Vec::new());
        }
        if resolved.category_rows.is_empty() {
            return None;
        }
        let gap = lines.label_gap()?;
        let down = lines.value_baseline_with(CHART_COLUMN_3D_VALUE_BASELINE_DESCENTS)?;
        let count = i64::try_from(resolved.category_rows.len()).ok()?.max(1);
        let span = front.bottom - front.top;
        let skip = horizontal_category_skip(chart, &resolved.category_rows, span, lines.line)?;
        let max_lines = horizontal_category_max_lines(span, count, skip, lines.line)?;
        let color = self.label_color(chart.category_label_fill.as_ref());
        let mut items = Vec::with_capacity(resolved.category_rows.len());
        for (idx, rows) in resolved.category_rows.iter().enumerate().step_by(skip) {
            if rows.lines.is_empty() {
                continue;
            }
            self.push_perspective_hbar_category(
                chart,
                (idx, rows, max_lines, resolved.category_cap),
                (count, front_h, axis_depth, picture),
                (gap, down, lines.line, color),
                &mut items,
            )?;
        }
        Some(items)
    }

    /// Paints one horizontal 3-D bar category label along `(0, rise, axis_depth)`.
    fn push_perspective_hbar_category(
        &mut self,
        chart: &Columns,
        (idx, rows, max_lines, cap): (usize, &WrappedLines, usize, Option<Length>),
        (count, front_h, axis_depth, picture): (i64, Length, Length, &ColumnPicture),
        (gap, down, line, color): (Length, Length, Length, Rgb),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let index = i64::try_from(idx).ok()?;
        let pos = if chart.axis_forms.is_reversed() {
            count - 1 - index
        } else {
            index
        };
        let rise = front_h
            .checked_mul(pos.checked_mul(2)?.checked_add(1)?)?
            .div_toward_zero(count.checked_mul(2)?);
        let (ax, ay) = picture.page_point_3d(Length::ZERO, rise, axis_depth)?;
        let drawn = self.truncate_left_category(chart, rows, max_lines, cap)?;
        self.push_left_category_stack(chart, &drawn, (ax - gap, ay + down, line, color), items)
    }

    /// Data labels for a 3-D column chart: clustered labels stand over each column's projected
    /// front-face top `(mid_x, up, front_depth)` using the 2-D column outside-end rule; stacked
    /// and 100%-stacked labels stand centered on each segment's projected front face
    /// `(mid_x, (bottom + top) / 2, front_depth)`.
    fn column_3d_data_labels(
        &mut self,
        chart: &Columns,
        shape: Bars3dForm<'_>,
        (axis, plot, frame): (&ValueAxis, Edges<Length>, Edges<Length>),
        picture: &ColumnPicture,
    ) -> Option<Vec<Item>> {
        let width = plot.right - plot.left;
        let height = front_height(chart, shape.view, plot, shape.depth_series)?;
        let span = if shape.horizontal { height } else { width };
        let overlap = cluster_overlap(shape.stacking, shape.depth_series);
        let clusters = Clusters::of(chart, (shape.gap, overlap), span)?;
        let spans = column_spans(chart, shape.stacking)?;
        let (_, row_depth, front_pad) = shape_depths(chart, shape, (clusters.thickness, span))?;
        let value_span = if shape.horizontal { width } else { height };
        let mut items = Vec::new();
        for (index, series) in (0_i64..).zip(chart.bar_series()) {
            let front_depth = depth_front_offset(shape.depth_series, row_depth, front_pad, index)?;
            let depth_anchor = DepthAnchor::for_view(shape.view, front_depth)?;
            self.push_column_3d_series_labels(
                &mut items,
                (chart, series, index, shape.horizontal, shape.depth_series),
                (&clusters, &spans, axis, value_span, depth_anchor),
                (frame, picture),
            )?;
        }
        Some(items)
    }

    /// Appends one series' data labels for a 3-D column or horizontal 3-D bar chart.
    fn push_column_3d_series_labels(
        &mut self,
        items: &mut Vec<Item>,
        (chart, series, index, horizontal, depth_series): (&Columns, &Series, i64, bool, bool),
        (clusters, spans, axis, value_span, depth_anchor): (
            &Clusters,
            &BarSpans,
            &ValueAxis,
            Length,
            DepthAnchor,
        ),
        (frame, picture): (Edges<Length>, &ColumnPicture),
    ) -> Option<()> {
        let SeriesLabels::Values(series_labels) = &series.labels else {
            return Some(());
        };
        let stacked = matches!(spans, BarSpans::Stacked(_));
        let slot_index = if stacked || depth_series { 0 } else { index };
        let bar_dir = if horizontal {
            BarDirection::Right
        } else {
            BarDirection::Up
        };
        for (category, value) in (0_i64..).zip(&series.values) {
            let Some(value) = *value else {
                continue;
            };
            let cat_idx = usize::try_from(category).ok()?;
            let Some((labels, rich_lines, layout)) = resolve_point_label(series_labels, cat_idx)
            else {
                continue;
            };
            let (band_anchor, val_anchor_pt) = column_3d_label_anchor(
                (horizontal, stacked, category, (index, slot_index), value),
                (clusters, spans, axis, value_span, depth_anchor),
                picture,
            )?;
            let leader = series_labels
                .leader_lines
                .as_ref()
                .filter(|_| !stacked)
                .and_then(|lines| {
                    let bar = column_3d_front_box(
                        (horizontal, category, (index, slot_index), value),
                        (clusters, spans, axis, value_span, depth_anchor),
                        picture,
                    )?;
                    let (x, y) = orient_pair(horizontal, (band_anchor, val_anchor_pt));
                    Some(LabelLeader::bar(lines, Point { x, y }, bar))
                });
            let key_fill = KeyFill::of_point(&series.fill, cat_idx);
            let point = LabelPoint {
                series_name: series.name.as_deref(),
                category_name: category_name_at(chart, cat_idx),
                category_index: cat_idx,
                value,
                bubble_size: None,
                percent: None,
                rich_lines,
            };
            self.push_resolved_label(
                items,
                (labels, &point, key_fill),
                (layout, frame, leader),
                |extent, lines| {
                    place_3d_data_label(
                        (bar_dir, stacked),
                        (band_anchor, val_anchor_pt, frame),
                        (extent, labels.turn),
                        (labels.insets, lines),
                    )
                },
            )?;
        }
        Some(())
    }

    /// Resolves the flush horizontal value axis and 2-D twin plot box for a horizontal 3-D bar
    /// chart (`barDir="bar"`). In perspective mode, refits the value-axis step count against the
    /// foreshortened projected front width (`front.right - front.left`) when it holds fewer steps.
    fn flush_horizontal_axis_and_plot(
        &mut self,
        chart: &Columns,
        shape: Bars3dForm<'_>,
        frame: Edges<Length>,
    ) -> Option<Twin3d> {
        let manual_inner = match chart.plot_place {
            PlotPlace::Automatic => None,
            PlotPlace::Manual(layout) if layout.inner => {
                Some(self.resolve_plot_box(chart, layout.edges, frame)?)
            }
            PlotPlace::Manual(_) | PlotPlace::Other => return None,
        };
        let props = chart_props(chart, chart.value_label_size);
        let zero = self.chart_text(&props, "0")?.width();
        let unit = bar_unit_room(chart, zero)?;
        let most = match manual_inner {
            Some(plot) => x_units_in_span(plot.right - plot.left, unit),
            None => x_units(frame.right - frame.left, unit),
        };
        let axis = ValueAxis::flush_for_chart(chart, most)?;
        let labels_at_left = !chart.axis_forms.category_hidden;
        let (widest, category_rows, category_cap) =
            self.horizontal_categories(chart, manual_inner, labels_at_left, frame)?;
        let (twin, legend_twin) = self.horizontal_3d_plot_pair(
            chart,
            &axis,
            &props,
            (manual_inner, widest, labels_at_left),
            frame,
        )?;
        let (axis, twin, legend_twin) = self.refit_horizontal_axis(
            chart,
            shape,
            (axis, twin, legend_twin),
            (manual_inner, &props, unit, widest, labels_at_left, frame),
        )?;
        Some(Twin3d {
            axis,
            twin,
            legend_twin,
            category_rows,
            category_cap,
        })
    }

    /// Computes `(twin, legend_twin)` for automatic or manual inner horizontal 3-D bar plots.
    fn horizontal_3d_plot_pair(
        &mut self,
        chart: &Columns,
        axis: &ValueAxis,
        props: &crate::props::RunProps,
        (manual_inner, widest, labels_at_left): (Option<Edges<Length>>, Length, bool),
        frame: Edges<Length>,
    ) -> Option<(Edges<Length>, Edges<Length>)> {
        match manual_inner {
            Some(plot) => self.manual_horizontal_plot(chart, plot, frame),
            None => {
                self.horizontal_plot(chart, axis, props, (widest, labels_at_left, false), frame)
            }
        }
    }

    /// Refits a horizontal 3-D bar chart's value axis to the width of the picture's front when it
    /// holds fewer steps: in perspective the steps of [`x_units_in_span`] in the foreshortened
    /// front, else those whose labels stand apart ([`Self::units_apart`]).
    fn refit_horizontal_axis(
        &mut self,
        chart: &Columns,
        shape: Bars3dForm<'_>,
        (axis, twin, legend_twin): (ValueAxis, Edges<Length>, Edges<Length>),
        (manual_inner, props, unit, widest, labels_at_left, frame): (
            Option<Edges<Length>>,
            &crate::props::RunProps,
            UnitRoom,
            Length,
            bool,
            Edges<Length>,
        ),
    ) -> Option<(ValueAxis, Edges<Length>, Edges<Length>)> {
        let view = shape.view;
        let plot = moved(twin);
        let front_h = front_height(chart, view, plot, shape.depth_series)?;
        let front = self
            .column_picture(chart, shape, (&axis, plot))?
            .0
            .front(plot, front_h, view)?;
        let width = front.right - front.left;
        let projected_most = if view.perspective.is_some() {
            x_units_in_span(width, unit)
        } else {
            self.units_apart(&axis, props, width).unwrap_or(1)
        };
        if axis.steps <= projected_most {
            return Some((axis, twin, legend_twin));
        }
        let axis = ValueAxis::flush_for_chart(chart, projected_most)?;
        let (twin, legend_twin) = self.horizontal_3d_plot_pair(
            chart,
            &axis,
            props,
            (manual_inner, widest, labels_at_left),
            frame,
        )?;
        Some((axis, twin, legend_twin))
    }

    /// The value axis without headroom of `chart` and the plot area of its 2-D twin with that
    /// axis' labels, with at most as many units as the height of the picture's front holds
    /// where the target counts them ([`decisions::chart_axis_room`]): the front of the figure
    /// of the shape `shape` on the page, which is lower than the plot area by the room that the
    /// depth takes.
    fn flush_axis_and_plot(
        &mut self,
        chart: &Columns,
        shape: Bars3dForm<'_>,
        frame: Edges<Length>,
    ) -> Option<Twin3d> {
        let view = shape.view;
        let ser_room = self.series_axis_room(chart, shape.depth_series)?;
        let axis = ValueAxis::flush_for_chart(chart, CHART_AXIS_STEPS)?;
        let mut plot = self.font_line_plot_with(chart, (&axis, None), frame)?;
        if chart.plot_place == PlotPlace::Automatic {
            plot.right -= ser_room;
        }
        let plot = self.fit_3d_data_table_twin(chart, shape, &axis, plot)?;
        let context = self.context;
        let (axis, twin) =
            decisions::chart_axis_room(&context.quirks, (axis, plot), |(axis, plot)| {
                let line = self.chart_line(chart, chart.value_label_size)?;
                let moved = moved(self.counted_3d_plot(chart, (&axis, plot), frame)?);
                let front_h = front_height(chart, view, moved, shape.depth_series)?;
                let front = self
                    .column_picture(chart, shape, (&axis, moved))?
                    .0
                    .front(moved, front_h, view)?;
                let most = spare_room_units(front.bottom - front.top, line);
                if axis.steps <= most {
                    return Some((axis, plot));
                }
                let axis = ValueAxis::flush_for_chart(chart, most)?;
                let mut plot = self.font_line_plot_with(chart, (&axis, None), frame)?;
                if chart.plot_place == PlotPlace::Automatic {
                    plot.right -= ser_room;
                }
                let plot = self.fit_3d_data_table_twin(chart, shape, &axis, plot)?;
                Some((axis, plot))
            })?;
        let legend_twin = self.legend_twin_3d(chart, twin, ser_room, frame)?;
        Some(Twin3d {
            axis,
            twin,
            legend_twin,
            category_rows: Vec::new(),
            category_cap: None,
        })
    }

    /// The plot area in which the units of the value axis `axis` are counted, for the plot area
    /// `plot` of the 2-D twin: an automatic one without category labels below it
    /// ([`BelowLines::Absent`]) and without the names of a series axis at its right, because the
    /// target counts the units before it lays the names out. A plot area placed by hand stays as
    /// it is.
    pub(super) fn counted_3d_plot(
        &mut self,
        chart: &Columns,
        (axis, plot): (&ValueAxis, Edges<Length>),
        frame: Edges<Length>,
    ) -> Option<Edges<Length>> {
        if chart.plot_place != PlotPlace::Automatic {
            return Some(plot);
        }
        self.font_line_plot_in(chart, (axis, None), frame, BelowLines::Absent)
    }

    /// Computes the legend twin edge box for a 3-D chart: restores `ser_room` on automatic plots
    /// so a right-side legend stands outside `<c:serAx>`, or places a right legend beside the
    /// automatic right edge on manual plots.
    pub(super) fn legend_twin_3d(
        &mut self,
        chart: &Columns,
        twin: Edges<Length>,
        ser_room: Length,
        frame: Edges<Length>,
    ) -> Option<Edges<Length>> {
        let mut legend_twin = twin;
        if chart.plot_place == PlotPlace::Automatic {
            legend_twin.right += ser_room;
        } else if chart.legend_reserves_room()
            && matches!(
                chart.legend,
                Some(LegendPlace::Right | LegendPlace::TopRight)
            )
        {
            let legend = self.legend_lines(chart)?;
            legend_twin.right =
                frame.right - CHART_PLOT_RIGHT - self.side_legend(chart, legend, frame)?;
        }
        Some(legend_twin)
    }

    /// Shrinks the automatic 2-D twin plot bottom upward by any extra wrapped data-table header
    /// lines measured against the projected floor front width.
    fn fit_3d_data_table_twin(
        &mut self,
        chart: &Columns,
        shape: Bars3dForm<'_>,
        axis: &ValueAxis,
        mut twin: Edges<Length>,
    ) -> Option<Edges<Length>> {
        let Some(table) = chart.data_table.as_deref() else {
            return Some(twin);
        };
        if chart.plot_place != PlotPlace::Automatic {
            return Some(twin);
        }
        let view = shape.view;
        let base_bottom = twin.bottom;
        for _ in 0..2 {
            let moved = moved(twin);
            let front_h = front_height(chart, view, moved, shape.depth_series)?;
            let front = self
                .column_picture(chart, shape, (axis, moved))?
                .0
                .front(moved, front_h, view)?;
            let metrics = self.data_table_metrics(chart, table, Some((front.left, front.right)))?;
            let extra = metrics.header_height - metrics.lines.band();
            let next_bottom = base_bottom - extra;
            if next_bottom == twin.bottom {
                break;
            }
            if next_bottom <= twin.top {
                return None;
            }
            twin.bottom = next_bottom;
        }
        Some(twin)
    }

    /// The picture of `chart`'s 3-D columns or horizontal bars over the plot area `plot` of its
    /// 2-D twin, with the value axis `axis`.
    fn column_picture(
        &self,
        chart: &Columns,
        shape: Bars3dForm<'_>,
        (axis, plot): (&ValueAxis, Edges<Length>),
    ) -> Option<(ColumnPicture, Length)> {
        let width = plot.right - plot.left;
        let height = front_height(chart, shape.view, plot, shape.depth_series)?;
        let cluster_span = if shape.horizontal { height } else { width };
        let overlap = cluster_overlap(shape.stacking, shape.depth_series);
        let clusters = Clusters::of(chart, (shape.gap, overlap), cluster_span)?;
        let (depth, row_depth, front_depth) =
            shape_depths(chart, shape, (clusters.thickness, cluster_span))?;
        let floor_depth = total_floor_depth(chart, row_depth, shape.depth_series)?;
        let mut scene = new_column_scene(shape.view, (width, height), floor_depth)?;
        scene.walls = self.wall_surfaces(shape.walls, shape.horizontal)?;
        let value_span = if shape.horizontal { width } else { height };
        self.set_scene_gridlines(chart, (axis, value_span, shape.horizontal), &mut scene)?;
        let fronts = ColumnFronts {
            horizontal: shape.horizontal,
            depth_series: shape.depth_series,
            clusters: &clusters,
            axis,
            value_span,
            depths: (front_depth, depth, row_depth),
            shapes: shape.shapes,
            largest: largest_height(chart, axis, value_span)?,
            outlines: self.column_outlines(chart),
        };
        self.stand_columns(
            chart,
            (shape.stacking, shape.depth_series),
            &fronts,
            &mut scene,
        )?;
        Some((ColumnPicture::placed(plot, scene)?, floor_depth))
    }

    /// Paints 3-D value, category, and (when present) depth/series axis lines and vector tick
    /// marks on top of `picture` at the projected 3-D edge coordinates.
    pub(super) fn paint_3d_axes_and_ticks(
        &mut self,
        chart: &Columns,
        (axis, picture): (&ValueAxis, &ColumnPicture),
        (width, front_h, floor_depth, view, horizontal, has_depth_axis, top_down): (
            Length,
            Length,
            Length,
            ColumnView,
            bool,
            bool,
            bool,
        ),
        items: &mut Vec<Item>,
    ) {
        let z_side = if view.looks_from_left() {
            floor_depth
        } else {
            Length::ZERO
        };
        if !top_down {
            self.paint_3d_value_axis(
                chart,
                (axis, picture),
                (width, front_h, z_side, horizontal),
                items,
            );
        }
        self.paint_3d_category_axis(chart, picture, (width, front_h, z_side, horizontal), items);
        if has_depth_axis {
            self.paint_3d_series_axis(chart, picture, (width, floor_depth), items);
        }
    }

    /// Paints one 3-D axis edge from `p0` to `p1` in `look`'s stroke color and width.
    fn paint_3d_axis_segment(
        &self,
        look: &ShapeLook,
        p0: (Length, Length),
        p1: (Length, Length),
        items: &mut Vec<Item>,
    ) {
        if p0.0 == p1.0 {
            items.extend(self.chart_upright(look, (p0.1.min(p1.1), p0.1.max(p1.1)), p0.0));
            return;
        }
        if p0.1 == p1.1 {
            items.extend(self.chart_rule(look, (p0.0.min(p1.0), p0.0.max(p1.0)), p0.1));
            return;
        }
        let Some((rgb, alpha, width)) = look.line(&self.shaper.theme().shapes) else {
            return;
        };
        let pts = [Point { x: p0.0, y: p0.1 }, Point { x: p1.0, y: p1.1 }];
        let paint = decisions::translucent_paint(&self.context.quirks, (rgb, alpha));
        let cmds = stroke::flat_line(&pts, width.div_toward_zero(2));
        items.push(paint.layered_item(path(cmds, paint.color)));
    }

    /// Paints the 3-D value axis line and its horizontal (vertical charts) or vertical
    /// (horizontal 3-D bars) major and minor tick marks.
    fn paint_3d_value_axis(
        &mut self,
        chart: &Columns,
        (axis, picture): (&ValueAxis, &ColumnPicture),
        (width, front_h, z_side, horizontal): (Length, Length, Length, bool),
        items: &mut Vec<Item>,
    ) {
        let (p0, p1) = if horizontal {
            (
                picture.page_point_3d(Length::ZERO, Length::ZERO, Length::ZERO),
                picture.page_point_3d(width, Length::ZERO, Length::ZERO),
            )
        } else {
            (
                picture.page_point_3d(Length::ZERO, Length::ZERO, z_side),
                picture.page_point_3d(Length::ZERO, front_h, z_side),
            )
        };
        if let (Some(a), Some(b)) = (p0, p1) {
            self.paint_3d_axis_segment(&chart.value_axis, a, b, items);
        }
        if !chart.ticks.value.is_drawn() {
            return;
        }
        let Some(lines) = self.value_lines(chart) else {
            return;
        };
        let span = if horizontal { width } else { front_h };
        let mut emit = |ticks: &[Length], mark, len| {
            for &pos in ticks {
                let pt = if horizontal {
                    picture.page_point_3d(pos, Length::ZERO, Length::ZERO)
                } else {
                    picture.page_point_3d(Length::ZERO, pos, z_side)
                };
                if let Some((px, py)) = pt {
                    self.emit_3d_tick(&chart.value_axis, (px, py), (mark, len, horizontal), items);
                }
            }
        };
        let major_pts: Vec<Length> = axis
            .labels()
            .filter_map(|v| share(span, v, axis.high))
            .collect();
        emit(&major_pts, chart.ticks.value.major, lines.top_part());
        let minor_pts: Vec<Length> = axis
            .minor_steps(chart.scale.minor_unit)
            .into_iter()
            .filter_map(|v| share(span, v, axis.high))
            .collect();
        emit(&minor_pts, chart.ticks.value.minor, lines.minor_tick());
    }

    /// Paints the 3-D category axis line and its vertical (vertical charts) or horizontal
    /// (horizontal 3-D bars) major and minor tick marks.
    fn paint_3d_category_axis(
        &mut self,
        chart: &Columns,
        picture: &ColumnPicture,
        (width, front_h, z_side, horizontal): (Length, Length, Length, bool),
        items: &mut Vec<Item>,
    ) {
        let (p0, p1) = if horizontal {
            (
                picture.page_point_3d(Length::ZERO, Length::ZERO, z_side),
                picture.page_point_3d(Length::ZERO, front_h, z_side),
            )
        } else {
            (
                picture.page_point_3d(Length::ZERO, Length::ZERO, Length::ZERO),
                picture.page_point_3d(width, Length::ZERO, Length::ZERO),
            )
        };
        if let (Some(a), Some(b)) = (p0, p1) {
            self.paint_3d_axis_segment(&chart.axis, a, b, items);
        }
        if !chart.ticks.category.is_drawn() || chart.data_table.is_some() {
            return;
        }
        let Some(lines) = self.label_lines(chart) else {
            return;
        };
        let Ok(count) = i64::try_from(chart.categories) else {
            return;
        };
        if count == 0 {
            return;
        }
        let span = if horizontal { front_h } else { width };
        let reversed = chart.axis_forms.is_reversed();
        let offsets = category_tick_offsets(chart, span, count, chart.category_cross());
        let vertical_tick = !horizontal;
        self.emit_3d_category_ticks(
            &chart.axis,
            picture,
            (&offsets, span, z_side, horizontal, reversed),
            (
                chart.ticks.category,
                lines.top_part(),
                lines.minor_tick(),
                vertical_tick,
            ),
            items,
        );
    }

    /// Emits major and minor category tick marks at `offsets` along the 3-D category axis.
    fn emit_3d_category_ticks(
        &self,
        look: &ShapeLook,
        picture: &ColumnPicture,
        (offsets, span, z_side, horizontal, reversed): (&[Length], Length, Length, bool, bool),
        (ticks, major_len, minor_len, vertical_tick): (AxisTicks, Length, Length, bool),
        items: &mut Vec<Item>,
    ) {
        let project = |offset: Length| {
            let pos = if reversed { span - offset } else { offset };
            if horizontal {
                picture.page_point_3d(Length::ZERO, pos, z_side)
            } else {
                picture.page_point_3d(pos, Length::ZERO, Length::ZERO)
            }
        };
        for &off in offsets {
            if let Some(pt) = project(off) {
                self.emit_3d_tick(look, pt, (ticks.major, major_len, vertical_tick), items);
            }
        }
        for (&a, &b) in offsets.iter().zip(offsets.iter().skip(1)) {
            if let Some(pt) = project(a + (b - a).div_toward_zero(2)) {
                self.emit_3d_tick(look, pt, (ticks.minor, minor_len, vertical_tick), items);
            }
        }
        if let Some(&last) = offsets.last()
            && let Some(pt) = project(last)
        {
            self.emit_3d_tick(look, pt, (ticks.minor, minor_len, vertical_tick), items);
        }
    }

    /// Paints the `<c:serAx>` depth-axis line and rightward horizontal major/minor ticks along
    /// the floor's right edge `(width, 0, 0..floor_depth)`.
    fn paint_3d_series_axis(
        &mut self,
        chart: &Columns,
        picture: &ColumnPicture,
        (width, floor_depth): (Length, Length),
        items: &mut Vec<Item>,
    ) {
        let Some(ser) = chart.series_axis.as_deref() else {
            return;
        };
        if let (Some(a), Some(b)) = (
            picture.page_point_3d(width, Length::ZERO, Length::ZERO),
            picture.page_point_3d(width, Length::ZERO, floor_depth),
        ) {
            self.paint_3d_axis_segment(&ser.line, a, b, items);
        }
        if !ser.ticks.is_drawn() {
            return;
        }
        let Ok(count) = i64::try_from(chart.series.len()) else {
            return;
        };
        if count == 0 {
            return;
        }
        let Some(lines) = self.lines_of(&styled_props(&ser.font, ser.label_size, ser.style)) else {
            return;
        };
        let bounds: Vec<Length> = (0..=count)
            .filter_map(|i| Some(floor_depth.checked_mul(i)?.div_toward_zero(count)))
            .collect();
        for &z in &bounds {
            if let Some((px, py)) = picture.page_point_3d(width, Length::ZERO, z)
                && let Some(span) = tick_span(ser.ticks.major, px, lines.top_part(), true)
            {
                items.extend(self.chart_rule(&ser.line, span, py));
            }
        }
        for (&a, &b) in bounds.iter().zip(bounds.iter().skip(1)) {
            let mid = a + (b - a).div_toward_zero(2);
            if let Some((px, py)) = picture.page_point_3d(width, Length::ZERO, mid)
                && let Some(span) = tick_span(ser.ticks.minor, px, lines.minor_tick(), true)
            {
                items.extend(self.chart_rule(&ser.line, span, py));
            }
        }
        if let Some(&last) = bounds.last()
            && let Some((px, py)) = picture.page_point_3d(width, Length::ZERO, last)
            && let Some(span) = tick_span(ser.ticks.minor, px, lines.minor_tick(), true)
        {
            items.extend(self.chart_rule(&ser.line, span, py));
        }
    }

    /// Emits one strictly vertical (`vertical_tick`, outward `+y`) or strictly horizontal
    /// (`!vertical_tick`, outward `-x`) tick stroke in `look` at `(px, py)`.
    fn emit_3d_tick(
        &self,
        look: &ShapeLook,
        (px, py): (Length, Length),
        (mark, len, vertical_tick): (crate::chart::TickMark, Length, bool),
        items: &mut Vec<Item>,
    ) {
        if vertical_tick {
            if let Some(span) = tick_span(mark, py, len, true) {
                items.extend(self.chart_upright(look, span, px));
            }
        } else if let Some(span) = tick_span(mark, px, len, false) {
            items.extend(self.chart_rule(look, span, py));
        }
    }

    /// The floor, left side wall, and back wall surfaces of a 3-D column chart: each fill over
    /// white, which the figure lights, and each outline in its tone. When `swap_floor_side` is
    /// true (horizontal 3-D bars, right-angle and perspective alike), `c:sideWall` maps to the
    /// bottom wall (`walls[0]`) and `c:floor` maps to the left vertical wall (`walls[1]`).
    pub(super) fn wall_surfaces(
        &self,
        walls: &[WallLook; 3],
        swap_floor_side: bool,
    ) -> Option<[WallSurface; 3]> {
        let theme = &self.shaper.theme().shapes;
        let surface = |wall: &WallLook| -> Option<WallSurface> {
            let fill = match &wall.fill {
                Some(color) => {
                    let (rgb, alpha) = color.resolve(&theme.colors)?;
                    Some(channels(on_white(rgb, alpha)))
                }
                None => None,
            };
            let line = wall.line.as_ref().and_then(|look| look.line(theme));
            let border = match line {
                Some((rgb, alpha, width)) => {
                    let color = tone(on_white(rgb, alpha), CHART_COLUMN_3D_LINE_TONE);
                    let width = line_pixels(width)?;
                    Some((width, color))
                }
                None => None,
            };
            Some(WallSurface::new(fill, border))
        };
        let mut out = [
            surface(&walls[0])?,
            surface(&walls[1])?,
            surface(&walls[2])?,
        ];
        if swap_floor_side {
            out.swap(0, 1);
        }
        Some(out)
    }

    /// The gridlines of `chart`'s value axis `axis` on the walls of a front `height` high, in
    /// their tone and width in 3-D.
    pub(super) fn wall_lines(
        &self,
        chart: &Columns,
        (axis, height): (&ValueAxis, Length),
    ) -> Option<Vec<WallLine>> {
        let theme = &self.shaper.theme().shapes;
        let Some((rgb, alpha, line_width)) =
            chart.gridlines.as_ref().and_then(|look| look.line(theme))
        else {
            return Some(Vec::new());
        };
        let color = tone(on_white(rgb, alpha), CHART_COLUMN_3D_LINE_TONE);
        let line_width = line_pixels(line_width)?;
        axis.labels()
            .map(|value| {
                let up = share(height, value, axis.high)?;
                Some(WallLine::new(pixels(up)?, line_width, color))
            })
            .collect()
    }

    /// Populates `scene.gridlines` or `scene.vertical_gridlines` depending on bar direction.
    fn set_scene_gridlines(
        &self,
        chart: &Columns,
        (axis, value_span, horizontal): (&ValueAxis, Length, bool),
        scene: &mut ColumnChart,
    ) -> Option<()> {
        let gridlines = self.wall_lines(chart, (axis, value_span))?;
        if horizontal {
            scene.vertical_gridlines = gridlines;
        } else {
            scene.gridlines = gridlines;
        }
        Some(())
    }

    /// The outline of each series of `chart`'s columns ([`ColumnFronts::outlines`]).
    fn column_outlines(&self, chart: &Columns) -> Vec<Option<(PixelLength, [u8; 3])>> {
        let theme = &self.shaper.theme().shapes;
        (chart.series_outlines.iter())
            .map(|look| {
                let (color, _, width) = look.as_ref()?.line(theme)?;
                Some((line_pixels(width)?, channels(color)))
            })
            .collect()
    }

    /// Adds to `scene` the columns of `chart`, each series' in its place in each category's
    /// cluster or stack, or gives `None` when a value lies below zero or a column has a fill that
    /// is not drawn: a pattern, or a gradient in a perspective view or on another column than an
    /// upright box.
    fn stand_columns(
        &self,
        chart: &Columns,
        (stacking, depth_series): (BarStacking, bool),
        fronts: &ColumnFronts<'_>,
        scene: &mut ColumnChart,
    ) -> Option<()> {
        let theme = &self.shaper.theme().shapes;
        let spans = column_spans(chart, stacking)?;
        let cats = i64::try_from(chart.categories).ok()?;
        let looks = (theme, &self.context.quirks);
        if depth_series {
            push_depth_series_columns(chart, cats, fronts, (&spans, looks), scene)?;
        } else {
            push_clustered_columns(chart, cats, fronts, (&spans, looks), scene)?;
        }
        (scene.perspective.is_none() || scene.gradients.is_empty()).then_some(())
    }
}

/// Depth offset of the front face of series `index`.
fn depth_front_offset(
    depth_series: bool,
    row_depth: Length,
    front_pad: Length,
    index: i64,
) -> Option<Length> {
    if depth_series {
        Some(row_depth.checked_mul(index)? + front_pad)
    } else {
        Some(front_pad)
    }
}

/// Total floor depth for `row_depth` across all depth rows of `chart`.
fn total_floor_depth(chart: &Columns, row_depth: Length, depth_series: bool) -> Option<Length> {
    let rows = if depth_series {
        i64::try_from(chart.bar_series().len()).ok()?.max(1)
    } else {
        1
    };
    row_depth.checked_mul(rows)
}

/// Pushes standard depth-series 3-D columns back-to-front so nearer rows paint over farther ones.
fn push_depth_series_columns(
    chart: &Columns,
    cats: i64,
    fronts: &ColumnFronts<'_>,
    (spans, looks): (&BarSpans, (&ShapeTheme, &crate::quirks::Quirks)),
    scene: &mut ColumnChart,
) -> Option<()> {
    for (idx, series) in chart.bar_series().iter().enumerate().rev() {
        let index = i64::try_from(idx).ok()?;
        for category in 0..cats {
            fronts.push_column(scene, series, (category, index), spans, looks)?;
        }
    }
    Some(())
}

/// Pushes single-depth-row clustered or stacked 3-D columns in category order.
fn push_clustered_columns(
    chart: &Columns,
    cats: i64,
    fronts: &ColumnFronts<'_>,
    (spans, looks): (&BarSpans, (&ShapeTheme, &crate::quirks::Quirks)),
    scene: &mut ColumnChart,
) -> Option<()> {
    for category in 0..cats {
        for (index, series) in (0_i64..).zip(chart.bar_series()) {
            fronts.push_column(scene, series, (category, index), spans, looks)?;
        }
    }
    Some(())
}

/// The cluster overlap for a 3-D column chart: `0` for clustered columns, `100` (`PERCENT`) for
/// stacked, 100%-stacked, and standard depth-series columns (one column per category slot).
const fn cluster_overlap(stacking: BarStacking, depth_series: bool) -> i64 {
    if depth_series {
        return PERCENT;
    }
    match stacking {
        BarStacking::Clustered => 0,
        BarStacking::Stacked | BarStacking::PercentStacked => PERCENT,
    }
}

/// The bar spans of a 3-D column chart for `stacking`.
fn column_spans(chart: &Columns, stacking: BarStacking) -> Option<BarSpans> {
    match stacking {
        BarStacking::Clustered => Some(BarSpans::Clustered),
        BarStacking::Stacked | BarStacking::PercentStacked => {
            Some(BarSpans::Stacked(super::bars::stacked_segments(chart)?))
        }
    }
}

/// The depths of [`row_depths`] for columns whose series stand in rows and else of
/// [`column_depths`], for columns of the form `shape` that are `thickness` thick on a front that
/// is `span` long along the categories.
fn shape_depths(
    chart: &Columns,
    shape: Bars3dForm<'_>,
    (thickness, span): (Length, Length),
) -> Option<(Length, Length, Length)> {
    if shape.depth_series {
        let slot = span.div_toward_zero(i64::try_from(chart.categories).ok()?.max(1));
        row_depths(slot, shape.gap_depth, shape.view)
    } else {
        column_depths(thickness, shape.gap_depth, shape.view)
    }
}

/// The column depth, total floor depth, and front depth behind the floor's front edge.
fn column_depths(
    thickness: Length,
    gap_depth: i64,
    view: ColumnView,
) -> Option<(Length, Length, Length)> {
    let depth = thickness.checked_mul(view.depth)?.div_toward_zero(PERCENT);
    let floor_depth = depth
        .checked_mul(PERCENT + gap_depth)?
        .div_toward_zero(PERCENT);
    let front_depth = depth.checked_mul(gap_depth)?.div_toward_zero(2 * PERCENT);
    Some((depth, floor_depth, front_depth))
}

/// The column depth, the depth of one row and the front depth behind the row's front edge, of
/// columns whose series stand in rows: a row is as deep as a category's slot `slot` is wide, times
/// the view's depth, whatever the gap between the columns is.
fn row_depths(slot: Length, gap_depth: i64, view: ColumnView) -> Option<(Length, Length, Length)> {
    let row_depth = slot.checked_mul(view.depth)?.div_toward_zero(PERCENT);
    let depth = row_depth
        .checked_mul(PERCENT)?
        .div_toward_zero(PERCENT + gap_depth);
    let front_depth = (row_depth - depth).div_toward_zero(2);
    Some((depth, row_depth, front_depth))
}

/// The unscaled front height of the 3-D figure over `plot`: `plot_width * hPercent / 100` when
/// `view.height_percent` is set, else `plot_height`. On 3-axis depth-series charts
/// (`depth_series`), Word scales the front height by half the sum of
/// the categories and the series, rounded down, over the categories (both for automatic height and explicit `c:hPercent`).
pub(super) fn front_height(
    chart: &Columns,
    view: ColumnView,
    plot: Edges<Length>,
    depth_series: bool,
) -> Option<Length> {
    let base = match view.height_percent {
        Some(hp) => (plot.right - plot.left)
            .checked_mul(hp)?
            .div_toward_zero(PERCENT),
        None => plot.bottom - plot.top,
    };
    let height = if depth_series {
        let cats = i64::try_from(chart.categories).ok().filter(|&n| n > 0)?;
        let sers = i64::try_from(chart.series.len()).ok().filter(|&n| n > 0)?;
        let span = i64::midpoint(cats, sers).max(1);
        base.checked_mul(span)?.div_toward_zero(cats)
    } else {
        base
    };
    (height > Length::ZERO).then_some(height)
}

/// What places the columns of a 3-D column chart: the clusters of their fronts, the value axis
/// over the front's height, and how deep the columns' fronts lie behind the floor's front edge
/// and how deep the columns are.
struct ColumnFronts<'a> {
    /// Whether the bars run horizontally (`barDir="bar"`) instead of vertically (`col`).
    horizontal: bool,
    /// Whether series stand in separate depth rows (`c:grouping val="standard"`).
    depth_series: bool,
    /// The clusters of the columns' or bars' fronts across the category span.
    clusters: &'a Clusters,
    /// The value axis.
    axis: &'a ValueAxis,
    /// The front's value-axis span (`height` for columns, `width` for horizontal bars).
    value_span: Length,
    /// `(front_pad, depth, row_depth)` in depth coordinates.
    depths: (Length, Length, Length),
    /// The shape of each series' columns, in the order of the series.
    shapes: &'a [BarShape],
    /// The height of the chart's largest value, where the apex of a shape cut at the largest
    /// value stands.
    largest: Length,
    /// The outline of each series' columns, in the order of the series: its width in the figure
    /// and its color, drawn opaque whatever its opacity.
    outlines: Vec<Option<(PixelLength, [u8; 3])>>,
}

impl ColumnFronts<'_> {
    /// Adds to `scene` the column or horizontal bar of `series` in the category `category`, at
    /// the place `index` of its cluster or stack, when it has a value and a fill; `None` when the
    /// value lies below zero or the fill is not drawn
    /// on it ([`Layout::stand_columns`]).
    fn push_column(
        &self,
        scene: &mut ColumnChart,
        series: &Series,
        (category, index): (i64, i64),
        spans: &BarSpans,
        looks: (&ShapeTheme, &crate::quirks::Quirks),
    ) -> Option<()> {
        let at = usize::try_from(category).ok()?;
        let Some(value) = series.values.get(at).copied().flatten() else {
            return Some(());
        };
        if value.digits < 0 {
            return None;
        }
        let Some(paint) = bar_paint(&series.fill, category, looks) else {
            return Some(());
        };
        let (from, to) = spans.endpoints((index, category), (ZERO, value))?;
        if from >= self.axis.high && value.digits > 0 {
            return Some(());
        }
        let stacked = matches!(spans, BarSpans::Stacked(_));
        let place = (category, index, stacked || self.depth_series);
        let column = self.column_in(paint, (place, (from, to)), looks.0, scene)?;
        scene.columns.push(column);
        Some(())
    }

    /// The column in `paint` at the place `place` ([`Self::column_rect`]) between the values
    /// `ends`, whose gradient goes to `scene`; `None` when the paint is not drawn on it.
    fn column_in(
        &self,
        paint: super::BarPaint<'_>,
        (place, ends): (
            (i64, i64, bool),
            (crate::chart::Decimal, crate::chart::Decimal),
        ),
        theme: &ShapeTheme,
        scene: &mut ColumnChart,
    ) -> Option<Column> {
        let index = place.1;
        let (left, right, bottom, bar_height) = self.column_rect(place, ends)?;
        let (front_pad, depth, row_depth) = self.depths;
        let front = depth_front_offset(self.depth_series, row_depth, front_pad, index)?;
        let shape = self.shape(index, (right - left, bar_height))?;
        let (fill, opacity) = column_fill(paint, (shape, self.horizontal), theme, scene)?;
        let outline = (usize::try_from(index).ok())
            .and_then(|index| self.outlines.get(index).copied().flatten());
        Some(
            Column::new(
                (pixels(left)?, pixels(right)?),
                pixels(bar_height)?,
                (pixels(front)?, pixels(front + depth)?),
                channels(fill),
            )
            .with_bottom(pixels(bottom)?)
            .with_shape(shape)
            .with_horizontal(self.horizontal)
            .with_outline(outline)
            .with_opacity(opacity),
        )
    }

    /// The shape of the columns at the place `index` of their cluster, whose front has
    /// the width and the height `front`: a cone or a pyramid has its apex at the column's height, or, cut at
    /// the largest value, at the height of the chart's largest value.
    fn shape(&self, index: i64, front: (Length, Length)) -> Option<ColumnShape> {
        let bar_height = if self.horizontal { front.0 } else { front.1 };
        let shape = self
            .shapes
            .get(usize::try_from(index).ok()?)
            .copied()
            .unwrap_or_default();
        Some(match shape {
            BarShape::Box => ColumnShape::Box,
            BarShape::Cylinder => ColumnShape::Cylinder,
            BarShape::Cone => ColumnShape::Cone {
                apex: pixels(bar_height)?,
            },
            BarShape::ConeToMax => ColumnShape::Cone {
                apex: pixels(self.largest)?,
            },
            BarShape::Pyramid => ColumnShape::Pyramid {
                apex: pixels(bar_height)?,
            },
            BarShape::PyramidToMax => ColumnShape::Pyramid {
                apex: pixels(self.largest)?,
            },
        })
    }

    /// Front-face `(left, right, bottom, height)` rectangle of one 3-D column or horizontal bar.
    fn column_rect(
        &self,
        (category, index, stacked): (i64, i64, bool),
        (from, to): (crate::chart::Decimal, crate::chart::Decimal),
    ) -> Option<(Length, Length, Length, Length)> {
        let band_start = self
            .clusters
            .start((category, if stacked { 0 } else { index }))?;
        let val_from = share(self.value_span, from.min(self.axis.high), self.axis.high)?;
        let val_to = share(self.value_span, to.min(self.axis.high), self.axis.high)?;
        Some(if self.horizontal {
            (val_from, val_to, band_start, self.clusters.thickness)
        } else {
            (
                band_start,
                band_start + self.clusters.thickness,
                val_from,
                val_to - val_from,
            )
        })
    }
}

/// `opacity` as a level from 0 to 255, rounded to the nearest.
fn opacity_level(opacity: Opacity) -> Option<u8> {
    let level =
        (opacity.share().checked_mul(i64::from(u8::MAX))? + DRAWING_WHOLE / 2) / DRAWING_WHOLE;
    u8::try_from(level).ok()
}

/// The color of the next column of `scene` in `paint`, and its opacity from 0 to 255. The column has
/// the shape `shape` and lies when `horizontal`. A box with right-angle axes keeps its paint's
/// opacity; the picture mixes the paint of any other column with white. A gradient, which only an
/// upright box takes, goes to the scene's gradients, and the color is that of its first stop.
/// `None` for a pattern, and for a gradient on another column.
fn column_fill(
    paint: super::BarPaint<'_>,
    (shape, horizontal): (ColumnShape, bool),
    theme: &ShapeTheme,
    scene: &mut ColumnChart,
) -> Option<(Rgb, u8)> {
    let boxed = shape == ColumnShape::Box;
    match paint {
        super::BarPaint::Color(fill) if boxed && scene.perspective.is_none() => {
            Some((fill.color, opacity_level(fill.opacity)?))
        }
        super::BarPaint::Color(fill) => Some((fill.over_white(), u8::MAX)),
        super::BarPaint::Gradient(gradient) if boxed && !horizontal => {
            let (first, gradient) = front_gradient(&gradient, &theme.colors)?;
            scene.gradients.push((scene.columns.len(), gradient));
            Some((first, u8::MAX))
        }
        super::BarPaint::Gradient(_) | super::BarPaint::Pattern(_) => None,
    }
}

/// `gradient` over a unit square, its axis in 100,000ths of the sides from the top left corner,
/// with the color of its first stop. Word stretches the square over a column's front, so that the
/// angle is that of the square, whatever `scaled` says.
fn front_gradient(
    gradient: &LinearGradient,
    scheme: &SchemeColors,
) -> Option<(Rgb, SliceGradient)> {
    let corner = |side: i64| Point {
        x: Length::from_units(side),
        y: Length::from_units(side),
    };
    let item = gradient.item((corner(0), corner(DRAWING_WHOLE)), scheme)?;
    let units = |at: Point| {
        Some([
            i32::try_from(at.x.units()).ok()?,
            i32::try_from(at.y.units()).ok()?,
        ])
    };
    let first = item.stops.first()?.color;
    let (start, end) = (units(item.start)?, units(item.end)?);
    Some((
        first,
        SliceGradient::new(start, end, effect_stops(item.stops)),
    ))
}

/// The height of `chart`'s largest value on the value axis `axis` over `span`, or zero when no
/// value lies above zero: a shape cut at the largest value has its apex there.
fn largest_height(chart: &Columns, axis: &ValueAxis, span: Length) -> Option<Length> {
    let largest = chart
        .bar_series()
        .iter()
        .flat_map(|series| series.values.iter().flatten().copied())
        .max();
    match largest {
        Some(value) if value.digits > 0 => share(span, value, axis.high),
        _ => Some(Length::ZERO),
    }
}

/// Constructs an empty [`ColumnChart`] scene for `view`, front `(width, height)`, and `floor_depth`.
pub(super) fn new_column_scene(
    view: ColumnView,
    (width, height): (Length, Length),
    floor_depth: Length,
) -> Option<ColumnChart> {
    let mut scene = ColumnChart::new(
        (
            Angle::from_sixty_thousandths(view.tilt.checked_mul(DEGREE)?),
            Angle::from_sixty_thousandths(view.turn.checked_mul(DEGREE)?),
        ),
        (pixels(width)?, pixels(height)?),
        pixels(floor_depth)?,
        (
            PixelLength::ratio(CHART_COLUMN_3D_MARGIN.0, CHART_COLUMN_3D_MARGIN.1)?,
            PixelLength::ratio(CHART_COLUMN_3D_ROOM.0, CHART_COLUMN_3D_ROOM.1)?,
        ),
    );
    if let Some(perspective) = view.perspective {
        let fov = Angle::from_sixty_thousandths(perspective.checked_mul(DEGREE / 2)?);
        let margin = Share::ratio(CHART_PIE_3D_MARGIN.0, CHART_PIE_3D_MARGIN.1)?;
        scene.perspective = Some((fov, margin));
    }
    Some(scene)
}

/// How a 3-D bar front face's depth is projected into page space for data-label placement.
#[derive(Clone, Copy)]
enum DepthAnchor {
    /// Right-angle oblique projection: precomputed `(depth * sin_turn, depth * sin_tilt)` shifts
    /// added to the front-plane coordinates.
    Oblique(Length, Length),
    /// Perspective 3-D projection: exact `front_depth` projected directly via `page_point_3d`.
    Exact(Length),
}

impl DepthAnchor {
    /// Selects oblique depth shifts or exact 3-D depth projection for `view`.
    fn for_view(view: ColumnView, front_depth: Length) -> Option<Self> {
        if view.perspective.is_some() {
            Some(Self::Exact(front_depth))
        } else {
            Some(Self::Oblique(
                sin_length(front_depth, view.turn)?,
                sin_length(front_depth, view.tilt)?,
            ))
        }
    }
}

/// Swaps `(a, b)` to `(b, a)` when `swap` is true.
const fn orient_pair(swap: bool, (a, b): (Length, Length)) -> (Length, Length) {
    if swap { (b, a) } else { (a, b) }
}

/// Projects one 3-D column or horizontal bar data-label anchor into `(band_anchor, value_anchor)`.
fn column_3d_label_anchor(
    (horizontal, stacked, category, (index, slot_index), value): (
        bool,
        bool,
        i64,
        (i64, i64),
        crate::chart::Decimal,
    ),
    (clusters, spans, axis, value_span, depth_anchor): (
        &Clusters,
        &BarSpans,
        &ValueAxis,
        Length,
        DepthAnchor,
    ),
    picture: &ColumnPicture,
) -> Option<(Length, Length)> {
    let half = clusters.thickness.div_toward_zero(2);
    let band_mid = clusters.start((category, slot_index))? + half;
    let (from, to) = spans.endpoints((index, category), (ZERO, value))?;
    let outer = share(value_span, to.min(axis.high), axis.high)?;
    let val_anchor = if stacked {
        let inner = share(value_span, from.min(axis.high), axis.high)?;
        inner + (outer - inner).div_toward_zero(2)
    } else {
        outer
    };
    let (across, up) = orient_pair(horizontal, (band_mid, val_anchor));
    let pt = match depth_anchor {
        DepthAnchor::Oblique(dx, dy) => {
            picture.page_point(pixels(across + dx)?, pixels(up + dy)?)?
        }
        DepthAnchor::Exact(front_depth) => picture.page_point_3d(across, up, front_depth)?,
    };
    Some(orient_pair(horizontal, pt))
}

/// The box on the page of the front of the clustered 3-D column or horizontal 3-D bar of the
/// series `index` at the category `category` with the value `value`: the box of the corners of
/// its front at the depth of its label's anchor ([`column_3d_label_anchor`]), across its band and
/// from the value axis' crossing to its value.
fn column_3d_front_box(
    (horizontal, category, (index, slot_index), value): (
        bool,
        i64,
        (i64, i64),
        crate::chart::Decimal,
    ),
    (clusters, spans, axis, value_span, depth_anchor): (
        &Clusters,
        &BarSpans,
        &ValueAxis,
        Length,
        DepthAnchor,
    ),
    picture: &ColumnPicture,
) -> Option<Edges<Length>> {
    let band = clusters.start((category, slot_index))?;
    let (from, to) = spans.endpoints((index, category), (ZERO, value))?;
    let inner = share(value_span, from.min(axis.high), axis.high)?;
    let outer = share(value_span, to.min(axis.high), axis.high)?;
    let corners: Vec<_> = [
        (band, inner),
        (band, outer),
        (band + clusters.thickness, inner),
        (band + clusters.thickness, outer),
    ]
    .into_iter()
    .map(|pair| {
        let (across, up) = orient_pair(horizontal, pair);
        match depth_anchor {
            DepthAnchor::Oblique(dx, dy) => {
                picture.page_point(pixels(across + dx)?, pixels(up + dy)?)
            }
            DepthAnchor::Exact(front_depth) => picture.page_point_3d(across, up, front_depth),
        }
    })
    .collect::<Option<_>>()?;
    let &(x0, y0) = corners.first()?;
    let (left, top, right, bottom) = corners
        .iter()
        .fold((x0, y0, x0, y0), |(l, t, r, b), &(x, y)| {
            (l.min(x), t.min(y), r.max(x), b.max(y))
        });
    Some(Edges {
        left,
        top,
        right,
        bottom,
    })
}

/// Places one 3-D bar or column data label using the centered stacked or outside-end clustered rule.
fn place_3d_data_label(
    (bar_dir, stacked): (BarDirection, bool),
    (band_anchor, val_anchor, frame): (Length, Length, Edges<Length>),
    box_dims: (LabelExtent, crate::chart::DataLabelTurn),
    box_look: (Edges<Length>, super::LabelLines),
) -> Option<(Length, Length)> {
    if stacked {
        centered_data_label_place(
            bar_dir,
            (band_anchor, Length::ZERO),
            val_anchor,
            box_dims,
            box_look,
        )
    } else {
        data_label_place(
            bar_dir,
            (band_anchor, Length::ZERO),
            (val_anchor, true, frame),
            box_dims,
            box_look,
        )
    }
}

/// The picture of a 3-D column chart and the box on the page that it covers.
pub(super) struct ColumnPicture {
    /// The box that the picture covers.
    place: Edges<Length>,
    /// The picture.
    picture: Picture,
}

impl ColumnPicture {
    /// The picture of the figure `scene` in the middle of the plot area `plot`, which its box
    /// fills in one direction.
    pub(super) fn placed(plot: Edges<Length>, scene: ColumnChart) -> Option<Self> {
        let (width, height) = (plot.right - plot.left, plot.bottom - plot.top);
        let (across, down) = scene.box_shares_in((pixels(width)?, pixels(height)?))?;
        let box_width = part(width, across)?;
        let box_height = part(height, down)?;
        let left = plot.left + (width - box_width).div_toward_zero(2);
        let top = plot.top + (height - box_height).div_toward_zero(2);
        Some(Self {
            place: Edges {
                left,
                top,
                right: left + box_width,
                bottom: top + box_height,
            },
            picture: Picture {
                width: picture_pixels(box_width)?,
                height: picture_pixels(box_height)?,
                scene: Scene::Columns(scene),
            },
        })
    }

    /// The picture's item, an image over its box.
    pub(super) fn item(&self) -> Item {
        Item::Image(ImageItem {
            x: self.place.left,
            y: self.place.top,
            width: self.place.right - self.place.left,
            height: self.place.bottom - self.place.top,
            clip: None,
            turn: None,
            image: Image {
                format: ImageFormat::EffectPicture,
                data: self.picture.encode().into(),
                opacity: Opacity::FULL,
                color: ImageColor::Original,
                inks: InkConversion::EmbeddedProfile,
            },
        })
    }

    /// The front of the floor and the walls on the page: from the floor's front left corner to
    /// the top of the value axis edge and the right end of the floor's front edge, for the plot
    /// area `plot`, unscaled front height `height`, and `view`.
    pub(super) fn front(
        &self,
        plot: Edges<Length>,
        height: Length,
        view: ColumnView,
    ) -> Option<Edges<Length>> {
        let width = plot.right - plot.left;
        let corner = self.page_point(PixelLength::ZERO, PixelLength::ZERO)?;
        let right = self.page_point(pixels(width)?, PixelLength::ZERO)?;
        let top = if view.looks_from_left() {
            let Scene::Columns(scene) = &self.picture.scene else {
                return None;
            };
            let back_bottom =
                self.page_point_px(PixelLength::ZERO, PixelLength::ZERO, scene.floor_depth)?;
            let back_top =
                self.page_point_px(PixelLength::ZERO, pixels(height)?, scene.floor_depth)?;
            return Some(Edges {
                left: back_bottom.0,
                top: back_top.1,
                right: right.0,
                bottom: back_bottom.1,
            });
        } else {
            self.page_point(PixelLength::ZERO, pixels(height)?)?
        };
        Some(Edges {
            left: corner.0,
            top: top.1,
            right: right.0,
            bottom: corner.1,
        })
    }

    /// Where the point of the front `across` the floor's front edge and `up` the side wall's
    /// front edge lands on the page.
    fn page_point(&self, across: PixelLength, up: PixelLength) -> Option<(Length, Length)> {
        self.page_point_px(across, up, PixelLength::ZERO)
    }

    /// Where the 3-D point `(across, up, depth)` (in [`Length`]) lands on the page.
    pub(super) fn page_point_3d(
        &self,
        across: Length,
        up: Length,
        depth: Length,
    ) -> Option<(Length, Length)> {
        self.page_point_px(pixels(across)?, pixels(up)?, pixels(depth)?)
    }

    /// Where the 3-D point `(across, up, depth)` (in [`PixelLength`]) lands on the page.
    fn page_point_px(
        &self,
        across: PixelLength,
        up: PixelLength,
        depth: PixelLength,
    ) -> Option<(Length, Length)> {
        let point = self.picture.column_point(across, up, depth)?;
        let place = self.place;
        Some((
            place.left + part(place.right - place.left, point.across)?,
            place.top + part(place.bottom - place.top, point.down)?,
        ))
    }
}

/// The figure's plot area: the plot area `twin` of the 2-D twin with its edges moved by
/// [`CHART_COLUMN_3D_PLOT_MOVES`].
pub(super) fn moved(twin: Edges<Length>) -> Edges<Length> {
    let [left, top, right, bottom] = CHART_COLUMN_3D_PLOT_MOVES;
    Edges {
        left: twin.left + left,
        top: twin.top + top,
        right: twin.right + right,
        bottom: twin.bottom + bottom,
    }
}

/// The width of a line in pixels of the figure, for the line's own width `width`: at least
/// [`CHART_COLUMN_3D_LEAST_LINE`].
pub(super) fn line_pixels(width: Length) -> Option<PixelLength> {
    pixels(width.max(CHART_COLUMN_3D_LEAST_LINE))
}

/// `length` in pixels at [`CHART_COLUMN_3D_PIXELS_PER_INCH`].
pub(super) fn pixels(length: Length) -> Option<PixelLength> {
    PixelLength::ratio(
        length
            .units()
            .checked_mul(CHART_COLUMN_3D_PIXELS_PER_INCH)?,
        Length::UNITS_PER_INCH,
    )
}

/// The pixels of a picture over a box `side` long: the side at
/// [`CHART_COLUMN_3D_PIXELS_PER_INCH`], rounded up, and one more.
pub(super) fn picture_pixels(side: Length) -> Option<u32> {
    let units = side.units().checked_mul(CHART_COLUMN_3D_PIXELS_PER_INCH)?;
    let whole = units.div_euclid(Length::UNITS_PER_INCH)
        + i64::from(units.rem_euclid(Length::UNITS_PER_INCH) != 0);
    u32::try_from(whole).ok().filter(|&n| n > 0)?.checked_add(1)
}

/// The part `share` of `length`, rounded to the nearest unit.
fn part(length: Length, share: Share) -> Option<Length> {
    let whole = i64::from(Share::ratio(1, 1)?.hundred_thousandths());
    Some(
        length
            .checked_mul(i64::from(share.hundred_thousandths()))?
            .div_round(whole),
    )
}

/// `length` scaled by `sin(degrees)` in exact fixed-point arithmetic (`f_office_units::fixed`).
fn sin_length(length: Length, degrees: i64) -> Option<Length> {
    let angle = i128::from(degrees) * i128::from(DEGREE) * fixed::ONE;
    let [sin, _] = fixed::sin_cos(angle);
    let units = i64::try_from(fixed::product(i128::from(length.units()), sin)).ok()?;
    Some(Length::from_units(units))
}

/// Returns `(run_units, rise_units, lowest_anchor)` of the projected front bottom edge `(0..width, 0, 0)`.
fn perspective_bottom_slope(picture: &ColumnPicture, width: Length) -> Option<(i64, i64, Length)> {
    let p0 = picture.page_point_3d(Length::ZERO, Length::ZERO, Length::ZERO)?;
    let p1 = picture.page_point_3d(width, Length::ZERO, Length::ZERO)?;
    let run_units = (p1.0 - p0.0).units().abs();
    let rise_units = (p1.1 - p0.1).units().abs();
    let lowest = p0.1.max(p1.1) + CHART_COLUMN_3D_CATEGORY_DROP;
    Some((run_units, rise_units, lowest))
}

/// Vertical clearance `(label_width / 2) * (rise_units / run_units)` keeping a centered
/// horizontal label clear of a front floor edge sloping by `(run_units, rise_units)`.
fn slope_clearance(label_width: Length, run_units: i64, rise_units: i64) -> Option<Length> {
    if run_units <= 0 || rise_units <= 0 {
        return Some(Length::ZERO);
    }
    let num = i128::from(label_width.units()).checked_mul(i128::from(rise_units))?;
    let den = i128::from(run_units).checked_mul(2)?;
    let units = i64::try_from((num + den / 2) / den).ok()?;
    Some(Length::from_units(units))
}

/// The red, green and blue of `color`.
pub(super) const fn channels(color: Rgb) -> [u8; 3] {
    [color.r, color.g, color.b]
}

/// `color` at the share `tone` of each channel, rounded to the nearest, at most 255.
pub(super) fn tone(color: Rgb, (numerator, denominator): (i64, i64)) -> [u8; 3] {
    channels(color).map(|channel| {
        let toned = (i64::from(channel) * numerator * 2 + denominator) / (denominator * 2);
        u8::try_from(toned).unwrap_or(u8::MAX)
    })
}
