//! 3-D ribbon lines (`c:line3DChart`), 3-D extruded areas (`c:area3DChart`), 3-D surfaces
//! (`c:surface3DChart`), top-down 2-D surfaces (`c:surfaceChart`), and shared depth-axis
//! (`c:serAx`) layout built on top of [`f_office_effects::ColumnChart`].

use f_office_drawingml::color::{DrawColor, on_white};
use f_office_drawingml::theme::ShapeTheme;
use f_office_effects::{ChartFacet, ChartStroke, ColumnChart, PixelLength};
use f_office_paint::{Item, Rgb};
use f_office_units::scale::{PERCENT, TENTHS};
use f_office_units::{Edges, Length};

use super::bars::{BarSegments, stacked_segments};
use super::columns_3d::{
    ColumnPicture, Twin3d, channels, front_height, line_pixels, moved, new_column_scene, pixels,
    tone,
};
use super::{
    DrawnParts, UnitParts, ValueAxis, ZERO, bar_paint, share, spare_room_units, styled_props,
};
use crate::chart::{
    BarStacking, Columns, Decimal, PlotPlace, Scene3DGroup, Scene3DKind, SeriesFill, StylePalette,
    style_color_for,
};
use crate::layout::{Layout, decisions};
use crate::params::{
    CHART_AXIS_STEPS, CHART_BUBBLE_NEG_OUTLINE_WIDTH, CHART_COLUMN_3D_LINE_TONE,
    CHART_COLUMN_3D_VALUE_BASELINE_DESCENTS, CHART_LINES_LABEL_START, CHART_PLOT_RIGHT,
    CHART_SERIES_NAME_BACK, CHART_SERIES_NAME_START,
};

/// A 3-D grid vertex with its exact numeric value (for contour-band clipping) and its 3-D
/// scene coordinates `[across, up, depth]` in [`Length`].
#[derive(Clone, Copy)]
struct GridVertex {
    pos: [Length; 3],
    value: i128,
}

/// Depth geometry of a depth-series or surface 3-D scene: total floor depth, per-row depth pitch,
/// front inset within each row, and series slice depth.
#[derive(Clone, Copy)]
pub(super) struct DepthLayout {
    pub(super) floor: Length,
    pub(super) row_step: Length,
    pub(super) front_pad: Length,
    pub(super) slice: Length,
}

impl DepthLayout {
    /// Depth geometry for `rows` depth rows over a category `slot_width` with `depth_percent` and
    /// `gap_depth`.
    pub(super) fn of_rows(
        rows: usize,
        slot_width: Length,
        depth_percent: i64,
        gap_depth: i64,
    ) -> Option<Self> {
        let count = i64::try_from(rows).ok().filter(|&n| n > 0)?;
        let row_step = slot_width
            .checked_mul(depth_percent)?
            .div_toward_zero(PERCENT);
        let floor = row_step.checked_mul(count)?;
        let denom = PERCENT.checked_add(gap_depth)?;
        let slice = row_step.checked_mul(PERCENT)?.div_toward_zero(denom);
        let front_pad = (row_step - slice).div_toward_zero(2);
        Some(Self {
            floor,
            row_step,
            front_pad,
            slice,
        })
    }

    /// `(front, back)` depth interval of row `index`.
    fn row_span(self, index: i64) -> Option<(Length, Length)> {
        let start = self.row_step.checked_mul(index)? + self.front_pad;
        Some((start, start + self.slice))
    }
}

/// Depth-row z-positions of every series along the floor's right edge for `<c:serAx>` labels.
pub(super) fn series_label_depths(
    count: usize,
    floor_depth: Length,
    row_step: Option<Length>,
) -> Option<Vec<Length>> {
    let n = i64::try_from(count).ok().filter(|&k| k > 0)?;
    if let Some(step) = row_step {
        let half = step.div_toward_zero(2);
        return (0..n).map(|i| Some(step.checked_mul(i)? + half)).collect();
    }
    if n == 1 {
        return Some(vec![Length::ZERO]);
    }
    (0..n)
        .map(|i| Some(floor_depth.checked_mul(i)?.div_toward_zero(n - 1)))
        .collect()
}

/// Series names shown on `<c:serAx>` (falling back to `"Series N"` when unnamed).
pub(super) fn series_axis_names(chart: &Columns) -> Vec<String> {
    chart
        .series
        .iter()
        .enumerate()
        .map(|(i, s)| {
            s.name
                .clone()
                .unwrap_or_else(|| format!("Series {}", i + 1))
        })
        .collect()
}

/// How far the line through the points `from` and `to` of the page runs across over the height
/// `up`, rounded to the nearest unit, or nothing for a line that is level.
fn run_beside(from: (Length, Length), to: (Length, Length), up: Length) -> Option<Length> {
    let run = to.0 - from.0;
    let rise = from.1 - to.1;
    if rise <= Length::ZERO {
        return Some(Length::ZERO);
    }
    up.checked_mul(run.units())?.checked_div_round(rise.units())
}

/// Elevation-band `(label, color)` entries for a surface chart legend over `axis`. Filled surfaces
/// honor an explicit solid fill on series 0 if present; wireframe surfaces always take their band
/// stroke colors from the chart style palette.
pub(super) fn surface_band_entries(
    chart: &Columns,
    axis: &ValueAxis,
    wireframe: bool,
    palette: Option<StylePalette>,
) -> Option<Vec<(String, DrawColor)>> {
    let ticks: Vec<Decimal> = axis.labels().collect();
    let steps = ticks.len().checked_sub(1).filter(|&n| n > 0)?;
    let explicit = (!wireframe)
        .then(|| {
            chart.series.first().and_then(|s| match &s.fill {
                SeriesFill::Color(color) => Some(color.clone()),
                _ => None,
            })
        })
        .flatten();
    let format = chart.value_format.as_ref();
    let mut entries = Vec::with_capacity(steps);
    for (index, pair) in ticks.windows(2).enumerate() {
        let &[lo, hi] = pair else {
            continue;
        };
        let lo_text = format_band_value(lo, format);
        let hi_text = format_band_value(hi, format);
        let color = if let Some(color) = &explicit {
            color.clone()
        } else {
            style_color_for(palette?, index, steps)?
        };
        entries.push((format!("{lo_text}-{hi_text}"), color));
    }
    Some(entries)
}

/// Formats one surface elevation band bound using the value axis format (or General digits).
fn format_band_value(value: Decimal, format: Option<&crate::chart::LabelFormat>) -> String {
    format.and_then(|fmt| fmt.write(value)).map_or_else(
        || crate::chart::all_digits(value),
        |w| {
            let mut out = String::new();
            for piece in w.pieces {
                match piece {
                    crate::chart::LabelPiece::Text(t) => out.push_str(&t),
                    crate::chart::LabelPiece::Blank(_) => out.push(' '),
                }
            }
            out
        },
    )
}

impl Layout<'_> {
    /// How much further left the plot area ends for the names of a visible series axis at its
    /// right, or zero when none is shown. The widest name, half a line of the names and
    /// [`CHART_LINES_LABEL_START`] take the place of [`CHART_PLOT_RIGHT`].
    pub(super) fn series_axis_room(&mut self, chart: &Columns, active: bool) -> Option<Length> {
        let Some(axis) = chart.series_axis.as_deref() else {
            return Some(Length::ZERO);
        };
        if !active || axis.hidden {
            return Some(Length::ZERO);
        }
        let props = styled_props(&axis.font, axis.label_size, axis.style);
        let mut widest = Length::ZERO;
        for name in series_axis_names(chart) {
            widest = widest.max(self.chart_text(&props, &name)?.width());
        }
        let half_line = self.lines_of(&props)?.line.div_toward_zero(2);
        Some(widest + half_line + CHART_LINES_LABEL_START - CHART_PLOT_RIGHT)
    }

    /// Paints `<c:serAx>` depth-axis labels beside the points of the projected right floor edge
    /// `(width, 0, z)` at the `depths`, on a floor that is `floor` deep. Word goes half a line up
    /// the edge from the point, or to the corner where the edge ends before that, and then
    /// [`CHART_SERIES_NAME_BACK`] of a line down again. The name starts
    /// [`CHART_SERIES_NAME_START`] right of there, its baseline as far below the point as a value
    /// label's.
    pub(super) fn paint_series_axis_labels(
        &mut self,
        chart: &Columns,
        (width, floor, depths): (Length, Length, &[Length]),
        picture: &ColumnPicture,
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let Some(axis) = chart.series_axis.as_deref() else {
            return Some(());
        };
        if axis.hidden || depths.is_empty() {
            return Some(());
        }
        let props = styled_props(&axis.font, axis.label_size, axis.style);
        let lines = self.lines_of(&props)?;
        let down = lines.value_baseline_with(CHART_COLUMN_3D_VALUE_BASELINE_DESCENTS)?;
        let start = lines.of_line(CHART_SERIES_NAME_START)?;
        let back = lines.of_line(CHART_SERIES_NAME_BACK)?;
        let half_line = lines.line.div_toward_zero(2);
        let front = picture.page_point_3d(width, Length::ZERO, Length::ZERO)?;
        let corner = picture.page_point_3d(width, Length::ZERO, floor)?;
        let color = self.label_color(axis.label_fill.as_ref());
        for (name, &z) in series_axis_names(chart).into_iter().zip(depths) {
            let text = self.chart_text(&props, &name)?;
            let (px, py) = picture.page_point_3d(width, Length::ZERO, z)?;
            let up = half_line.min(py - corner.1) - back;
            let x = px + start + run_beside(front, corner, up)?;
            text.push_items(x, py + down, color, items)?;
        }
        Some(())
    }

    /// Lays out a `<c:line3DChart>`, `<c:area3DChart>`, `<c:surface3DChart>`, or `<c:surfaceChart>`
    /// group in `frame`.
    pub(super) fn scene_3d(
        &mut self,
        chart: &Columns,
        scene: &Scene3DGroup,
        frame: Edges<Length>,
    ) -> Option<(Vec<Item>, DrawnParts)> {
        if chart.plot_place == PlotPlace::Other {
            return None;
        }
        let has_depth_axis = scene_has_depth_axis(&scene.kind);
        let ser_room = self.series_axis_room(chart, has_depth_axis)?;
        let resolved = self.scene_3d_twin(chart, scene, ser_room, frame)?;
        if resolved.axis.crossing != resolved.axis.low || resolved.axis.low != ZERO {
            return None;
        }
        let plot = moved(resolved.twin);
        let (picture, floor_depth, row_step) =
            self.scene_3d_picture(chart, scene, (&resolved.axis, plot))?;
        let front_h = scene_front_height(chart, scene, plot)?;
        let front = picture.front(plot, front_h, scene.view)?;
        let mut items = vec![picture.item()];
        self.paint_3d_axes_and_ticks(
            chart,
            (&resolved.axis, &picture),
            (
                plot.right - plot.left,
                front_h,
                floor_depth,
                scene.view,
                false,
                has_depth_axis,
                is_top_down(scene),
            ),
            &mut items,
        );
        let axes_and_legend = self.scene_3d_texts(
            chart,
            scene,
            (
                &resolved,
                plot,
                front_h,
                front,
                &picture,
                floor_depth,
                row_step,
            ),
            frame,
            &mut items,
        );
        Some((
            items,
            DrawnParts {
                axes_and_legend,
                data_labels: true,
                slice_outlines: true,
                units: UnitParts::ALL,
            },
        ))
    }

    /// Computes the value axis and 2-D twin plot box for a `Scene3DGroup`, shrinking `twin.right`
    /// by `ser_room` when `<c:serAx>` is visible.
    fn scene_3d_twin(
        &mut self,
        chart: &Columns,
        scene: &Scene3DGroup,
        ser_room: Length,
        frame: Edges<Length>,
    ) -> Option<Twin3d> {
        let most = if is_top_down(scene) {
            CHART_AXIS_STEPS / 2
        } else {
            CHART_AXIS_STEPS
        };
        let axis = ValueAxis::flush_for_chart(chart, most)?;
        let mut plot = self.font_line_plot_with(chart, (&axis, None), frame)?;
        if chart.plot_place == PlotPlace::Automatic {
            plot.right -= ser_room;
        }
        let context = self.context;
        let (axis, twin) = if is_top_down(scene) {
            (axis, plot)
        } else {
            decisions::chart_axis_room(&context.quirks, (axis, plot), |(axis, plot)| {
                let line = self.chart_line(chart, chart.value_label_size)?;
                let m = moved(self.counted_3d_plot(chart, (&axis, plot), frame)?);
                let front_h = scene_front_height(chart, scene, m)?;
                let (picture, _, _) = self.scene_3d_picture(chart, scene, (&axis, m))?;
                let front = picture.front(m, front_h, scene.view)?;
                let most = spare_room_units(front.bottom - front.top, line);
                if axis.steps <= most {
                    return Some((axis, plot));
                }
                let axis = ValueAxis::flush_for_chart(chart, most)?;
                let mut plot = self.font_line_plot_with(chart, (&axis, None), frame)?;
                if chart.plot_place == PlotPlace::Automatic {
                    plot.right -= ser_room;
                }
                Some((axis, plot))
            })?
        };
        let legend_twin = self.legend_twin_3d(chart, twin, ser_room, frame)?;
        Some(Twin3d {
            axis,
            twin,
            legend_twin,
            category_rows: Vec::new(),
            category_cap: None,
        })
    }

    /// Builds the [`ColumnPicture`] for a `Scene3DGroup` along with its floor depth and optional
    /// per-row depth step.
    fn scene_3d_picture(
        &self,
        chart: &Columns,
        scene: &Scene3DGroup,
        (axis, plot): (&ValueAxis, Edges<Length>),
    ) -> Option<(ColumnPicture, Length, Option<Length>)> {
        let width = plot.right - plot.left;
        let front_h = scene_front_height(chart, scene, plot)?;
        let cats = i64::try_from(chart.categories).ok().filter(|&n| n > 0)?;
        let slot_w = width.div_toward_zero(cats);
        let (depth_layout, row_step) = scene_depth_layout(chart, scene, slot_w)?;
        let mut col_scene = new_column_scene(scene.view, (width, front_h), depth_layout.floor)?;
        col_scene.walls = self.wall_surfaces(&scene.walls, false)?;
        if !is_top_down(scene) {
            col_scene.gridlines = self.wall_lines(chart, (axis, front_h))?;
        }
        self.push_scene_geometry(
            chart,
            scene,
            (axis, width, front_h, depth_layout),
            &mut col_scene,
        )?;
        let picture = ColumnPicture::placed(plot, col_scene)?;
        Some((picture, depth_layout.floor, row_step))
    }

    /// Populates `col_scene.facets` and `col_scene.strokes` for `scene.kind`.
    fn push_scene_geometry(
        &self,
        chart: &Columns,
        scene: &Scene3DGroup,
        (axis, width, front_h, depth): (&ValueAxis, Length, Length, DepthLayout),
        col_scene: &mut ColumnChart,
    ) -> Option<()> {
        let theme = &self.shaper.theme().shapes;
        match scene.kind {
            Scene3DKind::Lines => {
                push_line_3d_ribbons(
                    chart,
                    (axis, width, front_h, depth),
                    (theme, &self.context.quirks),
                    &mut col_scene.facets,
                )?;
            }
            Scene3DKind::Areas { stacking } => {
                push_area_3d_prisms(
                    chart,
                    stacking,
                    (axis, width, front_h, depth),
                    (theme, &self.context.quirks),
                    &mut col_scene.facets,
                )?;
            }
            Scene3DKind::Surface {
                wireframe,
                top_down,
                palette,
            } => {
                let height_ref = if top_down {
                    width.div_toward_zero(2)
                } else {
                    front_h
                };
                let stroke_w = surface_stroke_width(chart, theme)?;
                push_surface_geometry(
                    chart,
                    (wireframe, palette),
                    (axis, width, height_ref, depth.floor, stroke_w),
                    theme,
                    col_scene,
                )?;
            }
        }
        Some(())
    }

    /// Paints axis labels, `<c:serAx>` labels, title, and legend for a `Scene3DGroup`.
    #[allow(clippy::too_many_arguments)]
    fn scene_3d_texts(
        &mut self,
        chart: &Columns,
        scene: &Scene3DGroup,
        (resolved, plot, front_h, front, picture, floor_depth, row_step): (
            &Twin3d,
            Edges<Length>,
            Length,
            Edges<Length>,
            &ColumnPicture,
            Length,
            Option<Length>,
        ),
        frame: Edges<Length>,
        items: &mut Vec<Item>,
    ) -> bool {
        let width = plot.right - plot.left;
        let mut all = if scene.view.perspective.is_some() && !is_top_down(scene) {
            self.scene_3d_perspective_axes(
                chart,
                scene,
                (&resolved.axis, width, front_h, floor_depth, picture),
                frame,
                items,
            )
        } else {
            self.scene_3d_oblique_axes(chart, (&resolved.axis, front), frame, items)
        };
        if scene_has_depth_axis(&scene.kind) {
            let ser_ok = series_label_depths(chart.series.len(), floor_depth, row_step)
                .and_then(|depths| {
                    self.paint_series_axis_labels(
                        chart,
                        (width, floor_depth, &depths),
                        picture,
                        items,
                    )
                })
                .is_some();
            all &= ser_ok;
        }
        let title = chart.title.as_ref().map_or(Some(()), |title| {
            self.chart_title(title, frame)
                .map(|lines| items.extend(lines))
        });
        let legend = chart.legend.map_or(Some(()), |_| {
            self.chart_legend_with_axis(chart, Some(&resolved.axis), resolved.legend_twin, frame)
                .map(|legend| items.extend(legend))
        });
        all && title.is_some() && legend.is_some()
    }

    /// Paints oblique value and category labels for a `Scene3DGroup`.
    fn scene_3d_oblique_axes(
        &mut self,
        chart: &Columns,
        (axis, front): (&ValueAxis, Edges<Length>),
        frame: Edges<Length>,
        items: &mut Vec<Item>,
    ) -> bool {
        let (Some(lines), Some(value_lines)) = (self.label_lines(chart), self.value_lines(chart))
        else {
            return false;
        };
        self.oblique_front_axes(chart, (axis, front), (lines, value_lines), frame, items)
    }

    /// Paints perspective value and category labels for a `Scene3DGroup`.
    fn scene_3d_perspective_axes(
        &mut self,
        chart: &Columns,
        scene: &Scene3DGroup,
        (axis, width, front_h, floor_depth, picture): (
            &ValueAxis,
            Length,
            Length,
            Length,
            &ColumnPicture,
        ),
        frame: Edges<Length>,
        items: &mut Vec<Item>,
    ) -> bool {
        let (Some(lines), Some(value_lines)) = (self.label_lines(chart), self.value_lines(chart))
        else {
            return false;
        };
        let axis_depth = if scene.view.looks_from_left() {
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
        if !chart.axis_forms.category_hidden {
            let categories =
                self.perspective_category_labels(chart, (width, frame), (picture, lines));
            all &= categories.is_some();
            items.extend(categories.into_iter().flatten());
        }
        all
    }
}

/// Whether `kind` lays out multiple depth rows with a `<c:serAx>` depth axis.
const fn scene_has_depth_axis(kind: &Scene3DKind) -> bool {
    matches!(
        kind,
        Scene3DKind::Lines
            | Scene3DKind::Areas {
                stacking: BarStacking::Clustered
            }
            | Scene3DKind::Surface { .. }
    )
}

/// Whether `scene` is a top-down 2-D `<c:surfaceChart>` (`rotX = 90°`, `front_height = 0`).
const fn is_top_down(scene: &Scene3DGroup) -> bool {
    matches!(scene.kind, Scene3DKind::Surface { top_down: true, .. })
}

/// Unscaled front height for `scene`: zero for top-down 2-D surfaces, else `front_height`
/// (scaled by half the sum of the categories and the series over the categories on 3-axis depth-series scenes).
fn scene_front_height(
    chart: &Columns,
    scene: &Scene3DGroup,
    plot: Edges<Length>,
) -> Option<Length> {
    if is_top_down(scene) {
        Some(Length::ZERO)
    } else {
        front_height(chart, scene.view, plot, scene_has_depth_axis(&scene.kind))
    }
}

/// X coordinate of category `c` (centered in slot `c` of `count` categories across `width`).
fn category_mid_x(width: Length, c: i64, count: i64) -> Option<Length> {
    let double = count.checked_mul(2)?;
    let num = c.checked_mul(2)?.checked_add(1)?;
    Some(width.checked_mul(num)?.div_toward_zero(double))
}

/// Resolves a single solid RGB color for series `series` (over white).
fn series_rgb(
    series: &crate::chart::Series,
    looks: (&ShapeTheme, &crate::quirks::Quirks),
) -> Option<[u8; 3]> {
    let super::BarPaint::Color(fill) = bar_paint(&series.fill, 0, looks)? else {
        return None;
    };
    Some(channels(fill.over_white()))
}

/// Emits two triangles forming the quad `[a, b, c, d]` in `color`.
fn push_quad(facets: &mut Vec<ChartFacet>, [a, b, c, d]: [[PixelLength; 3]; 4], color: [u8; 3]) {
    facets.push(ChartFacet::new([a, b, c], color));
    facets.push(ChartFacet::new([a, c, d], color));
}

/// Converts `(x, y, z)` in [`Length`] to `[PixelLength; 3]`.
fn pt3(x: Length, y: Length, z: Length) -> Option<[PixelLength; 3]> {
    Some([pixels(x)?, pixels(y)?, pixels(z)?])
}

/// Computes `(DepthLayout, optional row_step)` for `scene` over category slot width `slot_w`.
fn scene_depth_layout(
    chart: &Columns,
    scene: &Scene3DGroup,
    slot_w: Length,
) -> Option<(DepthLayout, Option<Length>)> {
    let (rows, spaced) = match scene.kind {
        Scene3DKind::Lines => (chart.series.len(), true),
        Scene3DKind::Areas { stacking } => {
            let clustered = stacking == BarStacking::Clustered;
            (if clustered { chart.series.len() } else { 1 }, clustered)
        }
        Scene3DKind::Surface { .. } => (chart.series.len(), false),
    };
    let d = DepthLayout::of_rows(rows, slot_w, scene.view.depth, scene.gap_depth)?;
    Some((d, spaced.then_some(d.row_step)))
}

/// Emits 3-D ribbon strip quads for `<c:line3DChart>`.
fn push_line_3d_ribbons(
    chart: &Columns,
    (axis, width, height, depth): (&ValueAxis, Length, Length, DepthLayout),
    looks: (&ShapeTheme, &crate::quirks::Quirks),
    facets: &mut Vec<ChartFacet>,
) -> Option<()> {
    let cats = i64::try_from(chart.categories).ok().filter(|&n| n > 0)?;
    for (s_idx, series) in chart.series.iter().enumerate() {
        let color = series_rgb(series, looks)?;
        let z_span = depth.row_span(i64::try_from(s_idx).ok()?)?;
        push_line_3d_series(series, cats, (axis, width, height, z_span), color, facets)?;
    }
    Some(())
}

/// Emits ribbon strip quads for a single `<c:line3DChart>` series across `0..cats`.
fn push_line_3d_series(
    series: &crate::chart::Series,
    cats: i64,
    (axis, width, height, (zf, zb)): (&ValueAxis, Length, Length, (Length, Length)),
    color: [u8; 3],
    facets: &mut Vec<ChartFacet>,
) -> Option<()> {
    let mut prev: Option<(Length, Length)> = None;
    for c in 0..cats {
        let Some(val) = series
            .values
            .get(usize::try_from(c).ok()?)
            .copied()
            .flatten()
        else {
            prev = None;
            continue;
        };
        if val.digits < 0 {
            return None;
        }
        let x = category_mid_x(width, c, cats)?;
        let y = share(height, val.min(axis.high), axis.high)?;
        if let Some((px, py)) = prev {
            push_quad(
                facets,
                [
                    pt3(px, py, zf)?,
                    pt3(x, y, zf)?,
                    pt3(x, y, zb)?,
                    pt3(px, py, zb)?,
                ],
                color,
            );
        }
        prev = Some((x, y));
    }
    Some(())
}

/// Emits 3-D extruded prism quads (front face, top slope, right end cap) for `<c:area3DChart>`.
fn push_area_3d_prisms(
    chart: &Columns,
    stacking: BarStacking,
    (axis, width, height, depth): (&ValueAxis, Length, Length, DepthLayout),
    looks: (&ShapeTheme, &crate::quirks::Quirks),
    facets: &mut Vec<ChartFacet>,
) -> Option<()> {
    let cats = i64::try_from(chart.categories).ok().filter(|&n| n > 0)?;
    let stacked = stacking != BarStacking::Clustered;
    let segments = if stacked {
        Some(stacked_segments(chart)?)
    } else {
        None
    };
    let last_series = chart.series.len().saturating_sub(1);
    for (s_idx, series) in chart.series.iter().enumerate() {
        let color = series_rgb(series, looks)?;
        let row = if stacked {
            0
        } else {
            i64::try_from(s_idx).ok()?
        };
        let (zf, zb) = depth.row_span(row)?;
        let has_top = !stacked || s_idx == last_series;
        let pts = area_profile(
            series,
            i64::try_from(s_idx).ok()?,
            cats,
            (axis, width, height),
            segments.as_ref(),
        )?;
        push_area_series_quads(&pts, (zf, zb, has_top), color, facets)?;
    }
    Some(())
}

/// Computes `(x, y_low, y_high)` profile points along categories for one 3-D area series.
fn area_profile(
    series: &crate::chart::Series,
    s_idx: i64,
    cats: i64,
    (axis, width, height): (&ValueAxis, Length, Length),
    segments: Option<&BarSegments>,
) -> Option<Vec<(Length, Length, Length)>> {
    let mut pts = Vec::with_capacity(usize::try_from(cats).ok()?);
    for c in 0..cats {
        let at = usize::try_from(c).ok()?;
        let (lo, hi) = if let Some(segs) = segments {
            let Some((a, b)) = segs.get(s_idx, c) else {
                continue;
            };
            (a, b)
        } else {
            let Some(v) = series.values.get(at).copied().flatten() else {
                continue;
            };
            if v.digits < 0 {
                return None;
            }
            (ZERO, v)
        };
        let x = category_mid_x(width, c, cats)?;
        let y_lo = share(height, lo.min(axis.high), axis.high)?;
        let y_hi = share(height, hi.min(axis.high), axis.high)?;
        pts.push((x, y_lo, y_hi));
    }
    Some(pts)
}

/// Appends front, top, and end-cap quads for one 3-D area series profile.
fn push_area_series_quads(
    pts: &[(Length, Length, Length)],
    (zf, zb, has_top): (Length, Length, bool),
    color: [u8; 3],
    facets: &mut Vec<ChartFacet>,
) -> Option<()> {
    for pair in pts.windows(2) {
        if let &[a, b] = pair {
            push_area_segment_quads((a, b), (zf, zb, has_top), color, facets)?;
        }
    }
    if let Some(&(xl, lo, hi)) = pts.last()
        && hi > lo
    {
        push_quad(
            facets,
            [
                pt3(xl, lo, zf)?,
                pt3(xl, lo, zb)?,
                pt3(xl, hi, zb)?,
                pt3(xl, hi, zf)?,
            ],
            color,
        );
    }
    Some(())
}

/// Appends the front and optional top quads for one consecutive `(a, b)` area segment.
fn push_area_segment_quads(
    ((x0, lo0, hi0), (x1, lo1, hi1)): ((Length, Length, Length), (Length, Length, Length)),
    (zf, zb, has_top): (Length, Length, bool),
    color: [u8; 3],
    facets: &mut Vec<ChartFacet>,
) -> Option<()> {
    push_quad(
        facets,
        [
            pt3(x0, lo0, zf)?,
            pt3(x1, lo1, zf)?,
            pt3(x1, hi1, zf)?,
            pt3(x0, hi0, zf)?,
        ],
        color,
    );
    if has_top {
        push_quad(
            facets,
            [
                pt3(x0, hi0, zf)?,
                pt3(x1, hi1, zf)?,
                pt3(x1, hi1, zb)?,
                pt3(x0, hi0, zb)?,
            ],
            color,
        );
    }
    Some(())
}

/// Wireframe stroke width for surface charts (matching the chart's 3-D gridline width).
fn surface_stroke_width(chart: &Columns, theme: &ShapeTheme) -> Option<PixelLength> {
    let base = chart
        .gridlines
        .as_ref()
        .and_then(|look| look.line(theme))
        .map_or(CHART_BUBBLE_NEG_OUTLINE_WIDTH, |(_, _, w)| w);
    line_pixels(base)
}

/// Emits filled elevation-band triangles or contour-colored wireframe strokes for
/// `<c:surface3DChart>` and `<c:surfaceChart>`.
fn push_surface_geometry(
    chart: &Columns,
    (wireframe, palette): (bool, Option<StylePalette>),
    (axis, width, height_ref, floor_depth, stroke_w): (
        &ValueAxis,
        Length,
        Length,
        Length,
        PixelLength,
    ),
    theme: &ShapeTheme,
    col_scene: &mut ColumnChart,
) -> Option<()> {
    let band_colors = resolve_surface_band_rgbs(chart, axis, wireframe, palette, theme)?;
    let steps = i64::try_from(band_colors.len()).ok().filter(|&n| n > 0)?;
    let grid = build_surface_grid(chart, (axis, width, height_ref, floor_depth), steps)?;
    let rows = grid.len();
    let cols = grid.first().map_or(0, Vec::len);
    if rows < 2 || cols < 2 {
        return None;
    }
    for r in 0..(rows - 1) {
        for c in 0..(cols - 1) {
            if let (Some(p00), Some(p10), Some(p01), Some(p11)) = (
                grid.get(r).and_then(|row| row.get(c)).copied(),
                grid.get(r).and_then(|row| row.get(c + 1)).copied(),
                grid.get(r + 1).and_then(|row| row.get(c)).copied(),
                grid.get(r + 1).and_then(|row| row.get(c + 1)).copied(),
            ) {
                push_surface_cell(
                    [p00, p10, p01, p11],
                    (wireframe, c + 2 == cols, r + 2 == rows),
                    (&band_colors, stroke_w),
                    col_scene,
                );
            }
        }
    }
    Some(())
}

/// Emits banded facets or wireframe edges + contour isolines for one surface grid cell.
fn push_surface_cell(
    [p00, p10, p01, p11]: [GridVertex; 4],
    (wireframe, last_col, last_row): (bool, bool, bool),
    (band_colors, stroke_w): (&[[u8; 3]], PixelLength),
    col_scene: &mut ColumnChart,
) {
    let center = avg_vertex([p00, p10, p11, p01]);
    let tris = [
        [p00, p10, center],
        [p10, p11, center],
        [p11, p01, center],
        [p01, p00, center],
    ];
    if wireframe {
        push_wire_edge(p00, p10, band_colors, stroke_w, &mut col_scene.strokes);
        push_wire_edge(p00, p01, band_colors, stroke_w, &mut col_scene.strokes);
        if last_col {
            push_wire_edge(p10, p11, band_colors, stroke_w, &mut col_scene.strokes);
        }
        if last_row {
            push_wire_edge(p01, p11, band_colors, stroke_w, &mut col_scene.strokes);
        }
        for tri in tris {
            push_contour_isolines(tri, band_colors, stroke_w, &mut col_scene.strokes);
        }
    } else {
        for tri in tris {
            push_banded_triangle(tri, band_colors, &mut col_scene.facets);
        }
    }
}

/// Resolves RGB colors for each elevation band `0..axis.steps`.
fn resolve_surface_band_rgbs(
    chart: &Columns,
    axis: &ValueAxis,
    wireframe: bool,
    palette: Option<StylePalette>,
    theme: &ShapeTheme,
) -> Option<Vec<[u8; 3]>> {
    let entries = surface_band_entries(chart, axis, wireframe, palette)?;
    entries
        .into_iter()
        .map(|(_, color)| {
            let (rgb, alpha) = color.resolve(&theme.colors)?;
            Some(channels(on_white(rgb, alpha)))
        })
        .collect()
}

/// Fixed-point resolution per elevation band (`PERCENT * PERCENT` units per band step) for exact
/// integer contour-band clipping without floating point.
const BAND_SCALE: i128 = (PERCENT as i128) * (PERCENT as i128);

/// Builds the `[series][category]` 3-D vertex grid for a surface chart.
fn build_surface_grid(
    chart: &Columns,
    (axis, width, height_ref, floor_depth): (&ValueAxis, Length, Length, Length),
    steps: i64,
) -> Option<Vec<Vec<GridVertex>>> {
    let cats = i64::try_from(chart.categories).ok().filter(|&n| n >= 2)?;
    let s_count = i64::try_from(chart.series.len()).ok().filter(|&n| n >= 2)?;
    let max_val = i128::from(steps).checked_mul(BAND_SCALE)?;
    let mut grid = Vec::with_capacity(chart.series.len());
    for (s_idx, series) in chart.series.iter().enumerate() {
        let s = i64::try_from(s_idx).ok()?;
        let z = floor_depth.checked_mul(s)?.div_toward_zero(s_count - 1);
        let mut row = Vec::with_capacity(chart.categories);
        for c in 0..cats {
            let at = usize::try_from(c).ok()?;
            let val = series.values.get(at).copied().flatten().unwrap_or(ZERO);
            if val.digits < 0 {
                return None;
            }
            let x = category_mid_x(width, c, cats)?;
            let y = share(height_ref, val.min(axis.high), axis.high)?;
            let band_val = scaled_band_value(val, axis.high, max_val)?;
            row.push(GridVertex {
                pos: [x, y, z],
                value: band_val,
            });
        }
        grid.push(row);
    }
    Some(grid)
}

/// Maps `val` in `[0, high]` to `[0, max_val]` in exact `i128` arithmetic.
fn scaled_band_value(val: Decimal, high: Decimal, max_val: i128) -> Option<i128> {
    let exp = val.exponent.min(high.exponent);
    let v = scale_to_exp(val, exp)?;
    let h = scale_to_exp(high, exp)?;
    if h <= 0 {
        return Some(0);
    }
    Some(v.checked_mul(max_val)?.checked_div(h)?.clamp(0, max_val))
}

/// Scales `d` down to exponent `target <= d.exponent` as `i128`.
fn scale_to_exp(d: Decimal, target: i32) -> Option<i128> {
    let shift = u32::try_from(d.exponent.checked_sub(target)?).ok()?;
    i128::from(d.digits).checked_mul(i128::from(TENTHS).checked_pow(shift)?)
}

/// Computes the average center vertex of a 4-corner surface cell.
fn avg_vertex(corners: [GridVertex; 4]) -> GridVertex {
    let count = i128::try_from(corners.len()).unwrap_or(1);
    let [c0, c1, c2, c3] = corners;
    let avg = |a: Length, b: Length, c: Length, d: Length| {
        let sum = i128::from(a.units())
            + i128::from(b.units())
            + i128::from(c.units())
            + i128::from(d.units());
        Length::from_units(i64::try_from(sum / count).unwrap_or(0))
    };
    let [x0, y0, z0] = c0.pos;
    let [x1, y1, z1] = c1.pos;
    let [x2, y2, z2] = c2.pos;
    let [x3, y3, z3] = c3.pos;
    let value = (c0.value + c1.value + c2.value + c3.value) / count;
    GridVertex {
        pos: [
            avg(x0, x1, x2, x3),
            avg(y0, y1, y2, y3),
            avg(z0, z1, z2, z3),
        ],
        value,
    }
}

/// Linearly interpolates along edge `a -> b` to exact elevation `threshold`.
fn interp_vertex(a: GridVertex, b: GridVertex, threshold: i128) -> GridVertex {
    let denom = b.value - a.value;
    if denom == 0 {
        return a;
    }
    let num = threshold - a.value;
    let lerp = |pa: Length, pb: Length| {
        let va = i128::from(pa.units());
        let vb = i128::from(pb.units());
        let delta = (vb - va).saturating_mul(num) / denom;
        Length::from_units(i64::try_from(va + delta).unwrap_or(pa.units()))
    };
    let [ax, ay, az] = a.pos;
    let [bx, by, bz] = b.pos;
    GridVertex {
        pos: [lerp(ax, bx), lerp(ay, by), lerp(az, bz)],
        value: threshold,
    }
}

/// Converts a [`GridVertex`]'s 3-D position to `[PixelLength; 3]`.
fn v_px(v: GridVertex) -> Option<[PixelLength; 3]> {
    let [x, y, z] = v.pos;
    pt3(x, y, z)
}

/// Clips polygon `poly` to `v >= threshold` (when `keep_above`) or `v <= threshold`.
fn clip_poly(poly: &[GridVertex], threshold: i128, keep_above: bool) -> Vec<GridVertex> {
    let n = poly.len();
    if n == 0 {
        return Vec::new();
    }
    let inside = |v: GridVertex| {
        if keep_above {
            v.value >= threshold
        } else {
            v.value <= threshold
        }
    };
    let mut out = Vec::with_capacity(n + 1);
    for i in 0..n {
        let Some(&curr) = poly.get(i) else {
            continue;
        };
        let Some(&prev) = poly.get((i + n - 1) % n) else {
            continue;
        };
        let curr_in = inside(curr);
        let prev_in = inside(prev);
        if curr_in != prev_in {
            out.push(interp_vertex(prev, curr, threshold));
        }
        if curr_in {
            out.push(curr);
        }
    }
    out
}

/// Clips one surface sub-triangle against each elevation band and emits filled [`ChartFacet`]s.
fn push_banded_triangle(
    tri: [GridVertex; 3],
    band_colors: &[[u8; 3]],
    facets: &mut Vec<ChartFacet>,
) {
    let [t0, t1, t2] = tri;
    let vmin = t0.value.min(t1.value).min(t2.value);
    let vmax = t0.value.max(t1.value).max(t2.value);
    let first_band = usize::try_from((vmin / BAND_SCALE).max(0)).unwrap_or(0);
    let last_band = usize::try_from((vmax / BAND_SCALE).max(0))
        .unwrap_or(0)
        .min(band_colors.len().saturating_sub(1));
    for (band, &color) in band_colors
        .iter()
        .enumerate()
        .skip(first_band)
        .take(last_band.saturating_sub(first_band) + 1)
    {
        let lo = i128::try_from(band).unwrap_or(0) * BAND_SCALE;
        let hi = lo + BAND_SCALE;
        let poly = clip_poly(&clip_poly(&tri, lo, true), hi, false);
        let Some(&v0) = poly.first() else {
            continue;
        };
        for pair in poly.get(1..).unwrap_or_default().windows(2) {
            let &[v1, v2] = pair else {
                continue;
            };
            if let (Some(p0), Some(p1), Some(p2)) = (v_px(v0), v_px(v1), v_px(v2)) {
                facets.push(ChartFacet::new([p0, p1, p2], color));
            }
        }
    }
}

/// Splits a wireframe grid edge `a -> b` at every elevation band boundary and emits colored
/// [`ChartStroke`] sub-segments.
fn push_wire_edge(
    a: GridVertex,
    b: GridVertex,
    band_colors: &[[u8; 3]],
    stroke_w: PixelLength,
    strokes: &mut Vec<ChartStroke>,
) {
    let (lo_v, hi_v) = if a.value <= b.value { (a, b) } else { (b, a) };
    let count = band_colors.len();
    if count == 0 {
        return;
    }
    let b0 = usize::try_from((lo_v.value / BAND_SCALE).max(0))
        .unwrap_or(0)
        .min(count - 1);
    let b1 = usize::try_from((hi_v.value / BAND_SCALE).max(0))
        .unwrap_or(0)
        .min(count - 1);
    let mut start = lo_v;
    for band in b0..=b1 {
        let hi_t = i128::try_from(band + 1).unwrap_or(1) * BAND_SCALE;
        let end = if band < b1 && hi_t < hi_v.value {
            interp_vertex(lo_v, hi_v, hi_t)
        } else {
            hi_v
        };
        if let (Some(&[r, g, b]), Some(p0), Some(p1)) =
            (band_colors.get(band), v_px(start), v_px(end))
        {
            let toned = tone(Rgb { r, g, b }, CHART_COLUMN_3D_LINE_TONE);
            strokes.push(ChartStroke::new(p0, p1, stroke_w, toned));
        }
        start = end;
    }
}

/// Emits contour isoline strokes inside a surface sub-triangle at every elevation band boundary
/// `k * BAND_SCALE` (`k in 1..band_colors.len()`), colored by the band `band_colors[k - 1]` whose
/// upper boundary is `t`.
fn push_contour_isolines(
    [t0, t1, t2]: [GridVertex; 3],
    band_colors: &[[u8; 3]],
    stroke_w: PixelLength,
    strokes: &mut Vec<ChartStroke>,
) {
    let vmin = t0.value.min(t1.value).min(t2.value);
    let vmax = t0.value.max(t1.value).max(t2.value);
    for (k, &[r, g, b]) in
        (1_usize..).zip(band_colors.iter().take(band_colors.len().saturating_sub(1)))
    {
        let t = i128::try_from(k).unwrap_or(0) * BAND_SCALE;
        if vmax < t || vmin >= t {
            continue;
        }
        let mut hits = Vec::with_capacity(2);
        for (u, v) in [(t0, t1), (t1, t2), (t2, t0)] {
            let crosses = (u.value < t && v.value >= t) || (v.value < t && u.value >= t);
            if crosses {
                hits.push(interp_vertex(u, v, t));
            }
        }
        if let &[p, q] = hits.as_slice()
            && let (Some(p0), Some(p1)) = (v_px(p), v_px(q))
        {
            let toned = tone(Rgb { r, g, b }, CHART_COLUMN_3D_LINE_TONE);
            strokes.push(ChartStroke::new(p0, p1, stroke_w, toned));
        }
    }
}
