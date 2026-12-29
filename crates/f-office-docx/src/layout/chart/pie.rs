//! A drawn pie, on a target whose plot rules draw pies: the largest circle centered in its plot
//! area ([`Layout::pie_plot`]), cut into one slice for each point of its first series. The
//! slices start at the first slice angle, clockwise from the top, and go on clockwise in the
//! points' order, each as wide as its value's share of the values' sum. The title and the
//! legend stand as a column chart's; the legend names the points. A 3-D pie is one picture of
//! its plot area ([`PiePicture`]).

use std::borrow::Cow;

use f_office_drawingml::color::{DrawColor, SchemeColors};
use f_office_drawingml::custom::circle_arc;
use f_office_drawingml::gradient::LinearGradient;
use f_office_drawingml::pattern::PatternFill;
use f_office_drawingml::shape::ShapeLook;
use f_office_effects::{
    Angle, GradientStop, Picture, Pie, PixelLength, Scene, Share, Slice, SliceGradient,
};
use f_office_paint::{
    FillRule, Group, GroupClip, GroupPlaces, Image, ImageColor, ImageFormat, ImageItem,
    InkConversion, Item, Opacity, PathCommand, Point, stroke,
};
use f_office_units::binary::Binary64;
use f_office_units::fixed;
use f_office_units::scale::{DEGREE, DRAWING_WHOLE, FULL_TURN, PERCENT, QUARTER_TURN, THOUSANDTHS};
use f_office_units::{Edges, Length, div_round_i128};

use super::bars::{SHARE_EXPONENT, SHARE_SCALE};
use super::best_fit::{
    BestFitPlace, FitText, TopPlane, best_fit, best_fit_3d_classified, best_fit_classified,
    on_frame_pixels,
};
use super::labels::{
    LabelPoint, LineSpan, ShapedLabel, apply_point_layout, category_name_at, label_box_size,
    resolve_point_label, turned_box_origin, turned_box_top_left, written_plain_text,
};
use super::leaders::{AnnularSlice, LabelLeader};
use super::legend::KeyFill;
use super::{DrawnParts, LabelLines, UnitParts, decimal_top_power, path, scale_decimal_to};
use crate::chart::{
    Columns, DataLabelPosition, DataLabelText, DataLabelTurn, Decimal, LabelFormat, LeaderLines,
    LegendPlace, PercentMode, PieExplosion, PieLabelPlace, PieView, PlotPlace, PointLabelLayout,
    Series, SeriesFill, SeriesLabels, SeriesShadows, SliceFill, SliceOutline, Title,
};
use crate::configuration::NumberSeparators;
use crate::layout::decisions::{self, SliceStroke, SolidPaint};
use crate::layout::shadow::{self, ChartShadow};
use crate::layout::{Layout, pattern_fills};
use crate::params::{
    CHART_BAR_LEADER_WIDTH, CHART_LEADER_BEND, CHART_LEADER_LEAST_GAPS, CHART_LEADER_SIDE_GAP,
    CHART_LEADER_WIDTH, CHART_LINES_UNTITLED_TOP, CHART_PIE_3D_LABEL_UNITS, CHART_PIE_3D_MARGIN,
    CHART_PIE_3D_PIXELS_PER_INCH, CHART_PIE_3D_SHADOW_RIM, CHART_PIE_3D_THICKNESS,
    CHART_PIE_INNER_END_GAP, CHART_PIE_OUTER_END_ACROSS, CHART_PIE_OUTER_END_DOWN,
    CHART_PIE_OUTER_END_SLIDE, CHART_PIE_OUTER_END_WIDTH, CHART_PIE_OUTSIDE_LABEL_SHARE,
    CHART_PLOT_RIGHT, CHART_TITLE_TOP,
};

/// The fills and the outlines of a pie's slices, in the order of its points.
type SliceLooks<'a> = (&'a [SliceFill], &'a [Option<SliceOutline>]);

/// Resolved paint for one pie slice before emitting vector paths or a 3-D effect scene.
#[derive(Clone)]
pub(super) enum SlicePaint<'a> {
    Solid(SolidPaint),
    Gradient(Cow<'a, LinearGradient>),
    Pattern(&'a PatternFill),
}

impl SlicePaint<'_> {
    /// The item that fills the path of `commands` with this paint, a gradient over the box from
    /// the first to the second of `bounds`, or `None` when a color does not resolve.
    pub(super) fn item(
        &self,
        commands: Vec<PathCommand>,
        bounds: (Point, Point),
        scheme: &SchemeColors,
    ) -> Option<Item> {
        Some(match self {
            Self::Solid(paint) => paint.layered_item(path(commands, paint.color)),
            Self::Gradient(gradient) => {
                Item::Gradient(gradient.fill_path(commands, FillRule::NonZero, bounds, scheme)?)
            }
            Self::Pattern(pattern) => pattern_fills::tiling(
                commands,
                FillRule::NonZero,
                pattern_fills::picture(pattern, scheme)?,
            ),
        })
    }
}

impl Layout<'_> {
    /// The items of the pie `chart`, whose first slice starts at `first_angle` degrees and
    /// whose slices take `fills` in the points' order, seen in `view` for a 3-D pie, with its
    /// data labels at `place` and its slice pull-outs `explosion`, and the text it draws, or
    /// `None` when it has no room, an unsupported manual layout mode, or a value below 0, whose
    /// slice these rules do not place. Automatic layouts shrink the pie when `place.outside()`;
    /// manual layouts keep the full box (`PlotPlace::Manual`) for 2-D and 3-D pies alike. A 2-D
    /// pie joins each label that a manual layout moves to its slice with a leader line of
    /// `leaders` where [`leader_points`] draws one. A 2-D pie's slices cast their shadows before
    /// the first slice ([`Self::slice_shadows`]).
    pub(super) fn pie(
        &mut self,
        chart: &Columns,
        (first_angle, view, (fills, outlines), place): (
            i64,
            Option<PieView>,
            SliceLooks<'_>,
            PieLabelPlace,
        ),
        (explosion, leaders): (&PieExplosion, Option<&LeaderLines>),
        frame: Edges<Length>,
    ) -> Option<(Vec<Item>, DrawnParts)> {
        let (plot, legend_plot) = self.pie_plot(chart, frame)?;
        let series = chart.series.first()?;
        let angles = slice_angles(&series.values, first_angle)?;
        let paints = if view.is_some() {
            self.slice_paints(fills)?
        } else {
            self.styled_slice_paints(chart, 0, fills)?
        };
        let strokes = self.slice_strokes(outlines);
        let slice_outlines = !strokes.contains(&SliceStroke::LeftOut);
        let mut items = Vec::with_capacity(angles.len() * 2 + strokes.len() + 2);
        let shrinks = place.outside() && chart.plot_place == PlotPlace::Automatic;
        let scheme = &self.shaper.theme().shapes.colors;
        let labels = if let Some(view) = view {
            let picture = PiePicture::of(
                picture_plot(plot, shrinks)?,
                view,
                &angles,
                (&paints, &strokes),
                &explosion.slices,
                scheme,
            )?
            .with_rim(self.pie_3d_rim(chart, &angles));
            items.push(picture.item());
            self.pie_labels(
                chart,
                series,
                (
                    PieSlices::of(&angles, &explosion.slices, PieLabelFills::Slices(fills)),
                    frame,
                ),
                (
                    PieLabelPlace::BestFit,
                    leaders,
                    Some(PieSurface::Picture(&picture)),
                ),
                |(bisector, swing), pull, room, eff| {
                    if eff == PieLabelPlace::BestFit {
                        let text = picture.best_fit((bisector, swing), pull, &room.text)?;
                        return room.best_fit_center(text, frame);
                    }
                    picture.label_box_center(eff, bisector, pull, room.size)
                },
            )
        } else {
            let (center, base_radius) = circle_of(plot, shrinks)?;
            let radius = exploded_radius(base_radius, explosion.series)?;
            let mut slices = pie_slices(
                (center, radius),
                &angles,
                (&paints, &strokes),
                &explosion.slices,
                scheme,
            )?;
            items.extend(self.slice_shadows(chart, 0, &slices, frame));
            self.apply_slice_bevels(chart, 0, &mut slices);
            items.extend(slices.into_iter().flat_map(|(_, drawn)| drawn));
            self.pie_labels(
                chart,
                series,
                (
                    PieSlices::of(&angles, &explosion.slices, PieLabelFills::Slices(fills)),
                    frame,
                ),
                (
                    PieLabelPlace::BestFit,
                    leaders,
                    Some(PieSurface::Circle(center, radius)),
                ),
                |(bisector, swing), pull, room, eff| {
                    let apex = slice_center(center, radius, bisector, pull)?;
                    if eff == PieLabelPlace::BestFit {
                        let text = best_fit((apex, radius), (bisector, swing), &room.text)?;
                        return room.best_fit_center(text, frame);
                    }
                    box_center(eff, (apex, radius), bisector, room.size)
                },
            )
        };
        let data_labels = labels.map(|labels| items.extend(labels)).is_some();
        let (axes_and_legend, extra) = self.radial_chrome(chart, legend_plot, frame);
        items.extend(extra);
        Some((
            items,
            DrawnParts {
                axes_and_legend,
                data_labels,
                slice_outlines,
                units: UnitParts::ALL,
            },
        ))
    }

    /// How far the disc under a 3-D pie whose slices' starts and swings are `angles` reaches beyond
    /// it: `None` unless the file writes a shadow for a slice, on a target that draws the shadows of
    /// a chart's shapes. The shadow itself is not drawn. What the chart's style gives is not
    /// measured.
    fn pie_3d_rim(&self, chart: &Columns, angles: &[(i64, i64)]) -> Option<Share> {
        let shadowed = decisions::chart_shadows(&self.context.quirks)
            && (angles.iter().enumerate())
                .filter(|(_, (_, swing))| *swing != 0)
                .any(|(point, _)| {
                    SeriesShadows::resolve_point(&chart.series_shadows, 0, point, None).is_some()
                });
        let (rim, whole) = CHART_PIE_3D_SHADOW_RIM;
        shadowed.then(|| Share::ratio(rim, whole)).flatten()
    }

    /// The outer shadows that the slices `slices` of a series of shadows `shadows` cast, in
    /// the order of the slices, on a target that draws the shadows of a chart's shapes
    /// ([`decisions::chart_shadows`]): each slice casts the shadow of its point
    /// ([`crate::chart::SeriesEffects::resolve_point`]). The pictures lie inside the chart's frame `frame` drawn
    /// inward to the layout device's dots, and the paths of opaque shadows without a blur are
    /// not clipped. Empty on another target or for a series without shadows.
    fn slice_shadows(
        &self,
        chart: &Columns,
        series_idx: usize,
        slices: &[(usize, Vec<Item>)],
        frame: Edges<Length>,
    ) -> Vec<Item> {
        if !decisions::chart_shadows(&self.context.quirks) {
            return Vec::new();
        }
        let style = chart.style_effects(&self.shaper.theme().shapes);
        if style.shadow.is_none() && chart.series_shadows.get(series_idx).is_none() {
            return Vec::new();
        }
        let clip = self.frame_shadow_clip(frame);
        let mut drawn = Vec::new();
        let mut pictures = Vec::new();
        let close = |pictures: &mut Vec<Item>, drawn: &mut Vec<Item>| {
            if !pictures.is_empty() {
                drawn.push(Item::Group(Group {
                    clip: Some(GroupClip::rect(
                        clip.left,
                        clip.top,
                        clip.width(),
                        clip.height(),
                    )),
                    items: std::mem::take(pictures),
                    places: GroupPlaces::Own,
                    opacity: f_office_paint::Opacity::FULL,
                    mask: None,
                }));
            }
        };
        for (index, items) in slices {
            let Some(shadow) = crate::chart::SeriesEffects::resolve_point(
                &chart.series_shadows,
                series_idx,
                *index,
                style.shadow.as_ref(),
            ) else {
                continue;
            };
            match self.chart_shadow(shadow, clip, items) {
                Some(ChartShadow::Picture(picture)) => pictures.push(picture),
                Some(ChartShadow::Paths(paths)) => {
                    close(&mut pictures, &mut drawn);
                    drawn.extend(paths);
                }
                None => {}
            }
        }
        close(&mut pictures, &mut drawn);
        drawn
    }

    /// Replaces the filled vector item (`drawn[0]`) of each beveled slice with its 2-D
    /// `Scene::Bevel` picture, preserving any outline item that follows it.
    fn apply_slice_bevels(
        &self,
        chart: &Columns,
        series_idx: usize,
        slices: &mut [(usize, Vec<Item>)],
    ) {
        if !decisions::chart_shadows(&self.context.quirks) {
            return;
        }
        let style = chart.style_effects(&self.shaper.theme().shapes);
        if style.bevel.is_none() && chart.series_bevels.get(series_idx).is_none() {
            return;
        }
        for (index, drawn) in slices {
            let Some(&bevel) = crate::chart::SeriesEffects::resolve_point(
                &chart.series_bevels,
                series_idx,
                *index,
                style.bevel.as_ref(),
            ) else {
                continue;
            };
            if let Some(fill_item) = drawn.first_mut()
                && let Some(beveled) = shadow::bevel_item_for(fill_item, bevel)
            {
                *fill_item = beveled;
            }
        }
    }

    /// How the target strokes the outline of each slice whose outline is in `outlines`
    /// ([`decisions::slice_stroke`]).
    pub(super) fn slice_strokes(&self, outlines: &[Option<SliceOutline>]) -> Vec<SliceStroke> {
        let theme = &self.shaper.theme().shapes;
        outlines
            .iter()
            .map(|outline| decisions::slice_stroke(&self.context.quirks, outline.as_ref(), theme))
            .collect()
    }

    /// How the target strokes the outline of each doughnut slice whose look is in `outlines`.
    fn doughnut_strokes(&self, outlines: &[Option<ShapeLook>]) -> Vec<SliceStroke> {
        let theme = &self.shaper.theme().shapes;
        outlines
            .iter()
            .map(|look| {
                look.as_ref()
                    .and_then(|look| look.line(theme))
                    .filter(|&(_, _, width)| width > Length::ZERO)
                    .map_or(SliceStroke::None, |(rgb, alpha, width)| {
                        SliceStroke::Round {
                            paint: decisions::translucent_paint(&self.context.quirks, (rgb, alpha)),
                            width,
                        }
                    })
            })
            .collect()
    }

    /// The items of the doughnut `chart`, whose first slice starts at `first_angle` degrees and
    /// whose inner hole is `hole_size` percent of the outer diameter (`0` draws a solid circle),
    /// with one concentric ring per series from inside out (including all-zero spacer rings, which
    /// keep their radial band empty) and centered data labels at each ring's midpoint with frame
    /// clamping and leader lines when moved. Automatic layouts shrink the outer circle by
    /// [`CHART_PIE_OUTSIDE_LABEL_SHARE`] whenever any series shows data labels; manual layouts
    /// keep their box size while the legend stays beside the automatic plot area. The shadows
    /// of all rings' slices come before every ring ([`Self::slice_shadows`]).
    pub(super) fn doughnut(
        &mut self,
        chart: &Columns,
        (first_angle, hole_size, ring_outlines): (i64, u32, &[Vec<Option<ShapeLook>>]),
        frame: Edges<Length>,
    ) -> Option<(Vec<Item>, DrawnParts)> {
        let (plot, legend_plot) = self.pie_plot(chart, frame)?;
        let shrinks = chart.plot_place == PlotPlace::Automatic
            && chart
                .series
                .iter()
                .any(|series| !matches!(series.labels, SeriesLabels::Hidden));
        let (center, outer) = circle_of(plot, shrinks)?;
        let hole = outer.checked_mul(i64::from(hole_size))?.div_round(PERCENT);
        let band = outer - hole;
        let rings = i64::try_from(chart.series.len()).ok().filter(|&n| n > 0)?;
        let mut items = Vec::with_capacity(chart.categories * chart.series.len() * 2 + 2);
        let mut shadows = Vec::new();
        let mut labels = Vec::new();
        let mut data_labels = true;
        for (index, series) in chart.series.iter().enumerate() {
            let idx = i64::try_from(index).ok()?;
            let r_in = hole + band.checked_mul(idx)?.div_round(rings);
            let r_out = hole + band.checked_mul(idx + 1)?.div_round(rings);
            let angles = doughnut_ring_angles(&series.values, first_angle)?;
            let SeriesFill::Points(fills) = &series.fill else {
                return None;
            };
            let paints = self.doughnut_slice_paints(chart, index, fills)?;
            let strokes =
                self.doughnut_strokes(ring_outlines.get(index).map_or(&[], Vec::as_slice));
            let scheme = &self.shaper.theme().shapes.colors;
            let mut slices =
                doughnut_slices((center, r_in, r_out), &angles, (&paints, &strokes), scheme)?;
            shadows.extend(self.slice_shadows(chart, index, &slices, frame));
            self.apply_slice_bevels(chart, index, &mut slices);
            items.extend(slices.into_iter().flat_map(|(_, drawn)| drawn));
            let drawn = self.doughnut_labels(
                chart,
                series,
                (&angles, fills),
                (center, r_in, r_out, frame),
            );
            if let Some(drawn) = drawn {
                labels.extend(drawn);
            } else {
                data_labels = false;
            }
        }
        items.extend(labels);
        let (axes_and_legend, extra) = self.radial_chrome(chart, legend_plot, frame);
        items.extend(extra);
        shadows.extend(items);
        Some((
            shadows,
            DrawnParts {
                axes_and_legend,
                data_labels,
                slice_outlines: true,
                units: UnitParts::ALL,
            },
        ))
    }

    /// Data labels of one doughnut ring centered on `(center, r_mid)` along each slice's bisector,
    /// with frame clamping and `bar_leader_points` leader lines when moved outside its annular slice.
    fn doughnut_labels(
        &mut self,
        chart: &Columns,
        series: &Series,
        (angles, fills): (&[(i64, i64)], &[DrawColor]),
        (center, r_in, r_out, frame): (Point, Length, Length, Edges<Length>),
    ) -> Option<Vec<Item>> {
        let series_labels = match &series.labels {
            SeriesLabels::Hidden => return Some(Vec::new()),
            SeriesLabels::Values(labels) => labels,
            SeriesLabels::Other => return None,
        };
        let r_mid = Length::from_units(r_in.units().midpoint(r_out.units()));
        let percents = SlicePercents::of(series, series_labels);
        let mut items = Vec::with_capacity(series.values.len());
        for (idx, (value, &(start, swing))) in series.values.iter().zip(angles).enumerate() {
            let Some(value) = *value else {
                continue;
            };
            let Some((labels, rich_lines, layout)) = resolve_point_label(series_labels, idx) else {
                continue;
            };
            let percent = percents
                .at(
                    (&labels.parts.percent, &series_labels.parts.percent),
                    (&series.values, idx),
                )
                .ok()?;
            let point = LabelPoint {
                series_name: series.name.as_deref(),
                category_name: category_name_at(chart, idx),
                category_index: idx,
                value,
                bubble_size: None,
                percent,
                rich_lines,
            };
            let anchor = circle_arc(center, r_mid, [start + swing / 2, 0])?.0;
            let key_fill = fills.get(idx).map(KeyFill::Color);
            let slice = AnnularSlice {
                center,
                inner: r_in,
                outer: r_out,
                start_angle: start,
                swing,
            };
            let leader = series_labels
                .leader_lines
                .as_ref()
                .map(|lines| LabelLeader::doughnut(lines, anchor, slice));
            self.push_resolved_label(
                &mut items,
                (labels, &point, key_fill),
                (layout, frame, leader),
                |extent, lines| {
                    let (room, auto_height) = label_box_size(
                        (extent.width, extent.line_count),
                        (labels.insets, lines),
                        labels.turn,
                    )?;
                    let height = extent.manual_height.unwrap_or(auto_height);
                    Some(turned_box_origin(
                        (
                            anchor.x - room.div_toward_zero(2),
                            anchor.y - height.div_toward_zero(2),
                        ),
                        (room, height),
                        (extent.width, labels.insets, lines),
                        labels.turn,
                    ))
                },
            )?;
        }
        Some(items)
    }

    /// Title and legend items for a radial chart (pie or doughnut), plus whether both drew.
    pub(super) fn radial_chrome(
        &mut self,
        chart: &Columns,
        legend_plot: Edges<Length>,
        frame: Edges<Length>,
    ) -> (bool, Vec<Item>) {
        let mut items = Vec::new();
        let title = chart.title.as_ref().map_or(Some(()), |title| {
            self.chart_title(title, frame)
                .map(|lines| items.extend(lines))
        });
        let legend = chart.legend.map_or(Some(()), |_| {
            self.chart_legend(chart, legend_plot, frame)
                .map(|legend| items.extend(legend))
        });
        (title.is_some() && legend.is_some(), items)
    }

    /// Resolves `fills` into solid paints ([`decisions::translucent_paint`]) or linear gradient
    /// references, or `None` when any solid color does not resolve.
    pub(super) fn slice_paints<'a>(&self, fills: &'a [SliceFill]) -> Option<Vec<SlicePaint<'a>>> {
        let theme = &self.shaper.theme().shapes;
        fills
            .iter()
            .map(|fill| match fill {
                SliceFill::Color(color) => {
                    let color = color.resolve(&theme.colors)?;
                    Some(SlicePaint::Solid(decisions::translucent_paint(
                        &self.context.quirks,
                        color,
                    )))
                }
                SliceFill::Gradient(gradient) => {
                    Some(SlicePaint::Gradient(Cow::Borrowed(gradient)))
                }
                SliceFill::Pattern(pattern) => Some(SlicePaint::Pattern(pattern)),
            })
            .collect()
    }

    /// Resolves 2-D pie `fills`, upgrading automatic style colors through the theme's
    /// `a:fillStyleLst` gradient when `chart.style_fill_index` is set.
    fn styled_slice_paints<'a>(
        &self,
        chart: &Columns,
        series_idx: usize,
        fills: &'a [SliceFill],
    ) -> Option<Vec<SlicePaint<'a>>> {
        let theme = &self.shaper.theme().shapes;
        fills
            .iter()
            .enumerate()
            .map(|(index, fill)| match fill {
                SliceFill::Color(color) => {
                    if let Some(fill_idx) = chart.style_fill_index
                        && chart.is_point_auto_fill(series_idx, index)
                        && let Some(grad) = theme.fill_style_linear_gradient(fill_idx, color)
                    {
                        return Some(SlicePaint::Gradient(Cow::Owned(grad)));
                    }
                    let color = color.resolve(&theme.colors)?;
                    Some(SlicePaint::Solid(decisions::translucent_paint(
                        &self.context.quirks,
                        color,
                    )))
                }
                SliceFill::Gradient(gradient) => {
                    Some(SlicePaint::Gradient(Cow::Borrowed(gradient)))
                }
                SliceFill::Pattern(pattern) => Some(SlicePaint::Pattern(pattern)),
            })
            .collect()
    }

    /// Resolves doughnut ring `fills`, upgrading automatic style colors through `a:fillStyleLst`.
    fn doughnut_slice_paints(
        &self,
        chart: &Columns,
        series_idx: usize,
        fills: &[DrawColor],
    ) -> Option<Vec<SlicePaint<'static>>> {
        let theme = &self.shaper.theme().shapes;
        fills
            .iter()
            .enumerate()
            .map(|(index, fill)| {
                if let Some(fill_idx) = chart.style_fill_index
                    && chart.is_point_auto_fill(series_idx, index)
                    && let Some(grad) = theme.fill_style_linear_gradient(fill_idx, fill)
                {
                    return Some(SlicePaint::Gradient(Cow::Owned(grad)));
                }
                let color = fill.resolve(&theme.colors)?;
                Some(SlicePaint::Solid(decisions::translucent_paint(
                    &self.context.quirks,
                    color,
                )))
            })
            .collect()
    }

    /// The data labels `labels` of a pie's `values` on their slices `slices`: none when
    /// they are hidden; else each label's text, at the labels' size and font in a text box with
    /// their insets and the face's single line, after the legend key in its slice's fill where
    /// the label shows it ([`Layout::shaped_label`]), stands with the box's center where
    /// `box_center` puts it for its slice's bisector and swing, pull-out, room ([`LabelRoom`]) and
    /// effective radial place, and its baseline the single line's ascent below the box's top
    /// inset. A point whose
    /// effective place is [`PieLabelPlace::BestFit`] and that carries a manual layout
    /// (`PointLabelLayout::Offset` or `PointLabelLayout::Edge`) anchors at
    /// [`PieLabelPlace::OuterEnd`] before applying the manual layout and clamping the text box
    /// inside `frame`; an unmoved `BestFit` point stands where `box_center` puts it at the best
    /// fit, which is `None` where its rules give no place. Zero-swing slices (`0`) place
    /// their label at `start` when shown and are skipped cleanly when deleted. With `leaders`,
    /// an upright label that a manual layout moves gets the leader line of [`leader_points`]
    /// from its slice's arc, before its text.
    fn pie_labels(
        &mut self,
        chart: &Columns,
        series: &Series,
        (slices, frame): (PieSlices<'_>, Edges<Length>),
        (default_place, leaders, surface): (
            PieLabelPlace,
            Option<&LeaderLines>,
            Option<PieSurface<'_>>,
        ),
        box_center: impl Fn((i64, i64), u32, &LabelRoom, PieLabelPlace) -> Option<Point>,
    ) -> Option<Vec<Item>> {
        let series_labels = match &series.labels {
            SeriesLabels::Hidden => return Some(Vec::new()),
            SeriesLabels::Values(labels) => labels,
            SeriesLabels::Other => return None,
        };
        let series_place = pie_place_of(series_labels.position).unwrap_or(default_place);
        let percents = SlicePercents::of(series, series_labels);
        let pie_leaders =
            surface.and_then(|surface| leaders.map(|lines| PieLeaders { lines, surface }));
        let mut items = Vec::with_capacity(series.values.len());
        for (idx, ((value, &(start, swing)), &pull)) in series
            .values
            .iter()
            .zip(slices.angles)
            .zip(slices.explosions)
            .enumerate()
        {
            let Some(value) = *value else {
                continue;
            };
            let Some((labels, rich_lines, layout)) = resolve_point_label(series_labels, idx) else {
                continue;
            };
            let percent = percents
                .at(
                    (&labels.parts.percent, &series_labels.parts.percent),
                    (&series.values, idx),
                )
                .ok()?;
            let insets = labels.insets;
            let point = LabelPoint {
                series_name: series.name.as_deref(),
                category_name: category_name_at(chart, idx),
                category_index: idx,
                value,
                bubble_size: None,
                percent,
                rich_lines,
            };
            let key_fill = slices.fills.key_at(idx);
            let slice = (start + swing / 2, swing);
            let label = self.fit_pie_label(
                (labels, &point, layout),
                (frame, key_fill),
                (series_place, surface, slice, pull),
            )?;
            let spans = label.line_spans();
            let place = place_pie_point_label(
                (&label, &spans, labels, layout),
                (frame, series_place, slice, pull),
                &box_center,
            )?;
            let text_dy = label.vertical_text_offset()?;
            items.extend(self.label_leader(
                pie_leaders,
                (&layout, labels.turn),
                (start + swing / 2, pull),
                ((place.0, place.1 + text_dy), label.width()),
                (label.lines, &spans, insets),
            ));
            if let Some(box_look) = labels.box_look.as_deref()
                && let Some(rect) = label.label_box_rect(place, insets)
            {
                self.push_label_box(box_look, rect, frame, &mut items);
            }
            label.push(&mut items, place, self.label_looks())?;
        }
        Some(items)
    }

    /// Shapes a pie data label, narrowing its automatic word-wrap width step by step for upright
    /// automatic `BestFit` labels that overflow their slice at the default fifth-of-frame width.
    /// Returns the widest narrower wrap that fits inside the slice, or falls back to the initial
    /// fifth-of-frame wrap when no wrap fits inside (so outside placement uses the default wrap).
    fn fit_pie_label<'a>(
        &mut self,
        (labels, point, layout): (&DataLabelText, &LabelPoint<'_>, PointLabelLayout),
        (frame, key_fill): (Edges<Length>, Option<KeyFill<'a>>),
        (series_place, surface, slice, pull): (
            PieLabelPlace,
            Option<PieSurface<'_>>,
            (i64, i64),
            u32,
        ),
    ) -> Option<ShapedLabel<'a>> {
        let initial = self.shaped_label((labels, point), (frame, key_fill))?;
        let eff = pie_place_of(labels.position).unwrap_or(series_place);
        let Some(surface) = surface else {
            return Some(initial);
        };
        let sides = labels.insets.left + labels.insets.right;
        if eff != PieLabelPlace::BestFit
            || layout != PointLabelLayout::Automatic
            || labels.turn != DataLabelTurn::None
            || labels.manual_size.is_some()
            || decisions::chart_label_wrap(&self.context.quirks, frame.right - frame.left, sides)
                .is_none()
        {
            return Some(initial);
        }
        let fits_inside = |candidate: &ShapedLabel<'_>| {
            let spans = candidate.line_spans();
            let room = LabelRoom::of(
                (candidate.width(), &spans),
                (labels.insets, candidate.lines),
                (labels.turn, labels.box_look.is_some()),
                candidate.manual_outer_size(),
            )?;
            Some(matches!(
                surface.classify(slice, pull, &room.text)?,
                BestFitPlace::Inside(_)
            ))
        };
        if fits_inside(&initial).unwrap_or(true) {
            return Some(initial);
        }
        let mut current_w = initial.text_width();
        while current_w > Length::from_units(1) {
            let limit = current_w - Length::from_units(1);
            let Some(cand) =
                self.shaped_label_wrapped((labels, point), (frame, key_fill), Some(limit))
            else {
                break;
            };
            let cand_w = cand.text_width();
            if cand_w >= current_w {
                break;
            }
            if fits_inside(&cand).unwrap_or(false) {
                return Some(cand);
            }
            current_w = cand_w;
        }
        Some(initial)
    }

    /// The items of the leader line of a label of a pie whose labels show `leaders`, when its
    /// layout `layout` moves it and its text is not turned (`turn`): the line from the slice
    /// whose bisector lies at `bisector` and that is pulled out by `pull` percent to the label's
    /// text, whose first baseline starts at `place` and that is `width` wide, on lines of
    /// `lines` that reach across as `spans` says, in a text box with `insets`
    /// ([`PieLeaders::points`]); none otherwise, or when a length overflows.
    fn label_leader(
        &self,
        leaders: Option<PieLeaders<'_>>,
        (layout, turn): (&PointLabelLayout, DataLabelTurn),
        slice: (i64, u32),
        (place, width): ((Length, Length), Length),
        (lines, spans, insets): (LabelLines, &[LineSpan], Edges<Length>),
    ) -> Vec<Item> {
        let moved = *layout != PointLabelLayout::Automatic && turn == DataLabelTurn::None;
        let label = LeaderLabel {
            place,
            width,
            lines,
            spans,
            insets,
        };
        leaders
            .filter(|_| moved)
            .and_then(|leaders| {
                let points = leaders.points(slice, label)?;
                self.leader_items(leaders.lines, &points, leaders.default_width())
            })
            .unwrap_or_default()
    }
}

/// Computes the final text origin of one pie/doughnut point's shaped data label, applying
/// `box_center` and per-point manual layout. The target keeps a label at the outer
/// end, and one that a manual layout moves, inside the chart's frame, and starts a moved one at
/// the best fit from the outer end.
fn place_pie_point_label(
    (label, spans, labels, layout): (
        &ShapedLabel<'_>,
        &[LineSpan],
        &DataLabelText,
        PointLabelLayout,
    ),
    (frame, series_place, slice, pull): (Edges<Length>, PieLabelPlace, (i64, i64), u32),
    box_center: &impl Fn((i64, i64), u32, &LabelRoom, PieLabelPlace) -> Option<Point>,
) -> Option<(Length, Length)> {
    let insets = labels.insets;
    let lines = label.lines;
    let width = label.width();
    let label_room = LabelRoom::of(
        (width, spans),
        (insets, lines),
        (labels.turn, labels.box_look.is_some()),
        label.manual_outer_size(),
    )?;
    let (room, height) = label_room.size;
    let eff = pie_place_of(labels.position).unwrap_or(series_place);
    let moved = layout != PointLabelLayout::Automatic;
    let anchor = if moved && eff == PieLabelPlace::BestFit {
        PieLabelPlace::OuterEnd
    } else {
        eff
    };
    let middle = box_center(slice, pull, &label_room, anchor)?;
    let auto_place = turned_box_origin(
        (
            middle.x - room.div_toward_zero(2),
            middle.y - height.div_toward_zero(2),
        ),
        (room, height),
        (width, insets, lines),
        labels.turn,
    );
    let placed = apply_point_layout(
        auto_place,
        layout,
        frame,
        (width, label.line_count, labels.turn),
        (insets, lines),
        label.manual_height(),
    )?;
    Some(if moved || eff == PieLabelPlace::OuterEnd {
        clamp_label_to_frame(
            placed,
            (room, height),
            frame,
            (width, insets, lines),
            labels.turn,
        )
    } else {
        placed
    })
}

/// The geometry surface of a pie chart (2-D circle or 3-D projected picture), used for leader
/// line anchor geometry and `BestFit` slice-interior classification.
#[derive(Clone, Copy)]
enum PieSurface<'a> {
    /// A 2-D pie's circle, whose center each pulled-out slice moves along its bisector.
    Circle(Point, Length),
    /// A 3-D pie's projected picture.
    Picture(&'a PiePicture),
}

impl PieSurface<'_> {
    /// Classifies whether `text` fits inside the slice `(bisector, swing)` pulled out by `pull`
    /// percent or falls back outside the pie.
    fn classify(
        self,
        (bisector, swing): (i64, i64),
        pull: u32,
        text: &FitText,
    ) -> Option<BestFitPlace> {
        match self {
            Self::Circle(center, radius) => {
                let apex = slice_center(center, radius, bisector, pull)?;
                best_fit_classified((apex, radius), (bisector, swing), text)
            }
            Self::Picture(picture) => picture.best_fit_classified((bisector, swing), pull, text),
        }
    }
}

/// The leader lines of a pie's moved data labels: their look and the pie surface they start on.
#[derive(Clone, Copy)]
struct PieLeaders<'a> {
    lines: &'a LeaderLines,
    surface: PieSurface<'a>,
}

/// The text of a moved data label that a leader line joins to its slice.
#[derive(Clone, Copy)]
struct LeaderLabel<'a> {
    /// Where the text's first baseline starts.
    place: (Length, Length),
    /// The text's width.
    width: Length,
    /// The lengths of the labels' lines.
    lines: LabelLines,
    /// Where each of the text's lines reaches across from `place`
    /// ([`super::labels::ShapedLabel::line_spans`]).
    spans: &'a [LineSpan],
    /// The insets of the label's text box.
    insets: Edges<Length>,
}

impl PieLeaders<'_> {
    /// The default width of leader lines when `<c:leaderLines>` writes no `<a:ln>`: `1.00 pt` on
    /// 2-D pies and `0.50 pt` on 3-D pies.
    fn default_width(self) -> Length {
        match self.surface {
            PieSurface::Circle(_, _) => CHART_LEADER_WIDTH,
            PieSurface::Picture(_) => CHART_BAR_LEADER_WIDTH,
        }
    }

    /// The points of the leader line ([`leader_points`] or [`leader_polyline`]) from the slice
    /// whose bisector lies at `bisector` and that is pulled out by `pull` percent to the text of
    /// `label`; `None` when the target draws no line.
    fn points(self, (bisector, pull): (i64, u32), label: LeaderLabel<'_>) -> Option<Vec<Point>> {
        let LeaderLabel {
            place,
            width,
            lines,
            spans,
            insets,
        } = label;
        let top = place.1 - lines.single_top;
        let count = i64::try_from(spans.len()).ok()?;
        let min_left = spans
            .iter()
            .flatten()
            .map(|(l, _)| *l)
            .min()
            .unwrap_or(Length::ZERO);
        let max_right = spans
            .iter()
            .flatten()
            .map(|(_, r)| *r)
            .max()
            .unwrap_or(width);
        let text = Edges {
            left: place.0 + min_left,
            top,
            right: place.0 + max_right,
            bottom: top + lines.single_line.checked_mul(count)?,
        };
        let text_box = Edges {
            left: text.left - insets.left,
            top: text.top - insets.top,
            right: text.right + insets.right,
            bottom: text.bottom + insets.bottom,
        };
        let mut line_boxes = Vec::with_capacity(spans.len());
        for (idx, span) in (0_i64..).zip(spans) {
            let Some((left, right)) = *span else {
                continue;
            };
            let baseline = place.1 + lines.single_line.checked_mul(idx)?;
            let line_top = baseline - lines.single_top;
            let line = Edges {
                left: place.0 + left,
                top: line_top,
                right: place.0 + right,
                bottom: line_top + lines.single_line,
            };
            line_boxes.push((line, baseline));
        }
        match self.surface {
            PieSurface::Circle(center, radius) => {
                let circle = (slice_center(center, radius, bisector, pull)?, radius);
                leader_points(circle, bisector, (text, text_box), &line_boxes)
            }
            PieSurface::Picture(picture) => {
                let start = picture.leader_start(bisector, pull)?;
                let center = picture.top_point_at(bisector, Share::ratio(0, 1)?, pull)?;
                leader_polyline(start, center, text, &line_boxes)
            }
        }
    }
}

/// The points of the leader line from the slice whose bisector lies at `bisector` (in 60,000ths
/// of a degree clockwise from the right) in the circle `(center, radius)` to a moved data label
/// whose text stands in `text` (from its left to its right, from its first line's top to its
/// last line's bottom), whose text box is `text_box` and whose lines stand in `lines` (each
/// line's box from its own left side to its right side and over its single line, with the line
/// gap above the ascent, and its baseline); or `None` when the target draws no line.
///
/// The line starts where the bisector meets the circle. When the start lies left or right of
/// the text, it ends beside one of the text's lines ([`leader_end`]), and else on the text's
/// bottom or top straight above or below the start; a start inside the text gets no line. Its
/// bend stands [`CHART_LEADER_BEND`] out from the end, away from the text. The line goes through
/// the bend when the start lies farther out than the bend, and straight to the end when it does
/// not. A label gets no line when its text box meets the disc, when the bend does not lie outward
/// of the start (beyond the tangent of the circle there), or when the start lies less than the
/// first of [`CHART_LEADER_LEAST_GAPS`] beside the text and less than the second above or below
/// it.
pub(super) fn leader_points(
    (center, radius): (Point, Length),
    bisector: i64,
    (text, text_box): (Edges<Length>, Edges<Length>),
    lines: &[(Edges<Length>, Length)],
) -> Option<Vec<Point>> {
    let (start, _) = circle_arc(center, radius, [bisector, 0])?;
    if rect_meets_disc(text_box, (center, radius)) {
        return None;
    }
    leader_polyline(start, center, text, lines)
}

/// The leader polyline from `start` (on a pie's outer rim, whose slice center is `center`) to a
/// moved data label whose text stands in `text` and whose lines stand in `lines`, or `None` when
/// the bend does not point outward from `center` or `start` lies nearer than
/// [`CHART_LEADER_LEAST_GAPS`] to `text`.
fn leader_polyline(
    start: Point,
    center: Point,
    text: Edges<Length>,
    lines: &[(Edges<Length>, Length)],
) -> Option<Vec<Point>> {
    let (end, out) = leader_end(start, text, lines)?;
    let bend = Point {
        x: end.x + CHART_LEADER_BEND.checked_mul(out.0)?,
        y: end.y + CHART_LEADER_BEND.checked_mul(out.1)?,
    };
    let (ahead_x, ahead_y) = (wide(bend.x - start.x), wide(bend.y - start.y));
    let outward = ahead_x * wide(start.x - center.x) + ahead_y * wide(start.y - center.y);
    if outward <= 0 {
        return None;
    }
    let beyond = -(ahead_x * i128::from(out.0) + ahead_y * i128::from(out.1)) > 0;
    let (least_beside, least_above) = CHART_LEADER_LEAST_GAPS;
    let beside = std::cmp::max(text.left - start.x, start.x - text.right);
    let above = std::cmp::max(text.top - start.y, start.y - text.bottom);
    if beside < least_beside && above < least_above {
        return None;
    }
    Some(if beyond {
        vec![start, bend, end]
    } else {
        vec![start, end]
    })
}

/// The end of the leader line that starts at `start` to a label whose text stands in `text`
/// and whose lines stand in `lines` (each line's box and baseline), with the way out from the
/// text there, across and down in units of one. When the start lies left or right of the text,
/// the end lies [`CHART_LEADER_SIDE_GAP`] before the left side or after the right side of one
/// line, on its baseline: of the line whose baseline, from its left side to its right side, lies
/// nearest the point of the lines' boxes nearest the start (the first such line on a tie). Else
/// it lies on the text's bottom or top straight below or above the start. `None` for a start
/// inside the text, or beside a text without a line.
fn leader_end(
    start: Point,
    text: Edges<Length>,
    lines: &[(Edges<Length>, Length)],
) -> Option<(Point, (i64, i64))> {
    let way = if start.x < text.left {
        -1
    } else if start.x > text.right {
        1
    } else {
        let below_or_above = |y: Length| Point { x: start.x, y };
        return if start.y > text.bottom {
            Some((below_or_above(text.bottom), (0, 1)))
        } else if start.y < text.top {
            Some((below_or_above(text.top), (0, -1)))
        } else {
            None
        };
    };
    let near = lines
        .iter()
        .map(|&(line, _)| nearest_in(line, start))
        .min_by_key(|&point| squared_reach(point, start))?;
    let &(line, baseline) = lines.iter().min_by_key(|&&(line, baseline)| {
        let on_baseline = Point {
            x: near.x.max(line.left).min(line.right),
            y: baseline,
        };
        squared_reach(near, on_baseline)
    })?;
    let x = if way < 0 {
        line.left - CHART_LEADER_SIDE_GAP
    } else {
        line.right + CHART_LEADER_SIDE_GAP
    };
    Some((Point { x, y: baseline }, (way, 0)))
}

/// The point of the rectangle `rect` nearest `point`.
fn nearest_in(rect: Edges<Length>, point: Point) -> Point {
    Point {
        x: point.x.max(rect.left).min(rect.right),
        y: point.y.max(rect.top).min(rect.bottom),
    }
}

/// The square of the distance from `from` to `to`, in squared units.
fn squared_reach(from: Point, to: Point) -> i128 {
    let (across, down) = (wide(to.x - from.x), wide(to.y - from.y));
    across * across + down * down
}

/// Whether the rectangle `rect` meets the open disc of the circle `(center, radius)`: its point
/// nearest the center lies nearer than the radius.
fn rect_meets_disc(rect: Edges<Length>, (center, radius): (Point, Length)) -> bool {
    let across = wide(
        (rect.left - center.x)
            .max(Length::ZERO)
            .max(center.x - rect.right),
    );
    let down = wide(
        (rect.top - center.y)
            .max(Length::ZERO)
            .max(center.y - rect.bottom),
    );
    across * across + down * down < wide(radius) * wide(radius)
}

/// The units of `length` as a wide integer, whose products of two lengths cannot overflow.
fn wide(length: Length) -> i128 {
    i128::from(length.units())
}

/// Clamps a moved pie label's text anchor so that its text box of `(room, height)` stays inside
/// `frame`.
fn clamp_label_to_frame(
    origin: (Length, Length),
    (room, height): (Length, Length),
    frame: Edges<Length>,
    look: (Length, Edges<Length>, LabelLines),
    turn: DataLabelTurn,
) -> (Length, Length) {
    let (box_left, box_top) = turned_box_top_left(origin, (room, height), look, turn);
    let max_left = (frame.right - room).max(frame.left);
    let max_top = (frame.bottom - height).max(frame.top);
    let clamped = (
        box_left.clamp(frame.left, max_left),
        box_top.clamp(frame.top, max_top),
    );
    turned_box_origin(clamped, (room, height), look, turn)
}

/// Per-slice fills carried into [`Layout::pie_labels`] for legend-key swatches.
#[derive(Clone, Copy)]
enum PieLabelFills<'a> {
    Slices(&'a [SliceFill]),
}

impl<'a> PieLabelFills<'a> {
    fn key_at(self, idx: usize) -> Option<KeyFill<'a>> {
        match self {
            Self::Slices(fills) => fills.get(idx).map(KeyFill::of_slice),
        }
    }
}

/// The slices of a pie whose data labels [`Layout::pie_labels`] draws.
#[derive(Clone, Copy)]
struct PieSlices<'a> {
    /// Each slice's start and swing.
    angles: &'a [(i64, i64)],
    /// Each slice's pull-out.
    explosions: &'a [u32],
    /// Each slice's fill, which the legend key of its label takes.
    fills: PieLabelFills<'a>,
}

impl<'a> PieSlices<'a> {
    /// The slices of the starts and swings `angles`, the pull-outs `explosions` and the fills
    /// `fills`.
    const fn of(angles: &'a [(i64, i64)], explosions: &'a [u32], fills: PieLabelFills<'a>) -> Self {
        Self {
            angles,
            explosions,
            fills,
        }
    }
}

/// The room of a pie's data label on the page: its text box with the insets (`size`), as a width
/// and a height, its text alone, which the best fit places (`text`), and how far the box's center
/// lies from the text's center (`shift`), across and down. An upright label's text is the box of
/// each line that holds text, one win line of the face tall and a single line below the one
/// before, from the top of the first line's win line to the bottom of the last line's; a turned
/// label's text is one box on lines of the face's win line. A label at the best fit stands on
/// whole pixels by the box with the insets around that text (`win_size`), from whose top left
/// corner the drawn box stands `hang` across, so that both boxes share the side that the text
/// hangs from.
pub(super) struct LabelRoom {
    size: (Length, Length),
    text: FitText,
    shift: (Length, Length),
    win_size: (Length, Length),
    hang: Length,
}

impl LabelRoom {
    /// The room of a label of text `width` wide whose lines reach across as `spans` says
    /// ([`super::labels::ShapedLabel::line_spans`]), on lines of `lines`, in a text box with
    /// `insets`, upright or turned by `turn` ([`label_box_size`]). When `has_box` is true (a
    /// visible fill or border on the label's shape box), best-fit placement treats the entire box
    /// rectangle (including insets) as one solid block instead of fitting individual text lines.
    fn of(
        (width, spans): (Length, &[LineSpan]),
        (insets, lines): (Edges<Length>, LabelLines),
        (turn, has_box): (DataLabelTurn, bool),
        manual_outer_size: Option<(Length, Length)>,
    ) -> Option<Self> {
        let line_count = i64::try_from(spans.len()).ok()?;
        let size = match manual_outer_size {
            Some(manual) => manual,
            None => label_box_size((width, line_count), (insets, lines), turn)?,
        };
        let win_lines = LabelLines {
            single_line: lines.line,
            ..lines
        };
        let turned_size = label_box_size((width, line_count), (insets, win_lines), turn)?;
        let turned_height = lines.line.checked_mul(line_count)?;
        let height = match line_count {
            ..=0 => Length::ZERO,
            _ => lines
                .line
                .checked_add(lines.taller_line.checked_mul(line_count - 1)?)?,
        };
        let mut line_boxes = Vec::with_capacity(spans.len());
        for (idx, span) in (0_i64..).zip(spans) {
            let Some((left, right)) = *span else {
                continue;
            };
            let top = lines.taller_line.checked_mul(idx)?;
            line_boxes.push(Edges {
                left,
                top,
                right,
                bottom: top.checked_add(lines.line)?,
            });
        }
        let (text, auto_win_size, shift, hang) = Self::fit_geometry(
            (width, height, turned_height),
            (size, turned_size, insets),
            line_boxes,
            (turn, has_box && manual_outer_size.is_none()),
        );
        let win_size = manual_outer_size.unwrap_or(auto_win_size);
        Some(Self {
            size,
            text,
            shift,
            win_size,
            hang,
        })
    }

    /// Computes `(FitText, win_size, shift, hang)` for `LabelRoom::of`. When `has_box` is true,
    /// best-fit placement treats the full box rectangle (including insets) as one solid block
    /// with zero text-to-box center shift.
    fn fit_geometry(
        (width, height, turned_height): (Length, Length, Length),
        (size, turned_size, insets): ((Length, Length), (Length, Length), Edges<Length>),
        line_boxes: Vec<Edges<Length>>,
        (turn, has_box): (DataLabelTurn, bool),
    ) -> (FitText, (Length, Length), (Length, Length), Length) {
        let half = |low: Length, high: Length| (high - low).div_toward_zero(2);
        let upright_win = (size.0, insets.top + height + insets.bottom);
        let (win_size, hang) = match turn {
            DataLabelTurn::None => (upright_win, Length::ZERO),
            DataLabelTurn::Upward => (turned_size, Length::ZERO),
            DataLabelTurn::Downward => (turned_size, turned_size.0 - size.0),
        };
        if has_box {
            return (
                FitText {
                    size: win_size,
                    lines: Vec::new(),
                },
                win_size,
                (Length::ZERO, Length::ZERO),
                hang,
            );
        }
        let (text, shift) = match turn {
            DataLabelTurn::None => (
                FitText {
                    size: (width, height),
                    lines: line_boxes,
                },
                (
                    half(insets.left, insets.right),
                    half(insets.top, insets.bottom),
                ),
            ),
            DataLabelTurn::Upward => (
                FitText {
                    size: (turned_height, width),
                    lines: Vec::new(),
                },
                (
                    half(insets.top, insets.bottom),
                    half(insets.right, insets.left),
                ),
            ),
            DataLabelTurn::Downward => (
                FitText {
                    size: (turned_height, width),
                    lines: Vec::new(),
                },
                (
                    half(insets.bottom, insets.top),
                    half(insets.left, insets.right),
                ),
            ),
        };
        (text, win_size, shift, hang)
    }

    /// The center of the text box whose text alone is centered at `text`.
    fn centered(&self, text: Point) -> Point {
        Point {
            x: text.x + self.shift.0,
            y: text.y + self.shift.1,
        }
    }

    /// The center of the drawn text box of a label at the best fit whose text is centered at
    /// `text`: the box with the insets around that text has its top left corner
    /// moved onto whole pixels of the chart's `frame` ([`on_frame_pixels`]), and the drawn box
    /// shares the side that the text hangs from. `None` when a place leaves the range of a
    /// length.
    fn best_fit_center(&self, text: Point, frame: Edges<Length>) -> Option<Point> {
        let middle = self.centered(text);
        let corner = on_frame_pixels(
            Point {
                x: middle.x - self.win_size.0.div_toward_zero(2),
                y: middle.y - self.win_size.1.div_toward_zero(2),
            },
            frame,
        )?;
        Some(Point {
            x: corner.x + self.hang + self.size.0.div_toward_zero(2),
            y: corner.y + self.size.1.div_toward_zero(2),
        })
    }
}

/// Maps a point's explicit `DataLabelPosition` onto the radial [`PieLabelPlace`].
const fn pie_place_of(position: DataLabelPosition) -> Option<PieLabelPlace> {
    match position {
        DataLabelPosition::Center => Some(PieLabelPlace::Center),
        DataLabelPosition::InsideEnd => Some(PieLabelPlace::InnerEnd),
        DataLabelPosition::OutsideEnd => Some(PieLabelPlace::OuterEnd),
        DataLabelPosition::BestFit => Some(PieLabelPlace::BestFit),
        _ => None,
    }
}

/// The percents of the slices of one pie or doughnut series that its labels write: the whole
/// percents, and the percents in the percent format of the series' labels.
pub(super) struct SlicePercents {
    integer: Option<Vec<Option<String>>>,
    series_fmt: Option<Vec<Option<String>>>,
}

impl SlicePercents {
    /// The percents of the slices of `series`, whose labels are `series_labels`.
    pub(super) fn of(series: &Series, series_labels: &DataLabelText) -> Self {
        Self {
            integer: slice_percents(&series.values, None),
            series_fmt: match &series_labels.parts.percent {
                PercentMode::Format(fmt) => slice_percents(&series.values, Some(fmt)),
                _ => None,
            },
        }
    }

    /// The percent of slice `idx` of `values` under the percent mode `mode` of its label, whose
    /// series' labels have the percent mode `series_mode`.
    pub(super) fn at(
        &self,
        (mode, series_mode): (&PercentMode, &PercentMode),
        (values, idx): (&[Option<Decimal>], usize),
    ) -> Result<Option<String>, ()> {
        match mode {
            PercentMode::Hidden => Ok(None),
            PercentMode::Integer => Ok(self
                .integer
                .as_deref()
                .ok_or(())?
                .get(idx)
                .ok_or(())?
                .clone()),
            PercentMode::Format(fmt) => {
                if mode == series_mode
                    && let Some(list) = self.series_fmt.as_deref()
                {
                    return Ok(list.get(idx).ok_or(())?.clone());
                }
                let list = slice_percents(values, Some(fmt)).ok_or(())?;
                Ok(list.get(idx).ok_or(())?.clone())
            }
        }
    }
}

/// Formats each pie/doughnut slice's share as a percentage string. When `percent_format` is
/// `None` (default or `"0%"`), gives whole percents that Word moves toward a sum of 100
/// ([`slice_whole_percents`]). When `percent_format` is `Some(fmt)` (such as `"0.0%"`), formats
/// each slice's exact share independently through `fmt`.
pub(super) fn slice_percents(
    values: &[Option<Decimal>],
    percent_format: Option<&LabelFormat>,
) -> Option<Vec<Option<String>>> {
    if values.iter().flatten().all(|value| value.digits == 0) {
        let zero = match percent_format {
            Some(fmt) => written_plain_text(fmt, Decimal::ZERO)?.0,
            None => "0%".to_owned(),
        };
        return Some(
            values
                .iter()
                .map(|value| value.map(|_| zero.clone()))
                .collect(),
        );
    }
    match percent_format {
        Some(fmt) => {
            let (scaled, total) = scaled_slice_totals(values)?;
            slice_formatted_percents(&scaled, total, fmt)
        }
        None => slice_whole_percents(values),
    }
}

/// Maximum decimal span below the largest non-zero slice's leading digit kept when scaling pie
/// values to a common `i128` denominator: derived from `i128::MAX` less the decimal digits of
/// `SHARE_SCALE` and `FULL_TURN` (`38 - 9 - 7 = 22` significant digits, exceeding IEEE-754 `f64`
/// precision while leaving headroom for multiplying by `FULL_TURN * 2` and `SHARE_SCALE`).
const PIE_SCALE_PRECISION: i32 = i128::MAX.ilog10().cast_signed()
    - SHARE_SCALE.ilog10().cast_signed()
    - FULL_TURN.ilog10().cast_signed();

/// Scales non-blank slice values to a common integer exponent while preserving their signs, and
/// returns the signed scaled values alongside the sum of their absolute magnitudes (`total > 0`).
fn scaled_slice_totals(values: &[Option<Decimal>]) -> Option<(Vec<Option<i128>>, i128)> {
    let min_exp = values.iter().flatten().map(|value| value.exponent).min()?;
    let max_top = values
        .iter()
        .flatten()
        .filter(|value| value.digits != 0)
        .map(|value| decimal_top_power(*value))
        .max()?;
    let low = min_exp.max(max_top.saturating_sub(PIE_SCALE_PRECISION));
    let scaled: Vec<Option<i128>> = values
        .iter()
        .map(|value| match value {
            None => Some(None),
            Some(value) => Some(Some(scale_decimal_to(*value, low)?)),
        })
        .collect::<Option<Vec<_>>>()?;
    let total = scaled
        .iter()
        .flatten()
        .try_fold(0_i128, |sum, &value| sum.checked_add(value.checked_abs()?))?;
    (total > 0).then_some((scaled, total))
}

/// Formats each non-blank slice's exact signed fractional share independently using `fmt`.
fn slice_formatted_percents(
    scaled: &[Option<i128>],
    total: i128,
    fmt: &LabelFormat,
) -> Option<Vec<Option<String>>> {
    let half = total / 2;
    scaled
        .iter()
        .map(|&entry| {
            let Some(value) = entry else {
                return Some(None);
            };
            let numerator = value.checked_mul(SHARE_SCALE)?;
            let rounded = if numerator >= 0 {
                (numerator.checked_add(half)?) / total
            } else {
                (numerator.checked_sub(half)?) / total
            };
            let share = Decimal {
                digits: i64::try_from(rounded).ok()?,
                exponent: SHARE_EXPONENT,
            };
            Some(Some(written_plain_text(fmt, share)?.0))
        })
        .collect()
}

/// Formats each non-blank slice's share as a whole percent, as Word computes it in double
/// precision ([`Binary64`]). A slice's share is the magnitude of its value times 100, divided by
/// the total of the magnitudes summed from the first slice to the last, and its whole percent
/// is the floor of the share plus one half. When the whole percents sum to more or less than
/// 100, the shares of as many slices as they miss by move one percent toward 100: first those
/// that the rounding moved most the wrong way, and on equal moves the earlier slice. Each label
/// shows its slice's share, so moved and with its value's sign, through the format `0%`, which
/// reads the share at its 17 significant digits and then rounds it as a label's value rounds.
/// So a share of 21.5 that the double holds as 21.499999999999996 and that the move raises to
/// 22.499999999999996 shows `23%`, and a share of 0.5 that it lowers to -0.5 shows `-1%`.
/// `None` when the magnitudes sum to zero or a value has no double.
fn slice_whole_percents(values: &[Option<Decimal>]) -> Option<Vec<Option<String>>> {
    let doubles = values
        .iter()
        .map(|value| match value {
            None => Some(None),
            Some(value) => double_of(*value).map(Some),
        })
        .collect::<Option<Vec<Option<Binary64>>>>()?;
    let magnitude = |double: Binary64| {
        if double.mantissa() < 0 {
            double.negated()
        } else {
            double
        }
    };
    let total = doubles
        .iter()
        .flatten()
        .fold(Binary64::ZERO, |sum, &double| sum.plus(magnitude(double)));
    if total.mantissa() == 0 {
        return None;
    }
    let mut shares: Vec<Option<Binary64>> = doubles
        .iter()
        .map(|double| double.map(|double| magnitude(double).times(PERCENT).over(total)))
        .collect();
    let half = Binary64::nearest(1, 2);
    let wholes: Vec<i64> = shares
        .iter()
        .map(|share| share.map_or(0, |share| share.plus(half).floor()))
        .collect();
    // How far each share lies above its whole percent: below zero where the rounding raised it.
    let moved: Vec<(usize, Binary64)> = shares
        .iter()
        .zip(&wholes)
        .enumerate()
        .filter_map(|(idx, (share, &whole))| {
            share.map(|share| (idx, share.minus(Binary64::nearest(whole.into(), 1))))
        })
        .collect();
    let miss = PERCENT.checked_sub(
        wholes
            .iter()
            .try_fold(0_i64, |sum, &w| sum.checked_add(w))?,
    )?;
    let mut order = moved;
    if miss > 0 {
        order.sort_by(|a, b| b.1.compare(a.1).then(a.0.cmp(&b.0)));
    } else {
        order.sort_by(|a, b| a.1.compare(b.1).then(a.0.cmp(&b.0)));
    }
    let one = Binary64::nearest(1, 1);
    let step = if miss > 0 { one } else { one.negated() };
    for &(idx, _) in order
        .iter()
        .take(usize::try_from(miss.unsigned_abs()).ok()?)
    {
        if let Some(share) = shares.get_mut(idx).and_then(Option::as_mut) {
            *share = share.plus(step);
        }
    }
    let format = LabelFormat::code("0%", NumberSeparators::default())?;
    values
        .iter()
        .zip(&shares)
        .map(|(value, share)| {
            let (Some(value), Some(share)) = (value, share) else {
                return Some(None);
            };
            let signed = if value.digits < 0 {
                share.negated()
            } else {
                *share
            };
            let percent = decimal_of(signed)?;
            let fraction = Decimal {
                exponent: percent.exponent.checked_sub(2)?,
                ..percent
            };
            Some(Some(written_plain_text(&format, fraction)?.0))
        })
        .collect()
}

/// The double nearest to `value`, as Word reads a cached value, or `None` beyond the doubles.
fn double_of(value: Decimal) -> Option<Binary64> {
    let text = format!("{}e{}", value.digits, value.exponent);
    Binary64::from_bits(text.parse::<f64>().ok()?.to_bits())
}

/// `double` written with its 17 significant digits, the digits that always tell two doubles
/// apart, or `None` beyond the normal doubles.
fn decimal_of(double: Binary64) -> Option<Decimal> {
    Decimal::parse(&format!("{:.16e}", f64::from_bits(double.to_bits()?)))
}

/// The shrunk radius of a 2-D pie whose base radius is `base` and whose series pull-out is
/// `series` percent: `base / (1 + series / 100)`. Per-point explosions do not shrink the 2-D
/// radius.
pub(super) fn exploded_radius(base: Length, series: u32) -> Option<Length> {
    if series == 0 {
        return Some(base);
    }
    Some(
        base.checked_mul(PERCENT)?
            .div_round(PERCENT.checked_add(i64::from(series))?),
    )
}

/// The apex of a 2-D pie slice pulled out by `explosion` percent of `radius` along `bisector`
/// (in 60,000ths of a degree clockwise from the right), from the pie's `center`.
pub(super) fn slice_center(
    center: Point,
    radius: Length,
    bisector: i64,
    explosion: u32,
) -> Option<Point> {
    if explosion == 0 {
        return Some(center);
    }
    let shift = radius.checked_mul(i64::from(explosion))?.div_round(PERCENT);
    Some(circle_arc(center, shift, [bisector, 0])?.0)
}

/// Tight axis-aligned bounding box `(top_left, bottom_right)` of a pie wedge around `apex` of
/// `radius` spanning `(start, swing)` in 60,000ths of a degree clockwise from the right.
fn slice_bounds(apex: Point, radius: Length, (start, swing): (i64, i64)) -> Option<(Point, Point)> {
    let end = start.checked_add(swing)?;
    let (arc_start, _) = circle_arc(apex, radius, [start, 0])?;
    let (arc_end, _) = circle_arc(apex, radius, [end, 0])?;
    let mut min_x = apex.x.min(arc_start.x).min(arc_end.x);
    let mut max_x = apex.x.max(arc_start.x).max(arc_end.x);
    let mut min_y = apex.y.min(arc_start.y).min(arc_end.y);
    let mut max_y = apex.y.max(arc_start.y).max(arc_end.y);
    let cardinals = [
        Point {
            x: apex.x + radius,
            y: apex.y,
        },
        Point {
            x: apex.x,
            y: apex.y + radius,
        },
        Point {
            x: apex.x - radius,
            y: apex.y,
        },
        Point {
            x: apex.x,
            y: apex.y - radius,
        },
    ];
    let first_q = (start.div_euclid(QUARTER_TURN) + 1).checked_mul(QUARTER_TURN)?;
    for step in 0..(FULL_TURN / QUARTER_TURN) {
        let q = first_q.checked_add(step * QUARTER_TURN)?;
        if q >= end {
            break;
        }
        let idx = usize::try_from(q.rem_euclid(FULL_TURN) / QUARTER_TURN).ok()?;
        let pt = *cardinals.get(idx)?;
        min_x = min_x.min(pt.x);
        max_x = max_x.max(pt.x);
        min_y = min_y.min(pt.y);
        max_y = max_y.max(pt.y);
    }
    Some((Point { x: min_x, y: min_y }, Point { x: max_x, y: max_y }))
}

/// The paths of the slices of a 2-D pie around `center` of `radius`, whose starts and swings
/// are `angles`, painted with `paints`, pulled out by `explosions` percent of `radius`, each
/// with the index of its point; a slice of no swing has none. `None` when a slice's arc or
/// gradient does not fit.
pub(super) fn pie_slices(
    (center, radius): (Point, Length),
    angles: &[(i64, i64)],
    (paints, strokes): (&[SlicePaint<'_>], &[SliceStroke]),
    explosions: &[u32],
    scheme: &SchemeColors,
) -> Option<Vec<(usize, Vec<Item>)>> {
    let mut slices = Vec::with_capacity(angles.len());
    for (index, ((&(start, swing), paint), &explosion)) in
        angles.iter().zip(paints).zip(explosions).enumerate()
    {
        if swing == 0 {
            continue;
        }
        let apex = slice_center(center, radius, start + swing / 2, explosion)?;
        let (from, curves) = circle_arc(apex, radius, [start, swing])?;
        let mut commands = vec![PathCommand::MoveTo(apex), PathCommand::LineTo(from)];
        commands.extend(curves);
        commands.push(PathCommand::Close);
        let bounds = slice_bounds(apex, radius, (start, swing))?;
        let fill_item = paint.item(commands, bounds, scheme)?;
        let mut items = vec![fill_item];
        // Each slice's outline follows its fill, before the next slice.
        // quirk: ChartSliceOutline::RoundJoins (src/quirks.rs)
        if let Some(&SliceStroke::Round { paint, width }) = strokes.get(index) {
            let half = width.div_toward_zero(2);
            items.push(paint.layered_item(path(
                round_slice_outline((apex, radius), (start, swing), half)?,
                paint.color,
            )));
        }
        slices.push((index, items));
    }
    Some(slices)
}

/// The outline of the slice around `apex` of radius `radius` whose start and swing are
/// `(start, swing)`, `half` thick on each side of its edge, with round joins: the band of its arc
/// between the radii `radius - half` and `radius + half`, the band of each of its two radii, and
/// a disc of radius `half` at the apex and at each end of the arc. The band of the arc runs back
/// along the outer arc and forth along the inner one, so that every part turns as a disc of
/// `stroke::disc` turns and the nonzero rule fills their union. `None` when an arc's numbers do
/// not fit.
fn round_slice_outline(
    (apex, radius): (Point, Length),
    (start, swing): (i64, i64),
    half: Length,
) -> Option<Vec<PathCommand>> {
    let (from, _) = circle_arc(apex, radius, [start, swing])?;
    let (to, _) = circle_arc(apex, radius, [start + swing, -swing])?;
    let (outer_to, outer) = circle_arc(apex, radius + half, [start + swing, -swing])?;
    let mut commands = vec![PathCommand::MoveTo(outer_to)];
    commands.extend(outer);
    let inner = radius - half;
    if inner > Length::ZERO {
        let (inner_from, inner_curves) = circle_arc(apex, inner, [start, swing])?;
        commands.push(PathCommand::LineTo(inner_from));
        commands.extend(inner_curves);
    } else {
        commands.push(PathCommand::LineTo(apex));
    }
    commands.push(PathCommand::Close);
    for end in [from, to] {
        commands.extend(stroke::band(apex, end, half).into_iter().flatten());
    }
    for corner in [apex, from, to] {
        commands.extend(stroke::disc(corner, half));
    }
    Some(commands)
}

/// The annular slices of one ring of a doughnut around `center` between `inner` and `outer`
/// radii, whose starts and swings are `angles`, in `paints` with optional `strokes`, each with
/// the index of its point; a slice of no swing has none. When `inner` is zero, each slice is
/// drawn as a solid wedge from `center`.
fn doughnut_slices(
    (center, inner, outer): (Point, Length, Length),
    angles: &[(i64, i64)],
    (paints, strokes): (&[SlicePaint<'_>], &[SliceStroke]),
    scheme: &SchemeColors,
) -> Option<Vec<(usize, Vec<Item>)>> {
    let mut slices = Vec::with_capacity(angles.len());
    for (index, (&(start, swing), paint)) in angles.iter().zip(paints).enumerate() {
        if swing == 0 {
            continue;
        }
        let commands = annular_wedge_commands((center, inner, outer), (start, swing))?;
        let bounds = slice_bounds(center, outer, (start, swing))?;
        let fill_item = paint.item(commands, bounds, scheme)?;
        let mut items = vec![fill_item];
        if let Some(&SliceStroke::Round { paint, width }) = strokes.get(index) {
            let half = width.div_toward_zero(2);
            items.push(paint.layered_item(path(
                round_annular_outline((center, inner, outer), (start, swing), half)?,
                paint.color,
            )));
        }
        slices.push((index, items));
    }
    Some(slices)
}

/// Appends the stroked band of a circular arc of `radius` around `center`, `half` thick on each
/// side, onto `commands`.
fn push_arc_band(
    commands: &mut Vec<PathCommand>,
    (center, radius): (Point, Length),
    (start, swing): (i64, i64),
    half: Length,
) -> Option<()> {
    let (outer_to, outer_arc) = circle_arc(center, radius + half, [start + swing, -swing])?;
    commands.push(PathCommand::MoveTo(outer_to));
    commands.extend(outer_arc);
    let r_in = radius - half;
    if r_in > Length::ZERO {
        let (inner_from, inner_arc) = circle_arc(center, r_in, [start, swing])?;
        commands.push(PathCommand::LineTo(inner_from));
        commands.extend(inner_arc);
    } else {
        commands.push(PathCommand::LineTo(center));
    }
    commands.push(PathCommand::Close);
    Some(())
}

/// The outline of an annular doughnut slice around `center` between `inner` and `outer` radii,
/// `half` thick on each side of its edge, with round joins on its corners.
fn round_annular_outline(
    (center, inner, outer): (Point, Length, Length),
    (start, swing): (i64, i64),
    half: Length,
) -> Option<Vec<PathCommand>> {
    if inner <= Length::ZERO {
        return round_slice_outline((center, outer), (start, swing), half);
    }
    let mut commands = Vec::new();
    push_arc_band(&mut commands, (center, outer), (start, swing), half)?;
    push_arc_band(&mut commands, (center, inner), (start, swing), half)?;
    if swing < FULL_TURN {
        let (outer_from, _) = circle_arc(center, outer, [start, swing])?;
        let (outer_to, _) = circle_arc(center, outer, [start + swing, -swing])?;
        let (inner_from, _) = circle_arc(center, inner, [start, swing])?;
        let (inner_to, _) = circle_arc(center, inner, [start + swing, -swing])?;
        for (a, b) in [(inner_from, outer_from), (inner_to, outer_to)] {
            commands.extend(stroke::band(a, b, half).into_iter().flatten());
        }
        for corner in [outer_from, outer_to, inner_from, inner_to] {
            commands.extend(stroke::disc(corner, half));
        }
    }
    Some(commands)
}

/// Path commands of one annular sector (or solid pie wedge when `inner == Length::ZERO`, or
/// full-turn ring with opposite-wound cutout when `swing == FULL_TURN`) around `center`.
fn annular_wedge_commands(
    (center, inner, outer): (Point, Length, Length),
    (start, swing): (i64, i64),
) -> Option<Vec<PathCommand>> {
    let (outer_from, outer_curves) = circle_arc(center, outer, [start, swing])?;
    if inner <= Length::ZERO {
        let mut commands = vec![PathCommand::MoveTo(center), PathCommand::LineTo(outer_from)];
        commands.extend(outer_curves);
        commands.push(PathCommand::Close);
        return Some(commands);
    }
    let (inner_end, inner_curves) = circle_arc(center, inner, [start + swing, -swing])?;
    let mut commands = vec![PathCommand::MoveTo(outer_from)];
    commands.extend(outer_curves);
    if swing == FULL_TURN {
        commands.push(PathCommand::Close);
        commands.push(PathCommand::MoveTo(inner_end));
        commands.extend(inner_curves);
        commands.push(PathCommand::Close);
    } else {
        commands.push(PathCommand::LineTo(inner_end));
        commands.extend(inner_curves);
        commands.push(PathCommand::Close);
    }
    Some(commands)
}

/// The picture of a 3-D pie over its plot area: an image of its scene ([`Scene`]) of
/// [`CHART_PIE_3D_PIXELS_PER_INCH`] across and down, and one pixel more, with cylinder thickness
/// [`CHART_PIE_3D_THICKNESS`] scaled by `c:hPercent / 100` and [`CHART_PIE_3D_MARGIN`] at each
/// side.
pub(super) struct PiePicture {
    /// The plot area that the picture covers.
    plot: Edges<Length>,
    /// The picture, whose scene is the pie.
    picture: Picture,
    /// The view's tilt in degrees (`c:rotX`), used to tell which slice side walls face the camera.
    tilt_deg: i64,
    /// Whether the view projects orthographically (`field_of_view == 0`).
    orthographic: bool,
}

/// Converts a 2-D [`LinearGradient`] on a 3-D pie slice `(start, swing)` into a
/// [`SliceGradient`] in 100,000ths of the slice radius around the slice apex, alongside a fallback
/// RGB color from its first stop.
fn pie_3d_gradient(
    gradient: &LinearGradient,
    angles: (i64, i64),
    scheme: &SchemeColors,
) -> Option<([u8; 3], SliceGradient)> {
    let unit_radius = Length::from_units(Length::UNITS_PER_INCH);
    let origin = Point {
        x: Length::ZERO,
        y: Length::ZERO,
    };
    let bounds = slice_bounds(origin, unit_radius, angles)?;
    let item = gradient.item(bounds, scheme)?;
    let whole = i128::from(DRAWING_WHOLE);
    let denom = i128::from(unit_radius.units());
    let scale = |pt: Point| -> Option<[i32; 2]> {
        let sx = i32::try_from(div_round_i128(i128::from(pt.x.units()) * whole, denom)).ok()?;
        let sy = i32::try_from(div_round_i128(i128::from(pt.y.units()) * whole, denom)).ok()?;
        Some([sx, sy])
    };
    let first = item.stops.first()?.color;
    let (start, end) = (scale(item.start)?, scale(item.end)?);
    Some((
        [first.r, first.g, first.b],
        SliceGradient::new(start, end, effect_stops(item.stops)),
    ))
}

/// The stops of a painted gradient as those of an effect picture's gradient, each opaque.
pub(super) fn effect_stops(stops: Vec<f_office_paint::GradientStop>) -> Vec<GradientStop> {
    stops
        .into_iter()
        .map(|stop| GradientStop {
            place: stop.place,
            rgba: [stop.color.r, stop.color.g, stop.color.b, u8::MAX],
        })
        .collect()
}

impl PiePicture {
    /// The picture of a 3-D pie seen in `view` over the plot area `plot`, whose slices' starts
    /// and swings are `angles`, painted with `paints`, pulled out by `explosions` percent of the
    /// slice radius. `None` when the plot area has no pixels or the scene's numbers do not fit.
    pub(super) fn of(
        plot: Edges<Length>,
        view: PieView,
        angles: &[(i64, i64)],
        (paints, strokes): (&[SlicePaint<'_>], &[SliceStroke]),
        explosions: &[u32],
        scheme: &SchemeColors,
    ) -> Option<Self> {
        let pixels = |side: Length| {
            let whole = side
                .checked_mul(CHART_PIE_3D_PIXELS_PER_INCH)?
                .div_round(Length::UNITS_PER_INCH);
            u32::try_from(whole.units())
                .ok()
                .filter(|&n| n > 0)?
                .checked_add(1)
        };
        let slices = angles
            .iter()
            .zip(paints)
            .zip(strokes)
            .zip(explosions)
            .filter(|((((_, swing), _), _), _)| *swing != 0)
            .map(|(((&(start, swing), paint), &stroke), &explosion)| {
                // The picture of a 3-D pie mixes a translucent paint with white itself.
                let outline = match stroke {
                    SliceStroke::Round { paint, width } => {
                        let color = paint.over_white();
                        Some((
                            PixelLength::ratio(width.units(), Length::UNITS_PER_POINT)?,
                            [color.r, color.g, color.b],
                        ))
                    }
                    SliceStroke::None | SliceStroke::LeftOut => None,
                };
                let (color, gradient, tile) = match paint {
                    SlicePaint::Solid(paint) => {
                        let c = paint.over_white();
                        ([c.r, c.g, c.b], None, None)
                    }
                    SlicePaint::Gradient(g) => {
                        let (fallback, grad) = pie_3d_gradient(g.as_ref(), (start, swing), scheme)?;
                        (fallback, Some(grad), None)
                    }
                    SlicePaint::Pattern(pattern) => (
                        [0; 3],
                        None,
                        Some(pattern_fills::slice_tile(pattern, scheme)?),
                    ),
                };
                Some(Slice {
                    start: Angle::from_sixty_thousandths(start),
                    swing: Angle::from_sixty_thousandths(swing),
                    color,
                    explosion,
                    outline,
                    gradient,
                    tile,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let thickness = Share::ratio(
            CHART_PIE_3D_THICKNESS.0.checked_mul(view.height_percent)?,
            CHART_PIE_3D_THICKNESS.1.checked_mul(PERCENT)?,
        )?;
        let scene = Scene::Pie(Pie {
            tilt: Angle::from_sixty_thousandths(view.tilt.checked_mul(DEGREE)?),
            angle_of_view: Angle::from_sixty_thousandths(view.field_of_view.checked_mul(DEGREE)?),
            thickness,
            margin: Share::ratio(CHART_PIE_3D_MARGIN.0, CHART_PIE_3D_MARGIN.1)?,
            slices,
            rim: Share::ratio(0, 1)?,
        });
        Some(Self {
            plot,
            picture: Picture {
                width: pixels(plot.right - plot.left)?,
                height: pixels(plot.bottom - plot.top)?,
                scene,
            },
            tilt_deg: view.tilt,
            orthographic: view.field_of_view == 0,
        })
    }

    /// The picture with a disc under the pie that reaches `rim` beyond it, or without one.
    fn with_rim(mut self, rim: Option<Share>) -> Self {
        if let (Scene::Pie(pie), Some(rim)) = (&mut self.picture.scene, rim) {
            pie.rim = rim;
        }
        self
    }

    /// The picture's item, an image over the plot area.
    pub(super) fn item(&self) -> Item {
        Item::Image(ImageItem {
            x: self.plot.left,
            y: self.plot.top,
            width: self.plot.right - self.plot.left,
            height: self.plot.bottom - self.plot.top,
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

    /// Maps a [`f_office_effects::PicturePoint`] in picture shares into page coordinates inside
    /// `self.plot`.
    fn plot_point(&self, point: f_office_effects::PicturePoint) -> Option<Point> {
        let whole = i64::from(Share::ratio(1, 1)?.hundred_thousandths());
        let at = |start: Length, side: Length, share: Share| {
            Some(
                start
                    + side
                        .checked_mul(i64::from(share.hundred_thousandths()))?
                        .div_round(whole),
            )
        };
        let plot = self.plot;
        Some(Point {
            x: at(plot.left, plot.right - plot.left, point.across)?,
            y: at(plot.top, plot.bottom - plot.top, point.down)?,
        })
    }

    /// Projected point on a slice's outer rim where its leader line starts: the bottom silhouette
    /// rim where the slice's vertical side wall faces the camera (`d * cos(tilt) * sin(bisector) > r`),
    /// and the top-face rim elsewhere (back half, horizontal equator, and near-equator perspective
    /// angles where the side wall is back-facing).
    fn leader_start(&self, bisector: i64, explosion: u32) -> Option<Point> {
        if self.wall_faces_camera(bisector, explosion)? {
            self.plot_point(
                self.picture
                    .slice_rim_point(Angle::from_sixty_thousandths(bisector), explosion)?,
            )
        } else {
            self.top_point_at(bisector, Share::ratio(1, 1)?, explosion)
        }
    }

    /// Whether the vertical cylinder wall at `bisector` (pulled out by `explosion` percent) faces
    /// the camera: `(d * cos(tilt) + up_shift * sin(tilt)) * sin(bisector) > r` in perspective
    /// projection, or `sin > 0` under orthographic projection.
    fn wall_faces_camera(&self, bisector: i64, explosion: u32) -> Option<bool> {
        let normalized = bisector.rem_euclid(FULL_TURN);
        if normalized == 0 || normalized >= FULL_TURN / 2 {
            return Some(false);
        }
        let unit = Length::from_units(DRAWING_WHOLE);
        let origin = Point {
            x: Length::ZERO,
            y: Length::ZERO,
        };
        let (t_pt, _) = circle_arc(origin, unit, [self.tilt_deg.checked_mul(DEGREE)?, 0])?;
        let (ct, st) = (i128::from(t_pt.x.units()), i128::from(t_pt.y.units()));
        if ct == 0 {
            return Some(false);
        }
        if self.orthographic {
            return Some(true);
        }
        let (a_pt, _) = circle_arc(origin, unit, [normalized, 0])?;
        let sa = i128::from(a_pt.y.units());
        if sa <= 0 {
            return Some(false);
        }
        let (diag_pt, _) = circle_arc(origin, unit, [QUARTER_TURN / 2, 0])?;
        let s45 = i128::from(diag_pt.y.units());
        let whole = Share::ratio(1, 1)?;
        let half = i128::from(whole.hundred_thousandths()) / 2;
        let front = self.picture.slice_top_point(
            Angle::from_sixty_thousandths(QUARTER_TURN / 2),
            whole,
            explosion,
        )?;
        let back = self.picture.slice_top_point(
            Angle::from_sixty_thousandths(FULL_TURN - QUARTER_TURN / 2),
            whole,
            explosion,
        )?;
        let right =
            self.picture
                .slice_top_point(Angle::from_sixty_thousandths(0), whole, explosion)?;
        let dx_f = i128::from(front.across.hundred_thousandths()) - half;
        let dx_b = i128::from(back.across.hundred_thousandths()) - half;
        let diff_dx = dx_f - dx_b;
        let right_dx = (i128::from(right.across.hundred_thousandths()) - half)
            * i128::from(self.picture.width);
        let right_up =
            (half - i128::from(right.down.hundred_thousandths())) * i128::from(self.picture.height);
        if diff_dx <= 0 || right_dx <= 0 {
            return Some(true);
        }
        let sum_dx = dx_f + dx_b;
        let scale = i128::from(unit.units());
        // (d - half_t * st) / r = s45 * ct * sum_dx / (scale^2 * diff_dx)
        // (u0 + half_t * ct) / r = right_up / right_dx
        // => (d * ct + u0 * st) / r = (s45 * ct^2 * sum_dx * right_dx + st * right_up * scale^2 * diff_dx)
        //                             / (scale^3 * diff_dx * right_dx)
        let lhs =
            (s45 * ct * ct * sum_dx * right_dx + st * right_up * scale * scale * diff_dx) * sa;
        let rhs = scale * scale * scale * scale * diff_dx * right_dx;
        Some(lhs > rhs)
    }

    /// Projected point on a slice's top face at `reach` of its radius along `bisector`.
    fn top_point_at(&self, bisector: i64, reach: Share, explosion: u32) -> Option<Point> {
        let point = self.picture.slice_top_point(
            Angle::from_sixty_thousandths(bisector),
            reach,
            explosion,
        )?;
        self.plot_point(point)
    }

    /// The point that holds the data label of the slice on `bisector`, `reach` label units of its
    /// radius ([`CHART_PIE_3D_LABEL_UNITS`]) from its apex, on the pie's top face or for `bottom`
    /// on its bottom face, and how large the pie looks there. The target puts it on whole units
    /// across and toward the viewer ([`label_units`]), the pull-out by `explosion` percent on its
    /// own.
    fn label_point(
        &self,
        bisector: i64,
        (reach, explosion): (i64, u32),
        bottom: bool,
    ) -> Option<(Point, Share)> {
        let [sin, cos] = fixed::sin_cos(i128::from(bisector) * fixed::ONE);
        let pulled = i64::from(explosion) * CHART_PIE_3D_LABEL_UNITS / PERCENT;
        let along = |part: i128| {
            let units = label_units(part, reach)? + label_units(part, pulled)?;
            i32::try_from(units.checked_mul(DRAWING_WHOLE)? / CHART_PIE_3D_LABEL_UNITS).ok()
        };
        let face = (self.picture).face_point((along(cos)?, along(sin)?), bottom)?;
        Some((self.plot_point(face.point)?, face.magnification))
    }

    /// The ray along which the data label of the slice on `bisector` stands off from its rim: on
    /// the pie's top face, or for a label `outside` the pie on the face whose rim is the outer
    /// silhouette there.
    fn label_ray(&self, bisector: i64, explosion: u32, outside: bool) -> Option<LabelRay> {
        let [sin, _] = fixed::sin_cos(i128::from(bisector) * fixed::ONE);
        let bottom = outside && sin >= 0;
        let (center, _) = self.label_point(bisector, (0, explosion), bottom)?;
        let (rim, magnification) =
            self.label_point(bisector, (CHART_PIE_3D_LABEL_UNITS, explosion), bottom)?;
        Some(LabelRay {
            center,
            rim,
            magnification,
        })
    }

    /// The center of the text box of a data label at the center of the slice whose bisector
    /// lies at `bisector` (in 60,000ths of a degree clockwise from the right) and whose pull-out
    /// is `explosion` percent: the point of the slice's top face at half the slice radius on the
    /// bisector, where the picture shows it. `None` when the pie does not fit the picture.
    pub(super) fn label_center(&self, bisector: i64, explosion: u32) -> Option<Point> {
        let half = CHART_PIE_3D_LABEL_UNITS / 2;
        Some(self.label_point(bisector, (half, explosion), false)?.0)
    }

    /// The center of the text box of `size` for a 3-D pie data label at `place`:
    /// - `Center`: half-radius on the slice's top face ([`Self::label_center`]).
    /// - `InnerEnd`: inside the slice's top-face rim along the projected bisector ray by
    ///   [`CHART_PIE_INNER_END_GAP`] plus half the box's reach along that ray.
    /// - `OuterEnd`: outside the slice's outer silhouette rim (bottom rim on the front half, top
    ///   rim on the back half) using the 2-D `outer_end` offsets along the projected bisector ray.
    /// - `BestFit`: `None`, which needs the slice's swing and text lines and is placed by
    ///   [`Self::best_fit`] instead.
    pub(super) fn label_box_center(
        &self,
        place: PieLabelPlace,
        bisector: i64,
        explosion: u32,
        size: (Length, Length),
    ) -> Option<Point> {
        match place {
            PieLabelPlace::Center => self.label_center(bisector, explosion),
            PieLabelPlace::InnerEnd => {
                let ray = self.label_ray(bisector, explosion, false)?;
                inner_end_along(ray, size)
            }
            PieLabelPlace::OuterEnd => {
                let ray = self.label_ray(bisector, explosion, true)?;
                let gap = |part: Length| ray.stretched(part);
                outer_end_along(ray.rim, (gap(ray.across())?, gap(ray.down())?), size)
            }
            PieLabelPlace::BestFit => None,
        }
    }

    /// The center of the text `text` (without insets) of a 3-D pie's data label at the best fit
    /// on the slice whose bisector lies at `bisector`, swing is `swing`, and pull-out is
    /// `explosion` percent.
    pub(super) fn best_fit(
        &self,
        (bisector, swing): (i64, i64),
        explosion: u32,
        text: &FitText,
    ) -> Option<Point> {
        self.best_fit_classified((bisector, swing), explosion, text)
            .map(BestFitPlace::point)
    }

    /// Like [`Self::best_fit`], also reporting whether `text` fit inside the slice's top face or
    /// fell back outside the outer silhouette rim.
    pub(super) fn best_fit_classified(
        &self,
        (bisector, swing): (i64, i64),
        explosion: u32,
        text: &FitText,
    ) -> Option<BestFitPlace> {
        let zero = Share::ratio(0, 1)?;
        let whole = Share::ratio(1, 1)?;
        let plane = TopPlane::from_cardinals(
            self.top_point_at(0, zero, 0)?,
            self.top_point_at(0, whole, 0)?,
            self.top_point_at(QUARTER_TURN, whole, 0)?,
            self.top_point_at(-QUARTER_TURN, whole, 0)?,
        )?;
        let silhouette = self.leader_start(bisector, explosion)?;
        best_fit_3d_classified(plane, (bisector, swing), (explosion, silhouette), text)
    }
}

/// The plot area of the picture of a 3-D pie in the plot area `plot`: `plot` itself, or when
/// it `shrinks`, for data labels that may stand outside the pie in an automatic layout, a
/// smaller one with the same center, each of whose half sides shrinks as a 2-D pie's radius
/// does ([`inside_labels_radius`]). A manual layout's box keeps its size. `None` when the plot
/// area has no room.
pub(super) fn picture_plot(plot: Edges<Length>, shrinks: bool) -> Option<Edges<Length>> {
    if !shrinks {
        return Some(plot);
    }
    let shrunk = |low: Length, high: Length| {
        let half = (high - low).div_toward_zero(2);
        let middle = low + half;
        let kept = inside_labels_radius(half).filter(|&kept| kept > Length::ZERO)?;
        Some((middle - kept, middle + kept))
    };
    let (left, right) = shrunk(plot.left, plot.right)?;
    let (top, bottom) = shrunk(plot.top, plot.bottom)?;
    Some(Edges {
        left,
        top,
        right,
        bottom,
    })
}

/// The center of the text box of `size` (its width and height) of a pie's data label at
/// `place`, on the slice whose bisector lies at `bisector` (in 60,000ths of a degree clockwise
/// from the right) in the circle around `center` of `radius`: at the center, at half the radius
/// on the bisector; at the inner end, [`inner_end`]; at the outer end, [`outer_end`]. `None` at
/// the best fit, which needs the slice's swing and is placed by [`best_fit`] instead.
pub(super) fn box_center(
    place: PieLabelPlace,
    (center, radius): (Point, Length),
    bisector: i64,
    size: (Length, Length),
) -> Option<Point> {
    match place {
        PieLabelPlace::Center => {
            Some(circle_arc(center, radius.div_toward_zero(2), [bisector, 0])?.0)
        }
        PieLabelPlace::InnerEnd => inner_end((center, radius), bisector, size),
        PieLabelPlace::OuterEnd => outer_end((center, radius), bisector, size),
        PieLabelPlace::BestFit => None,
    }
}

/// The point where the bisector at `bisector` meets the circle around `center` of `radius`,
/// and its offsets across and down from the center.
fn bisector_end(center: Point, radius: Length, bisector: i64) -> Option<(Point, Length, Length)> {
    let (end, _) = circle_arc(center, radius, [bisector, 0])?;
    Some((end, end.x - center.x, end.y - center.y))
}

/// The center of a label's text box of `(width, height)` at the inner end of its slice: on the
/// bisector, so far in that the box's edge meets the bisector [`CHART_PIE_INNER_END_GAP`] of
/// the radius inside the circle.
fn inner_end(
    (center, radius): (Point, Length),
    bisector: i64,
    (width, height): (Length, Length),
) -> Option<Point> {
    let (_, across, down) = bisector_end(center, radius, bisector)?;
    let reach = [(width, across), (height, down)]
        .into_iter()
        .filter(|(_, part)| *part != Length::ZERO)
        .map(|(side, part)| {
            i128::from(side.units()) * i128::from(radius.units())
                / (i128::from(part.units().abs()) * 2)
        })
        .min()?;
    let (gap, whole) = CHART_PIE_INNER_END_GAP;
    let gap = radius.checked_mul(gap)?.div_round(whole);
    let reach = Length::from_units(i64::try_from(reach).ok()?);
    Some(circle_arc(center, radius - gap - reach, [bisector, 0])?.0)
}

/// The whole label units of `reach` ones along `part`, a sine or a cosine in [`fixed::UNIT`]s: the
/// largest whole number below the exact one, on both sides of the slice's apex.
fn label_units(part: i128, reach: i64) -> Option<i64> {
    let exact = part.abs().checked_mul(i128::from(reach))?;
    let below = (exact - 1).max(0) / fixed::UNIT;
    i64::try_from(below * part.signum()).ok()
}

/// The ray along which the data label of a 3-D pie's slice stands off from its rim, on the page.
#[derive(Clone, Copy)]
struct LabelRay {
    /// The slice's apex, on the face of the rim.
    center: Point,
    /// The point of the rim.
    rim: Point,
    /// How large the pie looks at the rim beside its center.
    magnification: Share,
}

impl LabelRay {
    fn across(&self) -> Length {
        self.rim.x - self.center.x
    }

    fn down(&self) -> Length {
        self.rim.y - self.center.y
    }

    /// The factor in [`DRAWING_WHOLE`]s by which the label's distance from the rim is longer than a
    /// flat pie's share of the ray: the square root of the magnification.
    fn stretch(&self) -> i128 {
        let whole = u128::from(DRAWING_WHOLE.unsigned_abs());
        fixed::root(u128::from(self.magnification.hundred_thousandths()) * whole)
    }

    /// `part` of the ray times [`Self::stretch`].
    fn stretched(&self, part: Length) -> Option<Length> {
        let units = i128::from(part.units()).checked_mul(self.stretch())?;
        let units = div_round_i128(units, i128::from(DRAWING_WHOLE));
        i64::try_from(units).ok().map(Length::from_units)
    }
}

/// Inner-end label box center along the ray of a 3-D pie's label.
fn inner_end_along(ray: LabelRay, (width, height): (Length, Length)) -> Option<Point> {
    let scale = i128::from(THOUSANDTHS) * i128::from(THOUSANDTHS);
    let (center, across, down) = (ray.center, ray.across(), ray.down());
    let reach = [(width, across), (height, down)]
        .into_iter()
        .filter(|(_, part)| *part != Length::ZERO)
        .map(|(side, part)| i128::from(side.units()) * scale / (i128::from(part.units().abs()) * 2))
        .min()?;
    let (gap, whole) = CHART_PIE_INNER_END_GAP;
    let gap =
        i128::from(gap) * scale * ray.stretch() / (i128::from(whole) * i128::from(DRAWING_WHOLE));
    let keep = (scale - gap - reach).max(0);
    let step = |delta: Length| {
        i64::try_from(i128::from(delta.units()) * keep / scale)
            .ok()
            .map(Length::from_units)
    };
    Some(Point {
        x: center.x + step(across)?,
        y: center.y + step(down)?,
    })
}

/// The center of a label's text box of `(width, height)` at the outer end of its slice. Its
/// point lies [`CHART_PIE_OUTER_END_ACROSS`] of the bisector's end's offset across beyond that
/// end, and [`CHART_PIE_OUTER_END_DOWN`] of its offset down. Within 45 degrees of the
/// horizontal the box's near side stands at the point, and its center the tangent of the
/// bisector's angle from the horizontal times half the box's height beyond it down; within 45
/// degrees of the vertical the box's near top or bottom stands at the point, and its center
/// slides across from it as [`outer_end_slide`] says. The box takes
/// [`CHART_PIE_OUTER_END_WIDTH`] of its width.
fn outer_end(
    (center, radius): (Point, Length),
    bisector: i64,
    size: (Length, Length),
) -> Option<Point> {
    let (end, across, down) = bisector_end(center, radius, bisector)?;
    outer_end_along(end, (across, down), size)
}

/// Outer-end label box center beyond `end` along the bisector vector `(across, down)`.
fn outer_end_along(
    end: Point,
    (across, down): (Length, Length),
    (width, height): (Length, Length),
) -> Option<Point> {
    let ((out, whole), (below, of)) = (CHART_PIE_OUTER_END_ACROSS, CHART_PIE_OUTER_END_DOWN);
    let (wide, by) = CHART_PIE_OUTER_END_WIDTH;
    let half_width = width.checked_mul(wide)?.div_round(by * 2);
    let half_height = height.div_toward_zero(2);
    let (ax, ay) = (across.units().abs(), down.units().abs());
    if ax == 0 && ay == 0 {
        return None;
    }
    let (shift_x, shift_y) = if ax >= ay {
        (half_width, half_height.checked_mul(ay)?.div_round(ax))
    } else {
        (outer_end_slide(half_width, ax, ay)?, half_height)
    };
    Some(Point {
        x: end.x
            + across.checked_mul(out)?.div_round(whole)
            + shift_x.checked_mul(across.units().signum())?,
        y: end.y
            + down.checked_mul(below)?.div_round(of)
            + shift_y.checked_mul(down.units().signum())?,
    })
}

/// How far across from its point the center of a label at the outer end stands, within 45
/// degrees of the vertical, whose bisector's end lies `ax` across and `ay` down from the
/// circle's center: [`CHART_PIE_OUTER_END_SLIDE`] times the tangent of the bisector's angle
/// from the vertical, up to 1, of the box's half width `half_width`.
fn outer_end_slide(half_width: Length, ax: i64, ay: i64) -> Option<Length> {
    let lean = ax.checked_mul(CHART_PIE_OUTER_END_SLIDE)?;
    if lean >= ay {
        return Some(half_width);
    }
    Some(half_width.checked_mul(lean)?.div_round(ay))
}

/// The center and the radius of a pie's circle in the plot area `plot`: the largest circle
/// centered in it, or a smaller one when its data labels may stand outside it
/// (`outside_labels`, [`inside_labels_radius`]). `None` when the plot area or the circle has
/// no room.
fn circle_of(plot: Edges<Length>, outside_labels: bool) -> Option<(Point, Length)> {
    let (width, height) = (plot.right - plot.left, plot.bottom - plot.top);
    if width <= Length::ZERO || height <= Length::ZERO {
        return None;
    }
    let center = Point {
        x: plot.left + width.div_toward_zero(2),
        y: plot.top + height.div_toward_zero(2),
    };
    let largest = width.min(height).div_toward_zero(2);
    let radius = if outside_labels {
        inside_labels_radius(largest).filter(|&radius| radius > Length::ZERO)?
    } else {
        largest
    };
    Some((center, radius))
}

/// The radius of a pie whose data labels may stand outside its circle, in a plot area whose
/// largest circle has the radius `largest`: with [`CHART_PLOT_RIGHT`], the share
/// [`CHART_PIE_OUTSIDE_LABEL_SHARE`] of the largest circle's with it.
pub(super) fn inside_labels_radius(largest: Length) -> Option<Length> {
    let (kept, whole) = CHART_PIE_OUTSIDE_LABEL_SHARE;
    let with_edge = (largest + CHART_PLOT_RIGHT)
        .checked_mul(kept)?
        .div_toward_zero(whole);
    Some(with_edge - CHART_PLOT_RIGHT)
}

impl Layout<'_> {
    /// The plot area of a pie or doughnut in `frame`, and the plot area of its automatic layout
    /// ([`Self::automatic_pie_plot`]), beside which its legend stands. A manual edge-mode layout
    /// uses the layout's box, inner or outer alike, for 2-D pies, 3-D pies, and doughnuts.
    pub(super) fn pie_plot(
        &mut self,
        chart: &Columns,
        frame: Edges<Length>,
    ) -> Option<(Edges<Length>, Edges<Length>)> {
        let automatic = self.automatic_pie_plot(chart, frame)?;
        let plot = match chart.plot_place {
            PlotPlace::Automatic => automatic,
            PlotPlace::Manual(layout) => self.resolve_plot_box(chart, layout.edges, frame)?,
            PlotPlace::Other => return None,
        };
        Some((plot, automatic))
    }

    /// The plot area of a pie of automatic layout in `frame`: the frame less
    /// [`CHART_PLOT_RIGHT`] at the left and the right and [`CHART_LINES_UNTITLED_TOP`] at the
    /// top and the bottom, less a title's room at the top ([`Self::pie_title_room`]) and the
    /// legend's room on its side, as a column chart's legend takes it. A pie has no axis labels,
    /// so no label's line widens these edges.
    pub(super) fn automatic_pie_plot(
        &mut self,
        chart: &Columns,
        frame: Edges<Length>,
    ) -> Option<Edges<Length>> {
        let top = match chart.title.as_ref().filter(|title| !title.overlay) {
            Some(title) => self.pie_title_room(title, frame)?,
            None => CHART_LINES_UNTITLED_TOP,
        };
        let mut plot = Edges {
            left: frame.left + CHART_PLOT_RIGHT,
            top: frame.top + top,
            right: frame.right - CHART_PLOT_RIGHT,
            bottom: frame.bottom - CHART_LINES_UNTITLED_TOP,
        };
        let Some(place) = chart.legend else {
            return Some(plot);
        };
        if !chart.legend_reserves_room() {
            return Some(plot);
        }
        let lines = self.legend_lines(chart)?;
        match place {
            LegendPlace::Bottom => {
                plot.bottom -= self.horizontal_legend_room(chart, lines, frame)?;
            }
            LegendPlace::Top => plot.top += self.horizontal_legend_room(chart, lines, frame)?,
            LegendPlace::Left => plot.left += self.side_legend(chart, lines, frame)?,
            LegendPlace::Right => plot.right -= self.side_legend(chart, lines, frame)?,
            LegendPlace::TopRight => {
                let (top_room, bottom_pad) = self.top_right_legend_room(chart, lines, frame)?;
                plot.right -= self.side_legend(chart, lines, frame)?;
                plot.top += top_room;
                plot.bottom -= bottom_pad;
            }
        }
        Some(plot)
    }

    /// The room of the title `title` above a pie's plot area: its lines in its own face and style
    /// plus [`CHART_TITLE_TOP`].
    fn pie_title_room(&mut self, title: &Title, frame: Edges<Length>) -> Option<Length> {
        Some(self.title_block_height(title, &title.font, frame)? + CHART_TITLE_TOP)
    }
}

/// Slice `(start, swing)` angles for one doughnut ring, returning zero-swing angles at
/// `first_angle` when every value in the ring is zero (an empty spacer ring).
fn doughnut_ring_angles(values: &[Option<Decimal>], first_angle: i64) -> Option<Vec<(i64, i64)>> {
    if values.iter().flatten().all(|value| value.digits == 0) {
        let first = first_angle.checked_mul(DEGREE)? - QUARTER_TURN;
        return Some(vec![(first, 0); values.len()]);
    }
    slice_angles(values, first_angle)
}

/// The start and the swing of each point's slice, in 60,000ths of a degree clockwise from the
/// right: the first starts `first_angle` degrees clockwise from the top, each starts where the
/// one before ends, a blank point (`None`) has no swing, and the ends lie at the running sums'
/// shares of a turn, rounded, using each value's absolute magnitude (`|v| / sum(|v|)`). `None`
/// when all values are zero or a sum leaves an `i128`.
pub(super) fn slice_angles(
    values: &[Option<Decimal>],
    first_angle: i64,
) -> Option<Vec<(i64, i64)>> {
    let (scaled, total) = scaled_slice_totals(values)?;
    let first = first_angle.checked_mul(DEGREE)? - QUARTER_TURN;
    let (mut sum, mut start) = (0_i128, first);
    let mut angles = Vec::with_capacity(scaled.len());
    for entry in scaled {
        let magnitude = entry.map_or(Some(0_i128), i128::checked_abs)?;
        sum = sum.checked_add(magnitude)?;
        let end = first + i64::try_from(rounded_share(sum, total)?).ok()?;
        angles.push((start, end - start));
        start = end;
    }
    Some(angles)
}

/// `part` ÷ `whole` of a turn, in 60,000ths of a degree, rounded to the nearest, a half up.
fn rounded_share(part: i128, whole: i128) -> Option<i128> {
    let turns = part.checked_mul(i128::from(FULL_TURN))?.checked_mul(2)?;
    Some((turns / whole + 1) / 2)
}

#[cfg(test)]
mod tests {
    use f_office_paint::Point;
    use f_office_units::{Edges, Length};

    use super::{DataLabelTurn, LabelLines, LabelRoom};

    /// A length of `hundredths` of a point.
    fn points(hundredths: i64) -> Length {
        Length::from_units(hundredths * Length::UNITS_PER_POINT / 100)
    }

    #[test]
    fn a_best_fit_label_stands_on_pixels_by_its_box_on_win_lines() {
        // A face whose single line (12 pt) is taller than its win line (11 pt), a label of one
        // line 20 pt wide in a box with insets of 3 pt across and 1.5 pt down: the drawn box is
        // 26 by 15 pt, the box on win lines 26 by 14 pt.
        let lines = LabelLines {
            size: points(1_000),
            line: points(1_100),
            top: points(900),
            dot_top: points(900),
            single_top: points(1_000),
            single_line: points(1_200),
            taller_line: points(1_200),
        };
        let insets = Edges {
            left: points(300),
            top: points(150),
            right: points(300),
            bottom: points(150),
        };
        let frame = Edges {
            left: Length::ZERO,
            top: Length::ZERO,
            right: points(43_200),
            bottom: points(28_800),
        };
        let spans = [Some((Length::ZERO, points(2_000)))];
        let room = LabelRoom::of(
            (points(2_000), &spans),
            (insets, lines),
            (DataLabelTurn::None, false),
            None,
        );
        let text = Point {
            x: points(10_020),
            y: points(5_010),
        };
        // The box on win lines has its corner at 87.2 and 43.1 pt, which go to the pixels at
        // 87 and 43.5 pt; the drawn box hangs from that corner.
        assert_eq!(
            room.and_then(|room| room.best_fit_center(text, frame)),
            Some(Point {
                x: points(8_700 + 1_300),
                y: points(4_350 + 750),
            })
        );
    }

    #[test]
    fn puts_a_3d_pies_label_on_the_largest_whole_unit_below_its_point() {
        use super::{DEGREE, fixed, label_units};

        let sixty_degrees = fixed::sin_cos(60 * i128::from(DEGREE) * fixed::ONE);
        // 86.6 and 43.3 units of the sine.
        assert_eq!(
            [100, 50].map(|reach| label_units(sixty_degrees[0], reach)),
            [Some(86), Some(43)]
        );
        assert_eq!(label_units(-sixty_degrees[0], 100), Some(-86));
        // Straight along an axis, a whole number of units gives one less.
        assert_eq!(
            [100, 50, 0].map(|reach| label_units(fixed::UNIT, reach)),
            [Some(99), Some(49), Some(0)]
        );
    }
}
