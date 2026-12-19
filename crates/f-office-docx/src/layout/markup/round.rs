//! The shapes of a print with markup whose balloons have round corners
//! (`BalloonShape::Round`): each balloon's box, the dotted connector from its anchor in the
//! text to it, and the change mark, the triangle at the anchor of a change.

use f_office_paint::stroke::{self, StrokeCap};
use f_office_paint::{FillRule, Item, PathCommand, PathItem, Point, Rgb};
use f_office_units::{Length, div_round};

use super::{AnchorLine, Transform};
use crate::params::{
    CHANGE_MARK_BASE, CHANGE_MARK_DROP, CHANGE_MARK_HEIGHT, CHANGE_MARK_LINE, CONNECTOR_DOT,
    CONNECTOR_DROP, CONNECTOR_ELBOW, CONNECTOR_STEP, MORE_BUTTON_DOT, MORE_BUTTON_DOT_RISE,
    MORE_BUTTON_DOT_STEP, MORE_BUTTON_FIRST_DOT, MORE_BUTTON_HEIGHT, MORE_BUTTON_LINE,
    MORE_BUTTON_RADIUS, MORE_BUTTON_WIDTH, PARAGRAPH_CHANGE_MARK_TIP, ROUND_BALLOON_LINE,
    ROUND_BALLOON_LINE_STEPS_PER_INCH, ROUND_BALLOON_RADIUS,
};

/// The lengths of a page's round balloons that the paper holds, on the page: the width of a
/// balloon's line, the side of each square of a connector and the step from one to the next,
/// the drop and the line of a change mark, and the sizes of the button of a balloon that shows
/// only a part of its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct RoundSizes {
    /// The width of a balloon's line.
    line: Length,
    /// The side of a connector's square.
    dot: Length,
    /// The distance from one square of a connector to the next.
    step: Length,
    /// How far the middle of a change mark's base lies below its level line.
    mark_drop: Length,
    /// The width of the line about a change mark.
    mark_line: Length,
    /// The button of a balloon that shows only a part of its text.
    button: ButtonSizes,
}

/// The sizes of the button of a round balloon that shows only a part of its text, on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ButtonSizes {
    /// The width of the button's box.
    width: Length,
    /// The height of the button's box.
    height: Length,
    /// The radius of the box's corners.
    radius: Length,
    /// The width of the line about the box.
    line: Length,
    /// The width of each dot.
    dot: Length,
    /// The distance from the middle of one dot to the middle of the next.
    step: Length,
    /// How far the middle of the first dot lies right of the box's left edge.
    first: Length,
    /// How far the middles of the dots lie above the box's bottom edge.
    rise: Length,
}

impl RoundSizes {
    /// The sizes on a page that the paper holds by `t`. The line is a whole number of steps of
    /// `ROUND_BALLOON_LINE_STEPS_PER_INCH` wide on the paper, the nearest to its width on the
    /// page at the page's scale; the squares, the change mark's drop and line and the button
    /// keep their sizes on the paper.
    pub(super) fn of(t: Transform) -> Self {
        let (numerator, denominator) = t.scale;
        let steps = div_round(ROUND_BALLOON_LINE * numerator, denominator.max(1));
        let paper = Length::from_units(div_round(
            steps * Length::UNITS_PER_INCH,
            ROUND_BALLOON_LINE_STEPS_PER_INCH,
        ));
        Self {
            line: t.page_len(paper),
            dot: t.page_len(CONNECTOR_DOT),
            step: t.page_len(CONNECTOR_STEP),
            mark_drop: t.page_len(CHANGE_MARK_DROP),
            mark_line: t.page_len(CHANGE_MARK_LINE),
            button: ButtonSizes {
                width: t.page_len(MORE_BUTTON_WIDTH),
                height: t.page_len(MORE_BUTTON_HEIGHT),
                radius: t.page_len(MORE_BUTTON_RADIUS),
                line: t.page_len(MORE_BUTTON_LINE),
                dot: t.page_len(MORE_BUTTON_DOT),
                step: t.page_len(MORE_BUTTON_DOT_STEP),
                first: t.page_len(MORE_BUTTON_FIRST_DOT),
                rise: t.page_len(MORE_BUTTON_DOT_RISE),
            },
        }
    }
}

/// The fill and the line of a round balloon whose line's middle runs around `edges` (left, top,
/// right and bottom), in the colors `fill` and `color`: the fill inside the middle of the line,
/// and the line as the ring between the box grown and shrunk by half its width, with corners
/// about the same centers.
pub(super) fn balloon(
    (left, top, right, bottom): (Length, Length, Length, Length),
    sizes: RoundSizes,
    (fill, color): (Rgb, Rgb),
) -> [Item; 2] {
    let half = sizes.line.div_round(2);
    let mut ring = rounded(
        (left - half, top - half, right + half, bottom + half),
        ROUND_BALLOON_RADIUS + half,
    )
    .to_vec();
    ring.extend(rounded(
        (left + half, top + half, right - half, bottom - half),
        ROUND_BALLOON_RADIUS - half,
    ));
    [
        Item::Path(PathItem {
            commands: rounded((left, top, right, bottom), ROUND_BALLOON_RADIUS).to_vec(),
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

/// The button of a round balloon that shows only a part of its text, whose line's middle has
/// its bottom right corner at `corner`: a white box with round corners whose right and bottom
/// edges lie on that corner, a black line about it whose middle runs along its edge, and three
/// black dots in a row near its bottom.
pub(super) fn more_button((right, bottom): (Length, Length), sizes: RoundSizes) -> Vec<Item> {
    let button = sizes.button;
    let (left, top) = (right - button.width, bottom - button.height);
    let half = button.line.div_round(2);
    let mut ring = rounded(
        (left - half, top - half, right + half, bottom + half),
        button.radius + half,
    )
    .to_vec();
    ring.extend(rounded(
        (left + half, top + half, right - half, bottom - half),
        button.radius - half,
    ));
    let mut items = vec![
        Item::Path(PathItem {
            commands: rounded((left, top, right, bottom), button.radius).to_vec(),
            color: Rgb::WHITE,
            fill_rule: FillRule::NonZero,
        }),
        Item::Path(PathItem {
            commands: ring,
            color: Rgb::BLACK,
            fill_rule: FillRule::EvenOdd,
        }),
    ];
    let radius = button.dot.div_round(2);
    let y = bottom - button.rise;
    items.extend((0..3).map(|index| {
        let x = left + button.first + button.step * index;
        Item::Path(PathItem {
            commands: rounded((x - radius, y - radius, x + radius, y + radius), radius).to_vec(),
            color: Rgb::BLACK,
            fill_rule: FillRule::NonZero,
        })
    }));
    items
}

/// The dotted connector of a round balloon whose line's middle has its top left corner at
/// `corner`, beside a text column whose right edge is `right`, in the color `color`: from the
/// balloon's left edge `CONNECTOR_DROP` below the corner to `CONNECTOR_ELBOW` right of the text
/// column at the level of the anchor's line, the bottom of its comments' fills, and from there
/// along that level to the anchor; for an anchor that has no place on its line, from the
/// balloon to the middle of the line's box.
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
        Some(_) => anchor.level,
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
            marked.then_some(right + PARAGRAPH_CHANGE_MARK_TIP + CHANGE_MARK_HEIGHT),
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
/// `CHANGE_MARK_HEIGHT` high, with the middle of its base `sizes.mark_drop` below the level
/// line; pointing up, its tip above `end`; pointing left, its base's middle at `end` and its tip
/// left of it. It is filled and has a line `sizes.mark_line` wide about it, with round corners,
/// in the color `color`.
fn change_mark(end: Point, pointing: Pointing, sizes: RoundSizes, color: Rgb) -> [Item; 2] {
    let (half, y) = (CHANGE_MARK_BASE.div_round(2), end.y + sizes.mark_drop);
    let corners = match pointing {
        Pointing::Up => [
            Point {
                x: end.x,
                y: y - CHANGE_MARK_HEIGHT,
            },
            Point { x: end.x - half, y },
            Point { x: end.x + half, y },
        ],
        Pointing::Left => [
            Point {
                x: end.x - CHANGE_MARK_HEIGHT,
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

/// The squares of a dotted line from `from` to `to`, each `sizes.dot` wide and long along the
/// line, from a square at `from` and one every `sizes.step`; the last one ends at `to` where
/// the line ends inside it.
fn dotted(from: Point, to: Point, sizes: RoundSizes, color: Rgb) -> Option<Item> {
    let gap = sizes.step - sizes.dot;
    // The line is no longer than its two sides together, so this many squares hold it.
    let (across, down) = (to.x - from.x, to.y - from.y);
    let reach = across.max(-across) + down.max(-down);
    let count = usize::try_from(reach.units() / sizes.step.units().max(1)).ok()? + 2;
    let commands = stroke::dashes(
        &[from, to],
        sizes.dot.div_round(2),
        &[sizes.dot, gap],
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
