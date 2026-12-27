//! The bars that a series inverts (`c:invertIfNegative`): which of its bars, and what the file
//! gives their look.

use super::{ChartSeries, Flag, PlotRules};
use crate::ns::{A, C, C14};
use crate::reader::PartReader;
use f_office_drawingml::color::DrawColor;
use f_office_drawingml::shape::ShapeLook;
use f_office_units::Length;
use f_office_warnings::Warnings;
use f_office_xml::NodeId;

/// The looks of a bar series' **inverted bars**, the bars that run from the category axis to a
/// lower value: the series' look and those of its points of their own (`c:dPt`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Inversions {
    /// The look of the bars without a point of their own.
    series: Inversion,
    /// The looks of the points, by point index.
    points: Vec<(usize, Inversion)>,
}

/// How one bar looks when it is inverted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Inversion {
    /// Whether the file inverts the bar.
    on: bool,
    /// Whether the look is that of the point's own properties, which take the place of all of the
    /// series' properties.
    pub(crate) own: bool,
    /// The color that the file gives the inverted bars in the place of white
    /// (`c14:invertSolidFillFmt`).
    pub(crate) color: Option<DrawColor>,
    /// The line of the properties.
    pub(crate) line: ShapeLook,
    /// The width that the properties write for a line, also for one without a color.
    pub(crate) width: Option<Length>,
}

impl Inversions {
    /// Reads the inverted bars of the bar series `ser`, or `None` when it inverts none.
    pub(super) fn read(reader: &mut PartReader, ser: NodeId) -> Option<Self> {
        let doc = reader.doc;
        let missing = reader.missing_chart_flags();
        let is_on = |node: NodeId| Flag::of(doc, node, "invertIfNegative").reads_on(missing, false);
        let look = |node: NodeId, own: bool| {
            let props = doc.child(node, C, "spPr");
            let width = props
                .and_then(|props| doc.child(props, A, "ln"))
                .and_then(|line| doc.attribute(line, None, "w"))
                .and_then(f_office_drawingml::emus)
                .and_then(Length::from_emus);
            Inversion {
                on: is_on(node),
                own,
                color: inverted_color(doc, node),
                line: ShapeLook::read_line(doc, props, &mut Warnings::new()),
                width,
            }
        };
        let series = look(ser, false);
        let mut points = Vec::new();
        for point in doc.child_elements(ser).filter(|&n| doc.is(n, C, "dPt")) {
            let Some(index) = super::value(doc, point, "idx").and_then(|at| at.parse().ok()) else {
                continue;
            };
            let inversion = if doc.child(point, C, "spPr").is_some() {
                look(point, true)
            } else {
                Inversion {
                    on: is_on(point),
                    ..series.clone()
                }
            };
            points.push((index, inversion));
        }
        (series.on || points.iter().any(|(_, point)| point.on)).then_some(Self { series, points })
    }

    /// The look of the bar of point `index` when it is inverted, or `None` when it is not.
    pub(crate) fn of_point(&self, index: usize) -> Option<&Inversion> {
        self.points
            .iter()
            .find(|(at, _)| *at == index)
            .map_or(&self.series, |(_, point)| point)
            .inverts()
    }

    /// The inversion of every bar of a series without a line, for a test.
    #[cfg(test)]
    pub(crate) fn plain(color: Option<DrawColor>, width: Option<Length>) -> Self {
        let line = ShapeLook::plain(f_office_drawingml::shape::Geometry::Line, None, None);
        let series = Inversion {
            on: true,
            own: false,
            color,
            line,
            width,
        };
        Self {
            series,
            points: Vec::new(),
        }
    }

    /// Moves the points by `leading` slots before the first.
    pub(super) fn shift(&mut self, leading: usize) {
        for (index, _) in &mut self.points {
            *index = index.saturating_add(leading);
        }
    }
}

impl Inversion {
    /// The look, when the file inverts the bar.
    const fn inverts(&self) -> Option<&Self> {
        if self.on { Some(self) } else { None }
    }
}

/// The solid color of the inverted bars that the extension of `node` writes.
fn inverted_color(doc: &f_office_xml::Document, node: NodeId) -> Option<DrawColor> {
    let extensions = doc.child(node, C, "extLst")?;
    let format = doc
        .child_elements(extensions)
        .find_map(|extension| doc.child(extension, C14, "invertSolidFillFmt"))?;
    let solid = doc.child(doc.child(format, C14, "spPr")?, A, "solidFill")?;
    DrawColor::read(doc, solid, &mut Warnings::new())
}

/// How each of `series` inverts its bars, in their order, on a target that draws the series'
/// outlines ([`PlotRules::draws_style_look`]); empty when none does.
pub(super) fn of_series(series: &mut [ChartSeries], rules: PlotRules) -> Vec<Option<Inversions>> {
    if !rules.draws_style_look() || series.iter().all(|one| one.inversions.is_none()) {
        return Vec::new();
    }
    series.iter_mut().map(|one| one.inversions.take()).collect()
}
