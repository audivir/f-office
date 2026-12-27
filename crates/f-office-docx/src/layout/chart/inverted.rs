//! The paint and the line of a chart's inverted bars and of their keys in the legend.

use super::{BarPaint, ZERO};
use crate::chart::inversions::Inversion;
use crate::chart::{BarStacking, CategoryCrossing, Columns, Decimal};
use crate::params::CHART_NEGATIVE_OUTLINE_WIDTH;
use f_office_drawingml::color::SchemeSlot;
use f_office_drawingml::pattern::PatternFill;
use f_office_drawingml::theme::ShapeTheme;
use f_office_paint::{Opacity, Rgb};
use f_office_units::Length;
use std::borrow::Cow;

/// The line of a bar: its color, its opacity and its width.
pub(super) type BarLine = (Rgb, Opacity, Length);

/// The inversion of the bar of `value` at `category` in the series `slot`, when the file inverts
/// the bar and the bar runs from the category axis, or in a stack from zero, to a lower value.
pub(super) fn of_bar(
    chart: &Columns,
    (slot, category): (usize, usize),
    value: Decimal,
) -> Option<&Inversion> {
    let inversion = (chart.series_inversions.get(slot)?.as_ref()?).of_point(category)?;
    let base = match (chart.group.stacking(), chart.category_crossing) {
        (Some(BarStacking::Clustered), Some(CategoryCrossing::At(at))) => at,
        (Some(BarStacking::Clustered), Some(CategoryCrossing::Max)) => return Some(inversion),
        (Some(BarStacking::Clustered), Some(CategoryCrossing::Min)) => return None,
        _ => ZERO,
    };
    (value < base).then_some(inversion)
}

/// The paint and the line of the bar whose own are `paint` and `line`, inverted by `inversion`:
/// a color becomes the file's color of inverted bars or else white, a gradient turns around and a
/// pattern exchanges its colors. A white bar without a line has one in the theme's text color.
pub(super) fn paint_and_line<'a>(
    inversion: &Inversion,
    (paint, line): (Option<BarPaint<'a>>, Option<BarLine>),
    theme: &ShapeTheme,
) -> (Option<BarPaint<'a>>, Option<BarLine>) {
    let line = if inversion.own {
        inversion.line.line(theme)
    } else {
        line
    };
    match paint {
        None => (None, line),
        Some(BarPaint::Gradient(gradient)) => (
            Some(BarPaint::Gradient(Cow::Owned(
                gradient.into_owned().reversed(),
            ))),
            line,
        ),
        Some(BarPaint::Pattern(pattern)) => (
            Some(BarPaint::Pattern(Cow::Owned(PatternFill::new(
                pattern.preset,
                pattern.bg.clone(),
                pattern.fg.clone(),
            )))),
            line,
        ),
        Some(BarPaint::Color(mut paint)) => {
            let own = (inversion.color.as_ref()).and_then(|color| color.resolve(&theme.colors));
            paint.color = own.map_or(Rgb::WHITE, |(color, _)| color);
            let line = line.or_else(|| {
                let text = theme.colors.get(SchemeSlot::Dark1).unwrap_or(Rgb::BLACK);
                let width = inversion.width.unwrap_or(CHART_NEGATIVE_OUTLINE_WIDTH);
                own.is_none().then_some((text, Opacity::FULL, width))
            });
            (Some(BarPaint::Color(paint)), line)
        }
    }
}
