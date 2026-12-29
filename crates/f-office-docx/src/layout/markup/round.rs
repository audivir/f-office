//! The shapes of a print with markup whose balloons have round corners
//! (`BalloonShape::Round`): each balloon's box, the dotted connector from its anchor in the
//! text to it, and the change mark, the triangle at the anchor of a change.

use f_office_paint::stroke::{self, StrokeCap};
use f_office_paint::{FillRule, Item, PathCommand, PathItem, Point, Rgb};
use f_office_units::{Length, div_round};

use super::{AnchorLine, Transform, dots};
use crate::layout::decisions::RoundStrokes;
use crate::params::{
    CHANGE_MARK_BASE, CHANGE_MARK_DROP, CHANGE_MARK_HEIGHT, CHANGE_MARK_LINE, CONNECTOR_DOT,
    CONNECTOR_DROP, CONNECTOR_ELBOW, CONNECTOR_STEP, DOTTED_CHANGE_MARK_HEIGHT,
    DOTTED_CONNECTOR_DASH, MORE_BUTTON_HEIGHT, MORE_BUTTON_LINE, MORE_BUTTON_RADIUS,
    MORE_BUTTON_TEXT_LEFT, MORE_BUTTON_TEXT_RISE, MORE_BUTTON_WIDTH, PARAGRAPH_CHANGE_MARK_TIP,
    ROUND_BALLOON_LINE, ROUND_BALLOON_LINE_STEPS_PER_INCH,
};

/// The lengths of a page's round balloons that the paper holds, on the page: the width of a
/// balloon's line, the width and length of each dash of a connector and the step to the next,
/// the height, the drop and the line of a change mark, and the line of the button of a balloon that shows
/// only a part of its text and the start of its text right of its left edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct RoundSizes {
    /// The width of a balloon's line.
    line: Length,
    /// The width of a connector's line.
    dot: Length,
    /// The length of a connector's dash.
    dash: Length,
    /// The distance from the start of one dash of a connector to the next.
    step: Length,
    /// The height of a change mark, from its base to its tip.
    mark_height: Length,
    /// How far the middle of a change mark's base lies below its level line.
    mark_drop: Length,
    /// The width of the line about a change mark.
    mark_line: Length,
    /// The width of the line about the button of a balloon that shows only a part of its
    /// text.
    button_line: Length,
    /// How far the start of the button's text lies right of its left edge.
    button_text: Length,
}

impl RoundSizes {
    /// The sizes on a page that the paper holds by `t`. The line is a whole number of steps of
    /// `ROUND_BALLOON_LINE_STEPS_PER_INCH` wide on the paper, the nearest to its width on the
    /// page at the page's scale; the button's line and the start of its text keep their sizes on
    /// the paper, and the connector and the change mark have the strokes `strokes`.
    pub(super) fn of(t: Transform, strokes: RoundStrokes) -> Self {
        let (numerator, denominator) = t.scale;
        let steps = div_round(ROUND_BALLOON_LINE * numerator, denominator.max(1));
        let paper = Length::from_units(div_round(
            steps * Length::UNITS_PER_INCH,
            ROUND_BALLOON_LINE_STEPS_PER_INCH,
        ));
        let on_paper = Self {
            line: t.page_len(paper),
            dot: t.page_len(CONNECTOR_DOT),
            dash: t.page_len(CONNECTOR_DOT),
            mark_height: CHANGE_MARK_HEIGHT,
            step: t.page_len(CONNECTOR_STEP),
            mark_drop: t.page_len(CHANGE_MARK_DROP),
            mark_line: t.page_len(CHANGE_MARK_LINE),
            button_line: t.page_len(MORE_BUTTON_LINE),
            button_text: t.page_len(MORE_BUTTON_TEXT_LEFT),
        };
        match strokes {
            RoundStrokes::Paper => on_paper,
            RoundStrokes::PageDots => Self {
                dot: dots(1),
                dash: dots(DOTTED_CONNECTOR_DASH),
                step: dots(DOTTED_CONNECTOR_DASH) + dots(DOTTED_CONNECTOR_DASH),
                mark_height: dots(DOTTED_CHANGE_MARK_HEIGHT),
                mark_drop: Length::ZERO,
                mark_line: dots(1),
                ..on_paper
            },
        }
    }
}

/// The fill and the line of a round balloon whose line's middle runs around `edges` (left, top,
/// right and bottom), with corners of radius `radius`, in the colors `fill` and `color`
/// ([`rounded_box`]).
pub(super) fn balloon(
    edges: (Length, Length, Length, Length),
    (radius, sizes): (Length, RoundSizes),
    colors: (Rgb, Rgb),
) -> [Item; 2] {
    rounded_box(edges, (radius, sizes.line), colors)
}

/// The box of the button of a round balloon that shows only a part of its text, whose line's
/// middle has its bottom right corner at `corner`: its left, top, right and bottom edges, with
/// its right and bottom edges on that corner.
pub(super) fn button_edges((right, bottom): (Length, Length)) -> (Length, Length, Length, Length) {
    (
        right - MORE_BUTTON_WIDTH,
        bottom - MORE_BUTTON_HEIGHT,
        right,
        bottom,
    )
}

/// Where the text "..." of the button of a round balloon whose box has its left and bottom
/// edges at `left` and `bottom` ([`button_edges`]) starts: the start of its first character, and
/// its baseline.
pub(super) fn button_text((left, bottom): (Length, Length), sizes: RoundSizes) -> (Length, Length) {
    (left + sizes.button_text, bottom - MORE_BUTTON_TEXT_RISE)
}

/// The box of the button of a round balloon that shows only a part of its text, at `edges`
/// ([`button_edges`]): white, with round corners, and a black line about it whose middle runs
/// along its edge ([`rounded_box`]). The text "..." in it is the balloon's own text.
pub(super) fn more_button(edges: (Length, Length, Length, Length), sizes: RoundSizes) -> [Item; 2] {
    rounded_box(
        edges,
        (MORE_BUTTON_RADIUS, sizes.button_line),
        (Rgb::WHITE, Rgb::BLACK),
    )
}

/// The fill and the line of a box with round corners whose line's middle runs around `edges`
/// (left, top, right and bottom), with corners of radius `radius` and a line `line` wide, in
/// the colors `fill` and `color`: the fill inside the middle of the line, and the line as the
/// ring between the box grown and shrunk by half its width, with corners about the same
/// centers.
fn rounded_box(
    (left, top, right, bottom): (Length, Length, Length, Length),
    (radius, line): (Length, Length),
    (fill, color): (Rgb, Rgb),
) -> [Item; 2] {
    let half = line.div_round(2);
    let mut ring = rounded(
        (left - half, top - half, right + half, bottom + half),
        radius + half,
    )
    .to_vec();
    ring.extend(rounded(
        (left + half, top + half, right - half, bottom - half),
        radius - half,
    ));
    [
        Item::Path(PathItem {
            commands: rounded((left, top, right, bottom), radius).to_vec(),
            color: fill,
            fill_rule: FillRule::NonZero,
        }),
        Item::Path(PathItem {
            commands: ring,
            color,
            fill_rule: FillRule::EvenOdd,
        }),
    ]
}

/// The dotted connector of a round balloon whose line's middle has its top left corner at
/// `corner`, beside a text column whose right edge is `right`, in the color `color`: from the
/// balloon's left edge `CONNECTOR_DROP` below the corner to `CONNECTOR_ELBOW` right of the text
/// column at the level of the anchor's line, the bottom of its comments' fills, and from there
/// along that level to the anchor; for an anchor that has no place on its line, from the
/// balloon to the middle between the top and the bottom of those fills.
/// Each part starts its squares at its end nearer the balloon.
///
/// Where `marked` says so, as for a change of formatting or a deleted cell, a change mark marks
/// the anchor ([`change_mark`]): pointing up with its tip at the anchor's place, or, for an
/// anchor without a place, pointing left with its tip `PARAGRAPH_CHANGE_MARK_TIP` right of the
/// text column, where a short level line runs from the elbow to its base.
pub(super) fn connector(
    right: Length,
    corner: Point,
    anchor: AnchorLine,
    sizes: RoundSizes,
    (color, marked): (Rgb, bool),
) -> Vec<Item> {
    let level = match anchor.at {
        Some(_) => anchor.bottom,
        None => anchor.top + (anchor.bottom - anchor.top).div_round(2),
    };
    let elbow = Point {
        x: right + CONNECTOR_ELBOW,
        y: level,
    };
    let start = Point {
        x: corner.x,
        y: corner.y + CONNECTOR_DROP,
    };
    let (end, pointing) = match anchor.at {
        Some(x) => (Some(x), Pointing::Up),
        None => (
            marked.then_some(right + PARAGRAPH_CHANGE_MARK_TIP + sizes.mark_height),
            Pointing::Left,
        ),
    };
    let end = end.map(|x| Point { x, y: level });
    let mut items: Vec<Item> = [Some((start, elbow)), end.map(|end| (elbow, end))]
        .into_iter()
        .flatten()
        .filter_map(|(from, to)| dotted(from, to, sizes, color))
        .collect();
    if marked && let Some(end) = end {
        items.extend(change_mark(end, pointing, sizes, color));
    }
    items
}

/// Which way a change mark points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pointing {
    /// Up, with its tip at the anchor's place on the line.
    Up,
    /// Left, with its base at the end of a short level line.
    Left,
}

/// The change mark at the end `end` of a level line: a triangle `CHANGE_MARK_BASE` wide and
/// `sizes.mark_height` high, with the middle of its base `sizes.mark_drop` below the level
/// line; pointing up, its tip above `end`; pointing left, its base's middle at `end` and its tip
/// left of it. It is filled and has a line `sizes.mark_line` wide about it, with round corners,
/// in the color `color`.
fn change_mark(end: Point, pointing: Pointing, sizes: RoundSizes, color: Rgb) -> [Item; 2] {
    let (half, y) = (CHANGE_MARK_BASE.div_round(2), end.y + sizes.mark_drop);
    let corners = match pointing {
        Pointing::Up => [
            Point {
                x: end.x,
                y: y - sizes.mark_height,
            },
            Point { x: end.x - half, y },
            Point { x: end.x + half, y },
        ],
        Pointing::Left => [
            Point {
                x: end.x - sizes.mark_height,
                y,
            },
            Point {
                x: end.x,
                y: y - half,
            },
            Point {
                x: end.x,
                y: y + half,
            },
        ],
    };
    let mut fill: Vec<PathCommand> = vec![PathCommand::MoveTo(corners[0])];
    fill.extend(corners[1..].iter().map(|&p| PathCommand::LineTo(p)));
    fill.push(PathCommand::Close);
    [
        Item::Path(PathItem {
            commands: fill,
            color,
            fill_rule: FillRule::EvenOdd,
        }),
        Item::Path(PathItem {
            commands: stroke::round_outline(&corners, sizes.mark_line.div_round(2)),
            color,
            fill_rule: FillRule::NonZero,
        }),
    ]
}

/// The dashes of a dotted line from `from` to `to`, each `sizes.dot` wide and `sizes.dash` long
/// along the line, from a dash at `from` and one every `sizes.step`; the last one ends at `to` where
/// the line ends inside it.
fn dotted(from: Point, to: Point, sizes: RoundSizes, color: Rgb) -> Option<Item> {
    let gap = sizes.step - sizes.dash;
    // The line is no longer than its two sides together, so this many dashes hold it.
    let (across, down) = (to.x - from.x, to.y - from.y);
    let reach = across.max(-across) + down.max(-down);
    let count = usize::try_from(reach.units() / sizes.step.units().max(1)).ok()? + 2;
    let commands = stroke::dashes(
        &[from, to],
        sizes.dot.div_round(2),
        &[sizes.dash, gap],
        StrokeCap::Flat,
        count,
    )?;
    Some(Item::Path(PathItem {
        commands,
        color,
        fill_rule: FillRule::NonZero,
    }))
}

/// The outline of a rectangle (left, top, right and bottom) with corners of radius `radius`:
/// four sides and four quarter curves.
fn rounded(
    (left, top, right, bottom): (Length, Length, Length, Length),
    radius: Length,
) -> [PathCommand; 9] {
    let k = stroke::kappa(radius);
    [
        PathCommand::MoveTo(Point {
            x: left,
            y: top + radius,
        }),
        PathCommand::CubicTo(
            Point {
                x: left,
                y: top + radius - k,
            },
            Point {
                x: left + radius - k,
                y: top,
            },
            Point {
                x: left + radius,
                y: top,
            },
        ),
        PathCommand::LineTo(Point {
            x: right - radius,
            y: top,
        }),
        PathCommand::CubicTo(
            Point {
                x: right - radius + k,
                y: top,
            },
            Point {
                x: right,
                y: top + radius - k,
            },
            Point {
                x: right,
                y: top + radius,
            },
        ),
        PathCommand::LineTo(Point {
            x: right,
            y: bottom - radius,
        }),
        PathCommand::CubicTo(
            Point {
                x: right,
                y: bottom - radius + k,
            },
            Point {
                x: right - radius + k,
                y: bottom,
            },
            Point {
                x: right - radius,
                y: bottom,
            },
        ),
        PathCommand::LineTo(Point {
            x: left + radius,
            y: bottom,
        }),
        PathCommand::CubicTo(
            Point {
                x: left + radius - k,
                y: bottom,
            },
            Point {
                x: left,
                y: bottom - radius + k,
            },
            Point {
                x: left,
                y: bottom - radius,
            },
        ),
        PathCommand::Close,
    ]
}

#[cfg(test)]
mod tests;
