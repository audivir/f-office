//! Radar charts (`c:radarChart`, ECMA-376 Part 1, 21.2.2.153): `standard`, `marker`, and
//! `filled` polar charts plotted around N evenly spaced spokes from 12 o'clock clockwise.

use f_office_drawingml::shape::ShapeLook;
use f_office_warnings::{Warned, Warnings};
use f_office_xml::{Document, NodeId};

use super::{
    BarColorMode, BarStacking, ChartGroup, ChartReason, ChartSeries, DrawingMlWarning, DrawnGroup,
    Flag, HiddenLine, LineExtrasMarkup, LineLook, Lines, PlotRules, ResolvedLines, SeriesLine,
    StylePalette, StyleRow, axis_ids_of, line_of, style_color_for, style_slot_count, value,
};
use crate::reader::PartReader;

/// Visual style of a `<c:radarChart>` (`c:radarStyle`, ECMA-376 Part 1, 21.2.2.154).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RadarStyle {
    /// Closed stroked polygons without markers (`val="standard"`).
    #[default]
    Standard,
    /// Closed stroked polygons with markers at each vertex (`val="marker"`).
    Marker,
    /// Closed filled polygons (`val="filled"`).
    Filled,
}

/// Resolved 2-D radar chart group stored inside [`ChartGroup::Radar`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RadarGroup {
    /// Standard, marker, or filled radar style.
    pub style: RadarStyle,
    /// Per-series line and marker looks (for `Standard` and `Marker`; empty for `Filled`).
    pub looks: Vec<LineLook>,
    /// Per-series explicit outline strokes (for `Filled` when `<a:ln>` is written).
    pub outlines: Vec<Option<ShapeLook>>,
}

/// Raw `<c:radarChart>` markup before resolving into [`RadarGroup`].
pub(super) struct RadarMarkup {
    style: RadarStyle,
    uniform_colors: bool,
    series: Vec<ChartSeries>,
    settings: Vec<SeriesLine>,
    ax_ids: Vec<String>,
}

impl RadarMarkup {
    /// Reads `<c:radarChart>` from `node`.
    pub(super) fn read(
        reader: &mut PartReader,
        node: NodeId,
        (series_nodes, group_labels): (Vec<NodeId>, Option<NodeId>),
    ) -> Self {
        let doc = reader.doc;
        let style = match value(doc, node, "radarStyle") {
            Some("marker") => RadarStyle::Marker,
            Some("filled") => RadarStyle::Filled,
            _ => RadarStyle::Standard,
        };
        let uniform_colors =
            !Flag::of(doc, node, "varyColors").reads_on(reader.missing_chart_flags(), true);
        let settings = series_nodes
            .iter()
            .map(|&ser| SeriesLine::read(reader, ser))
            .collect();
        let series = series_nodes
            .into_iter()
            .map(|ser| {
                let mut s = if style == RadarStyle::Filled {
                    ChartSeries::read(reader, (ser, group_labels), |_, props| Some(props), "val")
                } else {
                    ChartSeries::read(reader, (ser, group_labels), line_of, "val")
                };
                s.point_fills = super::pie::point_fills_of(reader, ser);
                s
            })
            .collect();
        Self {
            style,
            uniform_colors,
            series,
            settings,
            ax_ids: axis_ids_of(doc, node),
        }
    }

    /// Resolves this radar chart into a [`DrawnGroup`].
    pub(super) fn drawn(
        mut self,
        doc: &Document,
        (line_palette, style_palette, _style_row): (
            Option<StylePalette>,
            Option<StylePalette>,
            StyleRow,
        ),
        rules: PlotRules,
        warnings: &mut Warnings<DrawingMlWarning>,
    ) -> Result<DrawnGroup, ChartReason> {
        if !rules.draws_style_look() {
            return Err(ChartReason::OtherGroup);
        }
        if self.series.is_empty() {
            return Err(ChartReason::NoSeries);
        }
        let count = self.series.len();
        if self.style == RadarStyle::Filled {
            let total = style_slot_count(&self.series, 0);
            let mut outlines = Vec::with_capacity(count);
            for (index, series) in self.series.iter_mut().enumerate() {
                if !series.fill_written && !series.no_fill {
                    if let Some(palette) = style_palette {
                        let slot = series.index.unwrap_or(index);
                        let color = style_color_for(palette, slot, total)
                            .ok_or(ChartReason::StyleColors)?;
                        series.fill = Warned::new(Some(color), Warnings::new());
                    }
                }
                outlines.push(series.outline.clone());
            }
            let vary_by_category = style_palette.is_some()
                && rules.bar_color_mode(self.uniform_colors, count) == BarColorMode::ByCategory;
            return Ok(DrawnGroup {
                group: ChartGroup::Radar(Box::new(RadarGroup {
                    style: RadarStyle::Filled,
                    looks: Vec::new(),
                    outlines,
                })),
                series: self.series,
                vary_by_category,
                vary_line: false,
                x_format: None,
                line_ax_ids: Vec::new(),
            });
        }
        let lines = Lines {
            grouping: Some(BarStacking::Clustered),
            extras: LineExtrasMarkup::default(),
            shows_markers: self.style == RadarStyle::Marker,
            uniform_colors: self.uniform_colors,
            series: self.series,
            settings: self.settings,
            ax_ids: self.ax_ids,
        };
        let ResolvedLines {
            looks,
            series,
            vary_by_category,
            vary_line,
            ..
        } = lines.drawn(doc, line_palette, HiddenLine::MarkersAlone, rules, warnings)?;
        Ok(DrawnGroup {
            group: ChartGroup::Radar(Box::new(RadarGroup {
                style: self.style,
                looks,
                outlines: Vec::new(),
            })),
            series,
            vary_by_category,
            vary_line,
            x_format: None,
            line_ax_ids: Vec::new(),
        })
    }
}
