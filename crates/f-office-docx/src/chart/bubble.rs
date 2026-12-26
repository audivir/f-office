//! 2-D bubble charts (`c:bubbleChart`, ECMA-376 Part 1, 21.2.2.20): reading `<c:bubbleChart>`
//! series (`xVal`, `yVal`, `bubbleSize`, `bubbleScale`, `sizeRepresents`, `showNegBubbles`,
//! `bubble3D`) and resolving them to [`BubbleGroup`].

use f_office_drawingml::shape::ShapeLook;
use f_office_xml::{Document, NodeId};

use super::{
    BarColorMode, CachedValues, ChartGroup, ChartReason, ChartSeries, Decimal, Flag, FormatCode,
    PlotRules, SetScale, StylePalette, cache_format, cached_values, meets, read_value,
    style_color_for, style_slot_count, value,
};
use crate::ns::C;
use crate::params::CHART_BUBBLE_DEFAULT_SCALE;
use crate::reader::PartReader;

/// How a bubble chart maps each point's `<c:bubbleSize>` to its circle radius (`c:sizeRepresents`,
/// ECMA-376 Part 1, 21.2.2.193).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BubbleSizeRepresents {
    /// Circle area is proportional to `|size|` (`val="area"`, the default): `R ~ sqrt(|size|)`.
    #[default]
    Area,
    /// Circle width/diameter is proportional to `|size|` (`val="w"`): `R ~ |size|`.
    Width,
}

/// Resolved 2-D bubble chart group stored inside [`ChartGroup::Bubble`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BubbleGroup {
    /// Optional explicit outline stroke (`c:spPr/a:ln`) for each series, in series order.
    pub outlines: Vec<Option<ShapeLook>>,
    /// The x values of each series (`c:xVal`), one for each of its values, in series order.
    pub x_values: Vec<Vec<Option<Decimal>>>,
    /// The bubble sizes of each series (`c:bubbleSize`), one for each of its values.
    pub sizes: Vec<Vec<Option<Decimal>>>,
    /// Explicit scale settings of the x value axis (`c:min`, `c:max`, `c:majorUnit`, `c:minorUnit`).
    pub x_scale: SetScale,
    /// Bubble scale percentage (`c:bubbleScale`, default 100).
    pub bubble_scale: u32,
    /// Whether bubble size scales circle area or circle diameter (`c:sizeRepresents`).
    pub size_represents: BubbleSizeRepresents,
    /// Whether negative-size bubbles are drawn hollow white with a black outline
    /// (`c:showNegBubbles`, default `false`).
    pub show_neg_bubbles: bool,
}

/// Whether a `<c:bubbleChart>` asks for flat 2-D circles or 3-D shaded spheres (`c:bubble3D`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BubbleSurface {
    Flat,
    ThreeD,
}

/// A `<c:bubbleChart>` element as read from the chart part, before resolving its drawn case.
pub(super) struct Bubble {
    uniform_colors: bool,
    extras: bool,
    surface: BubbleSurface,
    scale: u32,
    size_represents: BubbleSizeRepresents,
    show_neg_bubbles: bool,
    x_values: Vec<Option<Vec<Decimal>>>,
    x_formats: Vec<FormatCode>,
    sizes: Vec<CachedValues>,
    series: Vec<ChartSeries>,
}

impl Bubble {
    /// Reads `<c:bubbleChart>` from `node` with its series nodes and group-level `<c:dLbls>`.
    pub(super) fn read(
        reader: &mut PartReader,
        node: NodeId,
        (series_nodes, group_labels): (Vec<NodeId>, Option<NodeId>),
    ) -> Self {
        let doc = reader.doc;
        let missing = reader.missing_chart_flags();
        let extras = series_nodes
            .iter()
            .any(|&ser| doc.child(ser, C, "errBars").is_some());
        let group_3d = Flag::of(doc, node, "bubble3D").is_on();
        let any_ser_3d = series_nodes
            .iter()
            .any(|&ser| Flag::of(doc, ser, "bubble3D").is_on());
        let surface = if group_3d || any_ser_3d {
            BubbleSurface::ThreeD
        } else {
            BubbleSurface::Flat
        };
        let scale = read_value(reader, node, "bubbleScale", |v| v.parse::<u32>().ok())
            .unwrap_or(CHART_BUBBLE_DEFAULT_SCALE);
        let size_represents = match value(doc, node, "sizeRepresents") {
            Some("w") => BubbleSizeRepresents::Width,
            _ => BubbleSizeRepresents::Area,
        };
        let show_neg_bubbles = Flag::of(doc, node, "showNegBubbles").reads_on(missing, true);
        let uniform_colors = !Flag::of(doc, node, "varyColors").reads_on(missing, true);
        let x_formats = series_nodes
            .iter()
            .map(|&ser| cache_format(doc, ser, "xVal"))
            .collect();
        let x_values = series_nodes
            .iter()
            .map(|&ser| cached_values(reader, ser, "xVal").full())
            .collect();
        let sizes = series_nodes
            .iter()
            .map(|&ser| cached_values(reader, ser, "bubbleSize"))
            .collect();
        let series = series_nodes
            .into_iter()
            .map(|ser| {
                let mut s =
                    ChartSeries::read(reader, (ser, group_labels), |_, props| Some(props), "yVal");
                s.point_fills = super::pie::point_fills_of(reader, ser);
                s
            })
            .collect();
        Self {
            uniform_colors,
            extras,
            surface,
            scale,
            size_represents,
            show_neg_bubbles,
            x_values,
            x_formats,
            sizes,
            series,
        }
    }

    /// Resolves this bubble group to a drawn [`ChartGroup::Bubble`], its series, and its x-axis
    /// format code, or explains why it cannot be drawn.
    pub(super) fn drawn(
        self,
        _doc: &Document,
        style_palette: Option<StylePalette>,
        rules: PlotRules,
    ) -> Result<(ChartGroup, Vec<ChartSeries>, FormatCode, bool), ChartReason> {
        meets([
            (self.surface == BubbleSurface::Flat, ChartReason::OtherGroup),
            (!self.extras, ChartReason::SeriesExtras),
            (
                rules.bar_color_mode(self.uniform_colors, self.series.len()) != BarColorMode::None,
                ChartReason::VariedColors,
            ),
            (!self.series.is_empty(), ChartReason::NoSeries),
        ])?;
        let x_values: Vec<Vec<Option<Decimal>>> = self
            .x_values
            .into_iter()
            .map(|xs| Some(xs?.into_iter().map(Some).collect()))
            .collect::<Option<_>>()
            .ok_or(ChartReason::SeriesValues)?;
        let sizes: Vec<Vec<Option<Decimal>>> = self
            .sizes
            .into_iter()
            .map(|cv| match cv {
                CachedValues::Points(pts) => Some(pts),
                CachedValues::Uncached | CachedValues::Unread => None,
            })
            .collect::<Option<_>>()
            .ok_or(ChartReason::SeriesValues)?;
        let lengths_match =
            x_values
                .iter()
                .zip(&self.series)
                .zip(&sizes)
                .all(|((xs, ser), szs)| {
                    szs.len() == xs.len()
                        && match &ser.values {
                            CachedValues::Points(ys) => ys.len() == xs.len(),
                            CachedValues::Uncached | CachedValues::Unread => true,
                        }
                });
        meets([(lengths_match, ChartReason::SeriesLengths)])?;
        let x_format = self
            .x_formats
            .into_iter()
            .find(|fmt| !fmt.is_general())
            .unwrap_or_else(FormatCode::general);
        let mut series = self.series;
        let vary_by_category = if let Some(palette) = style_palette {
            match rules.bar_color_mode(self.uniform_colors, series.len()) {
                BarColorMode::BySeries => {
                    let total = style_slot_count(&series, 0);
                    for (index, one) in series.iter_mut().enumerate() {
                        if !one.fill_written {
                            let slot = one.index.unwrap_or(index);
                            one.fill.value = style_color_for(palette, slot, total);
                        }
                    }
                    false
                }
                BarColorMode::ByCategory => true,
                BarColorMode::None => false,
            }
        } else {
            false
        };
        let outlines = series.iter_mut().map(|one| one.outline.take()).collect();
        Ok((
            ChartGroup::Bubble(Box::new(BubbleGroup {
                outlines,
                x_values,
                sizes,
                x_scale: SetScale::default(),
                bubble_scale: self.scale,
                size_represents: self.size_represents,
                show_neg_bubbles: self.show_neg_bubbles,
            })),
            series,
            x_format,
            vary_by_category,
        ))
    }
}
