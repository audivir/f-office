//! Tests of the border line list, on a layout without a document.

use f_office_paint::{Item, Rect, Rgb};
use f_office_units::Length;

use super::Direction;
use crate::layout::Layout;
use crate::layout::testing::with_layout;
use crate::props::{Border, BorderParts, Color};

/// A border of one line half a point wide, in the automatic color.
fn border() -> Border {
    let width = Length::from_eighth_points(4).expect("a whole number of units");
    Border::new(BorderParts::single(width), Length::ZERO, Color::Auto)
}

/// The place and the size of the line that [`draw`] draws, in units.
const LINE: [i64; 4] = [1000, 2000, 30_000, 100];

/// Draws a line of [`border`] at [`LINE`], as a pass of a table does.
fn draw(layout: &mut Layout<'_>) {
    let [x, y, width, height] = LINE.map(Length::from_units);
    let at = f_office_paint::Point { x, y };
    layout.push_line(
        (border(), 0),
        super::line_rect(border().color.drawn(), at, width, height),
    );
}

/// The item of the line at [`LINE`].
fn line() -> Item {
    let [x, y, width, height] = LINE.map(Length::from_units);
    Item::Rect(Rect {
        x,
        y,
        width,
        height,
        color: border().color.drawn(),
    })
}

/// How many items of the layout are the line at [`LINE`].
fn lines(layout: &Layout<'_>) -> usize {
    layout
        .items
        .to_vec()
        .iter()
        .filter(|item| **item == line())
        .count()
}

#[test]
fn draws_a_border_line_once_where_two_passes_give_it() {
    with_layout(|layout| {
        draw(layout);
        draw(layout);
        assert_eq!(layout.items.to_vec(), [line()]);
    });
}

#[test]
fn draws_a_border_line_that_another_item_before_it_equals() {
    with_layout(|layout| {
        // A rectangle that is no border line, such as a fill, at the place of the line.
        layout.items.push(line());
        draw(layout);
        assert_eq!(lines(layout), 2);
    });
}

#[test]
fn draws_a_border_line_again_after_a_cut_trial() {
    with_layout(|layout| {
        // A trial draws the line, and its items are cut; the line is drawn again, once.
        draw(layout);
        layout.items.cut(0);
        draw(layout);
        assert_eq!(layout.items.to_vec(), [line()]);
        // Another cut, and a rectangle that is no border line takes the place where the line
        // stood: the line that the cut took no longer hides it.
        layout.items.cut(0);
        layout.items.push(line());
        draw(layout);
        assert_eq!(lines(layout), 2);
    });
}

#[test]
fn keeps_a_border_line_once_when_a_fill_goes_in_before_it() {
    with_layout(|layout| {
        let entry = layout.items.open_fills();
        draw(layout);
        // A fill goes in under the line, before it in the items.
        let [x, y, width, _] = LINE.map(Length::from_units);
        let fill = Item::Rect(Rect {
            x,
            y,
            width,
            height: Length::from_units(1000),
            color: f_office_paint::Rgb::BLACK,
        });
        layout.items.put_fills(entry, vec![fill]);
        draw(layout);
        assert_eq!(lines(layout), 1);
        assert_eq!(layout.items.count(), 2);
    });
}

#[test]
fn starts_the_list_afresh_with_the_items_of_a_new_page() {
    with_layout(|layout| {
        draw(layout);
        assert_eq!(layout.items.take().0, [line()]);
        // On the next page, a rectangle that is no border line stands where the line stood.
        layout.items.push(line());
        draw(layout);
        assert_eq!(lines(layout), 2);
    });
}

#[test]
fn leaves_the_lines_of_a_row_whole_with_a_warning_when_one_is_no_rectangle_that_reads() {
    with_layout(|layout| {
        draw(layout);
        // An item that is no rectangle among the row's lines, which a rectangle beyond the
        // range of a length stands for.
        let other = Item::Group(f_office_paint::Group {
            items: Vec::new(),
            clip: None,
            places: f_office_paint::GroupPlaces::Own,
            opacity: f_office_paint::Opacity::FULL,
            mask: None,
        });
        layout.items.push(other.clone());
        let part = f_office_warnings::Name::new(crate::testing::DOCUMENT);
        assert_eq!(layout.split_at_junctions(0, &[], &part), []);
        assert_eq!(layout.items.to_vec(), [line(), other]);
        let limits: Vec<_> = layout
            .output
            .warnings
            .iter()
            .map(|(warning, count)| (warning.clone(), count))
            .collect();
        assert_eq!(
            limits,
            [(
                crate::Warning::LimitReached {
                    part,
                    limit: crate::warnings::Limit::LineRange,
                },
                1
            )]
        );
    });
}

#[test]
fn gives_the_inner_and_the_outer_edge_of_each_side_line() {
    use super::{CellSide, LineEdge, LinePart, SideLines};
    let part = |start, thick| LinePart {
        start: Length::from_units(start),
        thick: Length::from_units(thick),
    };
    let sides = SideLines {
        left: vec![part(0, 2), part(4, 1)],
        right: vec![part(10, 3)],
        ..SideLines::default()
    };
    let edge = |side, edge| sides.edge(side, edge).map(Length::units);
    assert_eq!(edge(CellSide::Left, LineEdge::Outer), Some(0));
    assert_eq!(edge(CellSide::Left, LineEdge::Inner), Some(5));
    assert_eq!(edge(CellSide::Right, LineEdge::Inner), Some(10));
    assert_eq!(edge(CellSide::Right, LineEdge::Outer), Some(13));
    let none = SideLines::default();
    assert_eq!(none.edge(CellSide::Left, LineEdge::Inner), None);
}

#[test]
fn the_squares_near_a_line_hold_every_square_on_it() {
    use f_office_paint::Rgb;
    use f_office_units::Edges;

    use super::{Junction, SquareOrder};
    let u = Length::from_units;
    let square = |left, top, size| Junction {
        edges: Edges {
            left: u(left),
            top: u(top),
            right: u(left + size),
            bottom: u(top + size),
        },
        color: Rgb::default(),
        count: 1,
        sides: (None, None),
        piece: None,
        dash: None,
    };
    let squares = [
        square(0, 0, 4),
        square(10, 2, 1),
        square(20, 9, 2),
        square(30, 20, 1),
    ];
    let order = SquareOrder::of(&squares);
    for (line, direction) in [
        (
            Edges {
                left: u(0),
                top: u(2),
                right: u(40),
                bottom: u(10),
            },
            Direction::Across,
        ),
        (
            Edges {
                left: u(9),
                top: u(0),
                right: u(21),
                bottom: u(30),
            },
            Direction::Down,
        ),
    ] {
        let near = order.near(line, direction);
        let on: Vec<_> = (squares.iter().map(|square| square.edges))
            .filter(|j| {
                j.left < line.right
                    && j.right > line.left
                    && j.top < line.bottom
                    && j.bottom > line.top
            })
            .collect();
        assert_eq!(on.len(), 2 + usize::from(direction == Direction::Across));
        assert!(on.iter().all(|j| near.contains(j)));
    }
}

/// A dashed line across from `left` to `right` units along, 4 units wide, or a solid line
/// down at `left` to `right` across, from 0 to 100 units down, in the color of [`border`].
fn drawn(left: i64, right: i64, direction: Direction) -> super::DrawnLine {
    let u = Length::from_units;
    let edges = if direction == Direction::Across {
        f_office_units::Edges {
            left: u(left),
            top: u(50),
            right: u(right),
            bottom: u(54),
        }
    } else {
        f_office_units::Edges {
            left: u(left),
            top: u(0),
            right: u(right),
            bottom: u(100),
        }
    };
    let dash = (direction == Direction::Across).then_some(crate::props::DashStyle::Dashed);
    super::DrawnLine {
        edges,
        color: border().color.drawn(),
        dash,
        side: None,
        closing: false,
    }
}

/// The rooms of [`super::cell_cuts`] for the lines across `across` and down `down`, as their
/// left and right ends.
fn cell_cut_rooms(across: &[(i64, i64)], down: &[(i64, i64)]) -> Vec<(i64, i64)> {
    cell_cut_parts(across, down, false)
        .into_iter()
        .map(|(room, _)| room)
        .collect()
}

/// The rooms and the squares of [`super::cell_cuts`] for the lines across `across`, which close
/// a table where `closing` says so, and down `down`, as their left and right ends, on a target
/// that draws the squares of a closing line 10 units further left.
fn cell_cut_parts(
    across: &[(i64, i64)],
    down: &[(i64, i64)],
    closing: bool,
) -> Vec<((i64, i64), (i64, i64))> {
    let across: Vec<_> = across
        .iter()
        .map(|&(l, r)| super::DrawnLine {
            closing,
            ..drawn(l, r, Direction::Across)
        })
        .collect();
    let down: Vec<_> = down
        .iter()
        .map(|&(l, r)| drawn(l, r, Direction::Down))
        .collect();
    let ends = |j: super::Junction| (j.edges.left.units(), j.edges.right.units());
    super::cell_cuts(&across, &down, Some(Length::from_units(10)))
        .into_iter()
        .map(|cell_cut| (ends(cell_cut.room), ends(cell_cut.square)))
        .collect()
}

#[test]
fn cuts_a_dashed_line_where_it_passes_to_the_next_cell_or_leaves_a_gap_shorter_than_it_is_wide() {
    // Two cells' lines that meet, overlap or leave a gap of 3 units are cut where the second
    // starts, by a room as long as the line is wide.
    assert_eq!(cell_cut_rooms(&[(0, 100), (100, 200)], &[]), [(100, 104)]);
    assert_eq!(cell_cut_rooms(&[(0, 101), (100, 200)], &[]), [(100, 104)]);
    assert_eq!(cell_cut_rooms(&[(0, 100), (103, 200)], &[]), [(103, 107)]);
    // A gap as long as the line is wide parts two lines that the cells do not join.
    assert_eq!(cell_cut_rooms(&[(0, 100), (104, 200)], &[]), []);
    // A line down at the pass meets the line there already.
    assert_eq!(cell_cut_rooms(&[(0, 100), (100, 200)], &[(98, 102)]), []);
}

#[test]
fn draws_the_square_of_a_cut_further_left_on_a_line_that_closes_a_table() {
    // On a line between rows the square is the room; on a line that closes a table the room
    // still cuts the line where the next cell's line starts, and the square lies the lead of
    // 10 units further left.
    let lines = [(0, 100), (100, 200)];
    assert_eq!(
        cell_cut_parts(&lines, &[], false),
        [((100, 104), (100, 104))]
    );
    assert_eq!(cell_cut_parts(&lines, &[], true), [((100, 104), (90, 94))]);
}

/// The pieces of a dashed line across from `left` to `right` that closes a table where
/// `closing` says so, cut at the rooms of `cuts` and started by [`super::started`] with a lead
/// of 10 units, as their left and right ends.
fn started_pieces(
    (left, right): (i64, i64),
    pieces: &[(i64, i64)],
    closing: bool,
) -> Vec<(i64, i64)> {
    let line = super::DrawnLine {
        closing,
        ..drawn(left, right, Direction::Across)
    };
    let cuts = super::cell_cuts(
        &[
            super::DrawnLine {
                closing,
                ..drawn(left, 100, Direction::Across)
            },
            super::DrawnLine {
                closing,
                ..drawn(100, right, Direction::Across)
            },
        ],
        &[],
        Some(Length::from_units(10)),
    );
    pieces
        .iter()
        .map(|&(l, r)| {
            let piece = drawn(l, r, Direction::Across).edges;
            let piece = super::started(
                piece,
                (&line, Direction::Across),
                (&cuts, Some(Length::from_units(10)), &[]),
            );
            (piece.left.units(), piece.right.units())
        })
        .collect()
}

#[test]
fn starts_the_free_pieces_of_a_line_that_closes_a_table_further_left() {
    // The line from 0 to 200 is cut at the pass at 100 by a room of 4 units. Between rows the
    // pieces start at the line's end and at the room's end; on a closing line both start the
    // lead of 10 units further left, at the line's end less the lead and at the end of the
    // square, and the pieces still end where they are cut.
    let pieces = [(0, 100), (104, 200)];
    assert_eq!(
        started_pieces((0, 200), &pieces, false),
        [(0, 100), (104, 200)]
    );
    assert_eq!(
        started_pieces((0, 200), &pieces, true),
        [(-10, 100), (94, 200)]
    );
    // A piece after a junction square, which starts inside the line, keeps its start.
    assert_eq!(started_pieces((0, 200), &[(4, 100)], true), [(4, 100)]);
}

/// A border of one line `eighths` eighths of a point wide, in the automatic color.
fn border_of(eighths: i64) -> Border {
    let width = Length::from_eighth_points(eighths).expect("a whole number of units");
    Border::new(BorderParts::single(width), Length::ZERO, Color::Auto)
}

/// A device of 600 dots per inch that draws a table's line its width rounded down to whole
/// dots, as the targets whose cells' boxes place their lines by their inner edges do.
fn inner_edge_device() -> crate::grid::Device {
    crate::layout::testing::device_at(600, |profile| {
        profile.with_variant(crate::quirks::TableLines::RoundsCenters)
    })
}

/// The cell margins of a table without a style that sets them: none above or below the text and
/// those of an unset side, 10 twips (4 1/6 dots of 600 dpi), on the left and the right, as in
/// the designs of cell spacing zero.
fn default_margins() -> super::Sides<Length> {
    let side = crate::params::UNSET_SIDE_MARGIN;
    super::Sides {
        left: side,
        right: side,
        top: Length::ZERO,
        bottom: Length::ZERO,
    }
}

#[test]
fn places_the_lines_of_a_box_the_whole_dots_of_its_margins_outside_the_text_on_the_dots() {
    // A row from dot 700 to dot 825 with lines of 0.75 pt (6.25 dots) and margins of 15
    // twips (6.25 dots) above and below: the text's top, 712.5 dots, goes to dot 713 and its
    // bottom, 812.5 dots, to dot 812, a half toward the content; each line's inner edge lies 6
    // dots outside, at 707 and at 818, where Word draws them.
    let device = inner_edge_device();
    let line = border_of(6);
    let sides = super::Sides {
        left: None,
        right: None,
        top: Some(line),
        bottom: Some(line),
    };
    let fifteen = Length::from_twips(15).expect("a whole number of units");
    let margins = super::Sides {
        top: fifteen,
        bottom: fifteen,
        ..default_margins()
    };
    let edges = super::inner_edges(
        &device,
        (&sides, &margins),
        (Length::ZERO, Length::ZERO),
        (device.dots(700), device.dots(825)),
        (Length::ZERO, Length::ZERO),
    );
    assert_eq!(edges.top, Some((device.dots(707), device.dots(6))));
    assert_eq!(edges.bottom, Some((device.dots(818), device.dots(6))));
    // Margins of whole dots leave the lines where they lie without margins.
    let whole = super::Sides {
        top: Length::from_twips(12).expect("a whole number of units"),
        bottom: Length::from_twips(24).expect("a whole number of units"),
        ..default_margins()
    };
    let edges = super::inner_edges(
        &device,
        (&sides, &whole),
        (Length::ZERO, Length::ZERO),
        (device.dots(700), device.dots(825)),
        (Length::ZERO, Length::ZERO),
    );
    assert_eq!(edges.top, Some((device.dots(706), device.dots(6))));
    assert_eq!(edges.bottom, Some((device.dots(819), device.dots(6))));
}

#[test]
fn keeps_each_side_line_inside_the_dot_of_its_box_edge() {
    // A box's left edge at 5,153.5 twips goes to 5,154 twips, 2,147.5 dots. With lines of 0.75
    // pt and margins of 112 twips (46 2/3 dots), the text's left edge, 2,200 5/12 dots, goes to
    // dot 2,200, which puts the left line's inner edge 47 dots outside, at 2,153, and its outer
    // edge past the box edge's dot 2,148. The line stays inside, its inner edge at 2,154, where
    // Word draws it. A box's right edge at 2,148.5 twips goes to 2,149 twips,
    // 895 5/12 dots: the text's right edge, 842.5 dots, goes to 843, the line's inner edge 47
    // dots outside to 890, and its outer edge past dot 895, so the line's inner edge lies at 889.
    let device = inner_edge_device();
    let line = border_of(6);
    let sides = super::Sides {
        left: Some(line),
        right: Some(line),
        top: None,
        bottom: None,
    };
    let side = Length::from_twips(112).expect("a whole number of units");
    let margins = super::Sides {
        left: side,
        right: side,
        ..default_margins()
    };
    let half = Length::from_units(Length::UNITS_PER_TWIP / 2);
    let twips = |whole: i64| Length::from_twips(whole).expect("a whole number of units") + half;
    let edges = super::inner_edges(
        &device,
        (&sides, &margins),
        (twips(5153), twips(2148)),
        (Length::ZERO, Length::ZERO),
        (Length::ZERO, Length::ZERO),
    );
    assert_eq!(edges.left, Some((device.dots(2154), device.dots(6))));
    assert_eq!(edges.right, Some((device.dots(889), device.dots(6))));
}

#[test]
fn leaves_gaps_between_touching_boxes_by_the_twelfth_of_the_column_edge_and_the_line_width() {
    // Columns of 601 twips from 1,540 twips put the 11 inner edges of a table of 12 columns on
    // 11 twelfths of a dot, and each box edge lies half its left line's width further right.
    // The counts of gaps of 0, 1 and 2 dots between the right line of one box and the left
    // line of the next are those of Word's page of such a table.
    let device = inner_edge_device();
    let margins = default_margins();
    for (eighths, expected) in [
        (2, [5, 6, 0]),
        (4, [4, 7, 0]),
        (8, [0, 11, 0]),
        (12, [0, 8, 3]),
        (24, [7, 4, 0]),
    ] {
        let line = border_of(eighths);
        let sides = super::Sides {
            left: Some(line),
            right: Some(line),
            top: None,
            bottom: None,
        };
        let mut counts = [0; 3];
        for column in 1..12 {
            let edge = Length::from_twips(1540 + 601 * column).expect("a whole number of units")
                + line.width.div_toward_zero(2);
            let edges = super::inner_edges(
                &device,
                (&sides, &margins),
                (edge, edge),
                (Length::ZERO, Length::ZERO),
                (Length::ZERO, Length::ZERO),
            );
            let (left, thick) = edges.left.expect("a single left line");
            let (right, _) = edges.right.expect("a single right line");
            let gap = (left - thick) - (right + thick);
            let dots = usize::try_from(gap.units() / device.dots(1).units()).expect("no overlap");
            counts[dots] += 1;
        }
        assert_eq!(counts, expected, "lines of {eighths} eighths of a point");
    }
}

#[test]
fn places_the_lines_across_a_box_from_the_dots_of_the_table_top_and_of_the_closing_line_foot() {
    let device = inner_edge_device();
    let dots = |whole: i64, quarters: i64| {
        device.dots(whole) + Length::from_units(device.dots(1).units() * quarters / 4)
    };
    let line = border_of(4);
    let sides = super::Sides {
        left: None,
        right: None,
        top: Some(line),
        bottom: Some(line),
    };
    let wide = border_of(12).width;
    let margins = super::Sides {
        left: Length::ZERO,
        right: Length::ZERO,
        top: Length::ZERO,
        bottom: Length::ZERO,
    };
    let edges = |top, bottom, around| {
        super::inner_edges(
            &device,
            (&sides, &margins),
            (Length::ZERO, Length::ZERO),
            (top, bottom),
            around,
        )
    };
    // A row edge at 2,788.75 dots goes to dot 2,789, and the bottom line of 0.5 pt (4.17
    // dots) above it to 2,785, rounding a half toward the box's content.
    let between = edges(dots(2600, 0), dots(2788, 3), (Length::ZERO, Length::ZERO));
    assert_eq!(between.bottom, Some((device.dots(2785), device.dots(4))));
    // Above a closing line of 1.5 pt (12.5 dots), the foot of that line, 2,801.25 dots, goes
    // to dot 2,801, and the bottom line lies both widths above it, at 2,784.
    let last = edges(dots(2600, 0), dots(2788, 3), (Length::ZERO, wide));
    assert_eq!(last.bottom, Some((device.dots(2784), device.dots(4))));
    // Below an opening line of 1.5 pt, the top line's inner edge lies both widths below the
    // table's top on its dot, 2,218 + 12.5 + 4.17 dots, at 2,235.
    let first = edges(dots(2218, 1), dots(2400, 0), (wide, Length::ZERO));
    assert_eq!(first.top, Some((device.dots(2235), device.dots(4))));
}

/// A solid line of one line of the side `number` with the edges `[left, top, right, bottom]`, in
/// units, drawn in `color`.
fn solid(
    number: usize,
    [left, top, right, bottom]: [i64; 4],
    color: f_office_paint::Rgb,
) -> super::DrawnLine {
    let u = Length::from_units;
    super::DrawnLine {
        edges: f_office_units::Edges {
            left: u(left),
            top: u(top),
            right: u(right),
            bottom: u(bottom),
        },
        color,
        dash: None,
        side: Some((number, border())),
        closing: false,
    }
}

/// The edges, in units, the color and the count of each junction square of the line across
/// `across` and the line down `down`, on a target that draws a joint's square as its owner line
/// does where `owned` says so.
fn squares_of(
    across: &super::DrawnLine,
    down: &super::DrawnLine,
    owned: bool,
) -> Vec<([i64; 4], f_office_paint::Rgb, usize)> {
    super::junctions(&[*across], &[*down], &[], (owned, false), None)
        .into_iter()
        .map(|j| {
            let e = j.edges;
            (
                [e.left, e.top, e.right, e.bottom].map(Length::units),
                j.color,
                j.count,
            )
        })
        .collect()
}

const DARK: f_office_paint::Rgb = f_office_paint::Rgb {
    r: 0x40,
    g: 0x40,
    b: 0x40,
};
const LIGHT: f_office_paint::Rgb = f_office_paint::Rgb {
    r: 0xA6,
    g: 0xA6,
    b: 0xA6,
};

#[test]
fn paints_a_t_whose_line_down_runs_on_in_the_color_of_the_line_down_but_of_a_darker_line_across_as_wide()
 {
    // A line across 4 units thick ends at a line down that runs on from 0 to 1,000.
    let across = |color| solid(1, [0, 400, 500, 404], color);
    let down = |wide, color| solid(2, [0, 0, wide, 1000], color);
    // The line down is wider: its color, though the line across is darker.
    let wider = squares_of(&across(DARK), &down(6, LIGHT), true);
    assert_eq!(wider, [([0, 400, 6, 404], LIGHT, 1)]);
    // The line across is wider: the line down's color, though it is lighter.
    let narrower = squares_of(&solid(1, [0, 400, 500, 406], DARK), &down(4, LIGHT), true);
    assert_eq!(narrower, [([0, 400, 4, 406], LIGHT, 1)]);
    // Equally wide: the darker line across, or the darker line down.
    assert_eq!(
        squares_of(&across(DARK), &down(4, LIGHT), true),
        [([0, 400, 4, 404], DARK, 1)]
    );
    assert_eq!(
        squares_of(&across(LIGHT), &down(4, DARK), true),
        [([0, 400, 4, 404], DARK, 1)]
    );
    // The earlier drawing takes the line across's color.
    assert_eq!(
        squares_of(&across(DARK), &down(6, LIGHT), false),
        [([0, 400, 6, 404], DARK, 1)]
    );
}

#[test]
fn draws_a_t_whose_line_across_runs_on_from_the_line_down_left_edge_as_wide_as_the_line_across_is_thick()
 {
    // A line down from the top of a line across 4 units thick that runs on from 0 to 1,000.
    let across = solid(1, [0, 0, 1000, 4], DARK);
    let down = |wide: i64| solid(2, [500, 0, 500 + wide, 300], LIGHT);
    // A narrower line down: the square is as wide as the line across is thick.
    assert_eq!(
        squares_of(&across, &down(3), true),
        [([500, 0, 504, 4], DARK, 1)]
    );
    // A wider line down: the square is still as wide as the line across is thick.
    assert_eq!(
        squares_of(&across, &down(6), true),
        [([500, 0, 504, 4], DARK, 1)]
    );
    // The earlier drawing is the box where the lines cross.
    assert_eq!(
        squares_of(&across, &down(3), false),
        [([500, 0, 503, 4], DARK, 1)]
    );
}

#[test]
fn gives_a_cross_to_the_wider_line_and_to_the_line_across_where_both_are_as_wide() {
    let across = |thick: i64| solid(1, [0, 400, 1000, 400 + thick], DARK);
    let down = solid(2, [500, 0, 506, 1000], LIGHT);
    // The wider line down: the box where the lines cross, in its color.
    assert_eq!(
        squares_of(&across(4), &down, true),
        [([500, 400, 506, 404], LIGHT, 1)]
    );
    // The thicker line across: a square as wide as it is thick, in its color.
    assert_eq!(
        squares_of(&across(8), &down, true),
        [([500, 400, 508, 408], DARK, 1)]
    );
    // As wide: the line across's color.
    assert_eq!(
        squares_of(&across(6), &down, true),
        [([500, 400, 506, 406], DARK, 1)]
    );
}

#[test]
fn keeps_the_crossing_in_the_line_across_color_where_a_line_has_no_side_and_ranks_cross_styles() {
    use crate::props::DashStyle;
    let solid_h = solid(1, [0, 400, 1000, 404], DARK);
    let dot_dash_v = super::DrawnLine {
        dash: Some(DashStyle::DotDash),
        ..solid(2, [500, 0, 502, 1000], LIGHT)
    };
    let wide_dashed_v = super::DrawnLine {
        dash: Some(DashStyle::Dashed),
        ..solid(2, [500, 0, 512, 1000], LIGHT)
    };
    let wide_dashed_h = super::DrawnLine {
        dash: Some(DashStyle::Dashed),
        ..solid(1, [0, 400, 1000, 412], DARK)
    };
    let narrow_solid_v = solid(2, [500, 0, 504, 1000], LIGHT);
    let wide_dotted_h = super::DrawnLine {
        dash: Some(DashStyle::Dotted),
        ..solid(1, [0, 400, 1000, 412], DARK)
    };
    let narrow_dashed_v = super::DrawnLine {
        dash: Some(DashStyle::Dashed),
        ..solid(2, [500, 0, 506, 1000], LIGHT)
    };
    let sideless = super::DrawnLine {
        side: None,
        ..solid(2, [500, 0, 506, 1000], LIGHT)
    };
    // dotDash outranks single even when narrower.
    assert_eq!(
        squares_of(&solid_h, &dot_dash_v, true),
        [([500, 400, 502, 404], LIGHT, 1)]
    );
    // single outranks dashed even when narrower (both orientations).
    assert_eq!(
        squares_of(&solid_h, &wide_dashed_v, true),
        [([500, 400, 504, 404], DARK, 1)]
    );
    assert_eq!(
        squares_of(&wide_dashed_h, &narrow_solid_v, true),
        [([500, 400, 504, 412], LIGHT, 1)]
    );
    // dashed outranks dotted even when narrower.
    assert_eq!(
        squares_of(&wide_dotted_h, &narrow_dashed_v, true),
        [([500, 400, 506, 412], LIGHT, 1)]
    );
    assert_eq!(
        squares_of(&solid_h, &sideless, true),
        [([500, 400, 506, 404], DARK, 1)]
    );
}

#[test]
fn dashed_bottom_left_corner_merges_when_style_or_width_differs() {
    use crate::props::DashStyle;
    let bot = super::DrawnLine {
        dash: Some(DashStyle::DotDash),
        closing: true,
        ..solid(1, [0, 400, 1000, 418], DARK)
    };
    let left_diff = super::DrawnLine {
        dash: Some(DashStyle::Dotted),
        ..solid(2, [0, 0, 18, 418], LIGHT)
    };
    let left_same = super::DrawnLine {
        dash: Some(DashStyle::DotDash),
        ..solid(2, [0, 0, 18, 418], LIGHT)
    };
    let merged = super::junctions(&[bot], &[left_diff], &[], (true, false), None);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].count, 0);
    // Horizontal bottom stays uncut at the merged corner and keeps its outer left start without lead.
    let order = super::SquareOrder::of(&merged);
    let h_pieces = super::cut(bot.edges, &order, Direction::Across);
    assert_eq!(h_pieces, [bot.edges]);
    let lead = Some(Length::from_units(10));
    let started = super::started(h_pieces[0], (&bot, Direction::Across), (&[], lead, &merged));
    assert_eq!(started.left, bot.edges.left);
    // Vertical left is still cut at the bottom corner.
    let v_pieces = super::cut(left_diff.edges, &order, Direction::Down);
    assert_eq!(v_pieces[0].bottom, bot.edges.top);
    // Matching dash style & width (even with different color) keeps the corner square.
    let kept = super::junctions(&[bot], &[left_same], &[], (true, false), None);
    assert_eq!(kept[0].count, 2);
}

#[test]
fn dashed_vertical_continuing_beside_vmerge_gets_row_band_cap() {
    use crate::props::DashStyle;
    let inside_h = super::DrawnLine {
        dash: Some(DashStyle::SmallGap),
        ..solid(1, [500, 200, 1000, 212], DARK)
    };
    let left = super::DrawnLine {
        dash: Some(DashStyle::Dotted),
        ..solid(2, [0, 200, 18, 400], LIGHT)
    };
    let above = [f_office_paint::Point {
        x: Length::from_units(0),
        y: Length::from_units(200),
    }];
    let squares = super::junctions(&[inside_h], &[left], &above, (true, false), None);
    assert_eq!(squares.len(), 1);
    assert_eq!(squares[0].color, LIGHT);
    assert_eq!(squares[0].edges.top.units(), 200);
    assert_eq!(squares[0].edges.bottom.units(), 212);
    // Without a horizontal border band in the row, no cap is emitted.
    assert_eq!(
        super::junctions(&[], &[left], &above, (true, false), None).len(),
        0
    );
}

fn drawn_band_line(
    box_dots: [i64; 4],
    color: f_office_paint::Rgb,
    (side_num, eighths, dash): (usize, i64, Option<crate::props::DashStyle>),
) -> super::DrawnLine {
    let dot = Length::UNITS_PER_INCH / 600;
    super::DrawnLine {
        edges: f_office_units::Edges {
            left: Length::from_units(box_dots[0] * dot),
            top: Length::from_units(box_dots[1] * dot),
            right: Length::from_units(box_dots[2] * dot),
            bottom: Length::from_units(box_dots[3] * dot),
        },
        color,
        dash,
        side: Some((
            side_num,
            Border {
                width: Length::from_eighth_points(eighths).unwrap(),
                dash,
                ..border()
            },
        )),
        closing: false,
    }
}

#[test]
fn row_top_dashed_vertical_emits_stub_at_corner_and_marks_small_gap_squares() {
    use crate::props::DashStyle;
    let device = crate::profile::Profile::of(crate::Target::default())
        .unwrap()
        .device();
    let dot = Length::UNITS_PER_INCH / 600;
    let top_12 = drawn_band_line(
        [0, 100, 1000, 112],
        DARK,
        (1, 12, Some(DashStyle::SmallGap)),
    );
    let left_18 = drawn_band_line([0, 100, 18, 300], LIGHT, (2, 18, Some(DashStyle::Dotted)));
    let corner = super::junctions(&[top_12], &[left_18], &[], (true, false), Some(&device));
    assert_eq!(corner.len(), 2);
    assert_eq!(corner[0].edges.bottom.units(), 112 * dot);
    assert_eq!(
        corner[0].dash,
        Some((DashStyle::SmallGap, Direction::Across))
    );
    assert_eq!(
        (
            corner[1].edges.top.units(),
            corner[1].edges.bottom.units(),
            corner[1].color
        ),
        (112 * dot, 113 * dot, LIGHT)
    );
}

#[test]
fn row_top_dashed_vertical_extends_t_down_cap_and_skips_exact_width_controls() {
    use crate::props::DashStyle;
    let device = crate::profile::Profile::of(crate::Target::default())
        .unwrap()
        .device();
    let dot = Length::UNITS_PER_INCH / 600;
    let top_12 = drawn_band_line(
        [0, 100, 1000, 112],
        DARK,
        (1, 12, Some(DashStyle::SmallGap)),
    );
    let left_18 = drawn_band_line([0, 100, 18, 300], LIGHT, (2, 18, Some(DashStyle::Dotted)));
    let above = [f_office_paint::Point {
        x: Length::from_units(0),
        y: Length::from_units(100 * dot),
    }];
    let t_down = super::junctions(&[top_12], &[left_18], &above, (true, false), Some(&device));
    assert_eq!(t_down.len(), 1);
    assert_eq!(
        (t_down[0].color, t_down[0].edges.bottom.units()),
        (LIGHT, 113 * dot)
    );
    let top_24 = drawn_band_line([0, 100, 1000, 125], DARK, (1, 24, Some(DashStyle::Dashed)));
    let control = super::junctions(&[top_24], &[left_18], &[], (true, false), Some(&device));
    assert_eq!(control.len(), 1);
    assert_eq!(control[0].edges.bottom.units(), 125 * dot);
}

#[test]
fn equal_border_top_parts_join_is_covered_on_owned_junction_squares() {
    use super::TopPart;
    use crate::props::DashStyle;
    let h = Border {
        width: Length::from_eighth_points(12).unwrap(),
        dash: Some(DashStyle::Dashed),
        ..border()
    };
    let v = Border {
        width: Length::from_eighth_points(12).unwrap(),
        dash: Some(DashStyle::DotDash),
        ..border()
    };
    let parts = [
        TopPart {
            left: Length::from_units(0),
            right: Length::from_units(100),
            border: h,
            sides: (None, Some(v)),
        },
        TopPart {
            left: Length::from_units(100),
            right: Length::from_units(200),
            border: h,
            sides: (Some(v), None),
        },
    ];
    let owned = super::joins(
        &parts,
        (Length::from_units(0), Length::from_units(200)),
        true,
    );
    assert!(matches!(owned[0], Some(super::Join::Covered)));
    // Solid equal-border parts keep Join::Cut so Word's three-rectangle split is preserved.
    let mut solid_parts = parts;
    solid_parts[0].border.dash = None;
    solid_parts[1].border.dash = None;
    let solid_cut = super::joins(
        &solid_parts,
        (Length::from_units(0), Length::from_units(200)),
        true,
    );
    assert!(matches!(solid_cut[0], Some(super::Join::Cut { .. })));
    // Distinct part borders keep Join::Cut when one matches the vertical width.
    let mut mixed = parts;
    mixed[1].border.width = Length::from_eighth_points(24).unwrap();
    let cut = super::joins(
        &mixed,
        (Length::from_units(0), Length::from_units(200)),
        true,
    );
    assert!(matches!(cut[0], Some(super::Join::Cut { .. })));
}

#[test]
fn draws_a_row_top_line_with_its_squares_in_place_then_each_line_down_and_its_foot() {
    use super::Direction::{Across, Down};
    let u = Length::from_units;
    let at = |[left, top, right, bottom]: [i64; 4], direction| {
        let edges = f_office_units::Edges {
            left: u(left),
            top: u(top),
            right: u(right),
            bottom: u(bottom),
        };
        let rect = Item::Rect(Rect {
            x: edges.left,
            y: edges.top,
            width: edges.width(),
            height: edges.height(),
            color: DARK,
        });
        (edges, direction, rect)
    };
    // The last row of a table of one cell as the row gives them: its lines across, its lines
    // down, then the squares of its four corners.
    let mut placed = vec![
        at([4, 0, 100, 4], Across),
        at([4, 96, 100, 100], Across),
        at([0, 4, 4, 96], Down),
        at([100, 4, 104, 96], Down),
        at([0, 0, 4, 4], Across),
        at([100, 0, 104, 4], Across),
        at([0, 96, 4, 100], Across),
        at([100, 96, 104, 100], Across),
    ];
    super::in_drawing_order(&mut placed);
    let order: Vec<_> = placed
        .iter()
        .map(|(edges, ..)| [edges.left.units(), edges.top.units()])
        .collect();
    assert_eq!(
        order,
        [
            [0, 0],
            [4, 0],
            [100, 0],
            [0, 4],
            [0, 96],
            [4, 96],
            [100, 4],
            [100, 96]
        ]
    );
}

fn count_black_rects(list: &f_office_paint::DisplayList) -> usize {
    list.pages()[0]
        .items()
        .iter()
        .filter(|item| matches!(item, Item::Rect(r) if r.color == f_office_paint::Rgb::BLACK))
        .count()
}

#[test]
fn shadowed_and_spaced_table_borders_add_layout_room_and_paint_black_shadows() {
    use crate::layout::testing::{NORMAL, find, p, pass_with, table};
    use crate::numbering::Numbering;

    let profile = crate::profile::Profile::of(crate::Target::default()).unwrap();
    let target = (profile.device(), profile.quirks());
    let run = |space: u32, sh: &str| {
        let bdr = format!(
            concat!(
                r#"<w:tblBorders>"#,
                r#"<w:top w:val="single" w:sz="12" w:space="{space}" w:color="2F5496"{sh}/>"#,
                r#"<w:left w:val="single" w:sz="12" w:space="{space}" w:color="2F5496"{sh}/>"#,
                r#"<w:bottom w:val="single" w:sz="12" w:space="{space}" w:color="2F5496"{sh}/>"#,
                r#"<w:right w:val="single" w:sz="12" w:space="{space}" w:color="2F5496"{sh}/>"#,
                r#"</w:tblBorders>"#
            ),
            space = space,
            sh = sh,
        );
        let body = table(&bdr, &[4000], &[("", &[&p("A")])]) + &p("Z");
        pass_with(
            &body,
            (NORMAL, Some(15)),
            None,
            Numbering::default(),
            target,
        )
        .list
    };
    let sh = r#" w:shadow="1""#;
    let lists = [run(0, ""), run(0, sh), run(6, ""), run(6, sh)];
    let xs: Vec<i64> = lists.iter().map(|l| find(l, 'A').1).collect();
    let ys: Vec<i64> = lists.iter().map(|l| find(l, 'Z').2).collect();
    assert!(xs.windows(2).all(|w| w[0] < w[1]), "xs={xs:?}");
    assert!(ys.windows(2).all(|w| w[0] < w[1]), "ys={ys:?}");
    let blacks: Vec<bool> = lists.iter().map(|l| count_black_rects(l) >= 3).collect();
    assert_eq!(blacks, [false, true, false, true]);
}

#[test]
fn spaced_table_with_shadowed_outline_and_cell_draws_black_shadows() {
    use crate::layout::testing::{NORMAL, p, pass_with, table};
    use crate::numbering::Numbering;

    let profile = crate::profile::Profile::of(crate::Target::default()).unwrap();
    let target = (profile.device(), profile.quirks());
    let tbl_pr = concat!(
        r#"<w:tblCellSpacing w:w="100" w:type="dxa"/>"#,
        r#"<w:tblBorders>"#,
        r#"<w:top w:val="single" w:sz="12" w:space="0" w:color="7030A0" w:shadow="1"/>"#,
        r#"<w:left w:val="single" w:sz="12" w:space="0" w:color="7030A0" w:shadow="1"/>"#,
        r#"<w:bottom w:val="single" w:sz="12" w:space="0" w:color="7030A0" w:shadow="1"/>"#,
        r#"<w:right w:val="single" w:sz="12" w:space="0" w:color="7030A0" w:shadow="1"/>"#,
        r#"</w:tblBorders>"#,
    );
    let cell = format!(
        concat!(
            r#"<w:tcPr><w:tcBorders>"#,
            r#"<w:top w:val="single" w:sz="12" w:space="0" w:color="ED7D31" w:shadow="1"/>"#,
            r#"<w:left w:val="single" w:sz="12" w:space="0" w:color="ED7D31" w:shadow="1"/>"#,
            r#"<w:bottom w:val="single" w:sz="12" w:space="0" w:color="ED7D31" w:shadow="1"/>"#,
            r#"<w:right w:val="single" w:sz="12" w:space="0" w:color="ED7D31" w:shadow="1"/>"#,
            r#"</w:tcBorders></w:tcPr>{}"#
        ),
        p("S")
    );
    let body = table(tbl_pr, &[4000], &[("", &[&cell])]);
    let list = pass_with(
        &body,
        (NORMAL, Some(15)),
        None,
        Numbering::default(),
        target,
    )
    .list;
    let black_rects = count_black_rects(&list);
    assert!(
        black_rects >= 6,
        "expected >= 6 black shadow rects, got {black_rects}"
    );
}

#[test]
fn piece_table_borders_use_band_layout_widths_and_align_spaced_mixed_tops() {
    use crate::layout::testing::{NORMAL, find, p, pass_with, table};
    use crate::numbering::Numbering;
    use crate::props::PieceStyle;

    let widths = [
        PieceStyle::Wave.layout_width(6),
        PieceStyle::Wave.layout_width(12),
        PieceStyle::Wave.layout_width(18),
        PieceStyle::DoubleWave.layout_width(12),
        PieceStyle::DashDotStroked.layout_width(18),
    ];
    let expected = [60, 75, 60, 105, 60].map(|t| Length::from_twips(t).unwrap());
    assert_eq!(widths, expected);

    let profile = crate::profile::Profile::of(crate::Target::default()).unwrap();
    let target = (profile.device(), profile.quirks());
    let tc = |val: &str, sz: u32, label: &str| {
        format!(
            concat!(
                r#"<w:tcPr><w:tcBorders>"#,
                r#"<w:top w:val="{val}" w:sz="{sz}" w:space="0" w:color="2F5496"/>"#,
                r#"<w:left w:val="{val}" w:sz="{sz}" w:space="0" w:color="2F5496"/>"#,
                r#"<w:bottom w:val="{val}" w:sz="{sz}" w:space="0" w:color="2F5496"/>"#,
                r#"<w:right w:val="{val}" w:sz="{sz}" w:space="0" w:color="2F5496"/>"#,
                r#"</w:tcBorders></w:tcPr>{}"#
            ),
            p(label),
            val = val,
            sz = sz,
        )
    };
    let c1 = tc("wave", 12, "A");
    let c2 = tc("doubleWave", 12, "B");
    let c3 = tc("dashDotStroked", 18, "C");
    let body = table(
        r#"<w:tblCellSpacing w:w="100" w:type="dxa"/>"#,
        &[2800, 2800, 2800],
        &[("", &[&c1, &c2, &c3])],
    );
    let out = pass_with(
        &body,
        (NORMAL, Some(15)),
        None,
        Numbering::default(),
        target,
    );
    let ys = ['A', 'B', 'C'].map(|ch| find(&out.list, ch).2);
    assert_eq!(ys[0], ys[1]);
    assert_eq!(ys[1], ys[2]);
    let missing = out
        .warnings
        .iter()
        .filter(|(w, _)| matches!(w, crate::Warning::BorderPiecesNotDrawn { .. }))
        .count();
    assert_eq!(missing, 3);
}

#[test]
fn piece_table_borders_widen_collapsed_rows_over_single_borders() {
    use crate::layout::testing::{NORMAL, find, p, pass_with, table};
    use crate::numbering::Numbering;

    let profile = crate::profile::Profile::of(crate::Target::default()).unwrap();
    let target = (profile.device(), profile.quirks());
    let run = |val: &str| {
        let bdr = format!(
            concat!(
                r#"<w:tblBorders>"#,
                r#"<w:top w:val="{val}" w:sz="12" w:space="0" w:color="7030A0"/>"#,
                r#"<w:left w:val="{val}" w:sz="12" w:space="0" w:color="7030A0"/>"#,
                r#"<w:bottom w:val="{val}" w:sz="12" w:space="0" w:color="7030A0"/>"#,
                r#"<w:right w:val="{val}" w:sz="12" w:space="0" w:color="7030A0"/>"#,
                r#"</w:tblBorders>"#,
            ),
            val = val,
        );
        let body = table(&bdr, &[4000], &[("", &[&p("A")])]) + &p("Z");
        pass_with(
            &body,
            (NORMAL, Some(15)),
            None,
            Numbering::default(),
            target,
        )
        .list
    };
    let single = run("single");
    let double_wave = run("doubleWave");
    assert!(find(&double_wave, 'A').1 > find(&single, 'A').1);
    assert!(find(&double_wave, 'Z').2 > find(&single, 'Z').2);
}

fn stepped_border_test_items(rows: &[(&str, &[&str])], cols: &[i64]) -> Vec<Item> {
    use crate::layout::testing::{NORMAL, drawn_items, on_base_with, pass_with, table};
    use crate::numbering::Numbering;
    use crate::quirks::{TableJoints, TableJunctionSquares, TableLines};

    let side = |tag: &str, sz: u32, color: &str| {
        format!(r#"<w:{tag} w:val="single" w:sz="{sz}" w:space="0" w:color="{color}"/>"#)
    };
    let width: i64 = cols.iter().sum();
    let tbl_pr = format!(
        r#"<w:tblW w:w="{width}" w:type="dxa"/><w:tblBorders>{}{}{}{}{}{}</w:tblBorders>"#,
        side("top", 6, "404040"),
        side("left", 6, "404040"),
        side("bottom", 6, "404040"),
        side("right", 6, "404040"),
        side("insideH", 4, "A6A6A6"),
        side("insideV", 4, "A6A6A6"),
    );
    let xml = table(&tbl_pr, cols, rows);
    let target = on_base_with(|profile| {
        profile
            .with_variant(TableLines::RoundsCenters)
            .with_variant(TableJunctionSquares::Owned)
            .with_variant(TableJoints::Nested)
    });
    let list = pass_with(&xml, (NORMAL, Some(15)), None, Numbering::default(), target).list;
    drawn_items(&list.pages()[0])
}

#[test]
fn stepped_vertical_border_lets_thicker_top_border_own_junction_and_spill_right() {
    use crate::layout::testing::p;

    let side = |tag: &str, val: &str, sz: u32, color: &str| {
        format!(r#"<w:{tag} w:val="{val}" w:sz="{sz}" w:space="0" w:color="{color}"/>"#)
    };
    let cell = |borders: &str, text: &str| {
        format!(
            r#"<w:tcPr><w:tcW w:w="3000" w:type="dxa"/><w:tcBorders>{borders}</w:tcBorders></w:tcPr>{}"#,
            p(text)
        )
    };
    let r0 = [
        cell(&side("right", "double", 6, "2F5496"), "a"),
        cell(&side("right", "single", 12, "375623"), "b"),
        cell("", "c"),
    ];
    let r1 = [
        cell(&side("top", "single", 12, "BF8F00"), "d"),
        cell(&side("top", "triple", 6, "7030A0"), "e"),
        cell("", "f"),
    ];
    let items = stepped_border_test_items(
        &[
            ("", &[&r0[0], &r0[1], &r0[2]]),
            ("", &[&r1[0], &r1[1], &r1[2]]),
        ],
        &[3000, 3000, 3000],
    );
    let rgb = |r, g, b| Rgb { r, g, b };
    let (gold, purple, blue, green, gray) = (
        rgb(0xBF, 0x8F, 0x00),
        rgb(0x70, 0x30, 0xA0),
        rgb(0x2F, 0x54, 0x96),
        rgb(0x37, 0x56, 0x23),
        rgb(0xA6, 0xA6, 0xA6),
    );
    let span_of = |color: Rgb| {
        items
            .iter()
            .filter_map(|it| match it {
                Item::Rect(r) if r.color == color => Some((r.x, r.x + r.width)),
                _ => None,
            })
            .fold(
                (Length::from_units(i64::MAX), Length::from_units(i64::MIN)),
                |(lo, hi), (a, b)| (lo.min(a), hi.max(b)),
            )
    };
    let (blue_left, _) = span_of(blue);
    let (green_left, green_right) = span_of(green);
    let (_, gold_right) = span_of(gold);
    let (purple_left, purple_right) = span_of(purple);
    // Gold stops at row 0's double vertical left edge; purple owns the junction from there.
    assert_eq!(gold_right, blue_left);
    assert_eq!(purple_left, blue_left);
    // Purple triple 6 (5 * 0.72 = 3.60 pt) spills 3.60 pt right of green's left edge.
    let triple_h = Length::from_units(360 * (Length::UNITS_PER_POINT / 100));
    assert_eq!(purple_right, green_left + triple_h);
    // Col 2 gray top border starts at green's right edge and paints after purple's spill.
    let purple_spill_idx = items
        .iter()
        .rposition(
            |it| matches!(it, Item::Rect(r) if r.color == purple && r.x + r.width == purple_right),
        )
        .expect("purple spill");
    let gray_top_idx = items
        .iter()
        .position(|it| {
            matches!(
                it,
                Item::Rect(r)
                    if r.color == gray
                        && r.x == green_right
                        && r.width > Length::from_points(50).expect("50 pt")
            )
        })
        .expect("gray col2 top");
    assert!(purple_spill_idx < gray_top_idx);
}

#[test]
fn stepped_vertical_border_equal_width_top_tie_prefers_darker_and_uniform_vertical_does_not_spill()
{
    use crate::layout::testing::p;

    let side = |tag: &str, val: &str, sz: u32, color: &str| {
        format!(r#"<w:{tag} w:val="{val}" w:sz="{sz}" w:space="0" w:color="{color}"/>"#)
    };
    let cell = |borders: &str, text: &str| {
        format!(
            r#"<w:tcPr><w:tcW w:w="3000" w:type="dxa"/><w:tcBorders>{borders}</w:tcBorders></w:tcPr>{}"#,
            p(text)
        )
    };
    let r0_step = [
        cell(&side("right", "single", 18, "375623"), "a"),
        cell("", "b"),
    ];
    let r1_step = [
        cell(&side("top", "single", 12, "BF8F00"), "c"),
        cell(&side("top", "single", 12, "1F4E79"), "d"),
    ];
    let stepped = stepped_border_test_items(
        &[
            ("", &[&r0_step[0], &r0_step[1]]),
            ("", &[&r1_step[0], &r1_step[1]]),
        ],
        &[3000, 3000],
    );
    let min_x = |items: &[Item], r, g, b| {
        items
            .iter()
            .filter_map(|it| match it {
                Item::Rect(rect) if rect.color == Rgb { r, g, b } => Some(rect.x),
                _ => None,
            })
            .min()
            .expect("rect of color")
    };
    assert_eq!(
        min_x(&stepped, 0x1F, 0x4E, 0x79),
        min_x(&stepped, 0x37, 0x56, 0x23)
    );

    // Uniform vertical (single 4 above and below): triple 6 does not spill past the vertical line.
    let r0_uni = [cell("", "a"), cell("", "b")];
    let r1_uni = [
        cell(&side("top", "triple", 6, "7030A0"), "c"),
        cell("", "d"),
    ];
    let uniform = stepped_border_test_items(
        &[
            ("", &[&r0_uni[0], &r0_uni[1]]),
            ("", &[&r1_uni[0], &r1_uni[1]]),
        ],
        &[3000, 3000],
    );
    let purple_right = uniform
        .iter()
        .filter_map(|it| match it {
            Item::Rect(r)
                if r.color
                    == Rgb {
                        r: 0x70,
                        g: 0x30,
                        b: 0xA0,
                    } =>
            {
                Some(r.x + r.width)
            }
            _ => None,
        })
        .max()
        .expect("purple triple");
    let gray_v_right = uniform
        .iter()
        .filter_map(|it| match it {
            Item::Rect(r)
                if r.color
                    == Rgb {
                        r: 0xA6,
                        g: 0xA6,
                        b: 0xA6,
                    }
                    && r.height > Length::from_points(5).expect("5 pt") =>
            {
                Some(r.x + r.width)
            }
            _ => None,
        })
        .min()
        .expect("gray insideV");
    assert!(purple_right <= gray_v_right);
}

fn shadow_space_border_items(space: u32) -> Vec<Item> {
    use crate::layout::testing::{NORMAL, drawn_items, p, pass_with, table};
    use crate::numbering::Numbering;

    let profile = crate::profile::Profile::of(crate::Target::default()).expect("profile");
    let mut quirks = profile.quirks();
    quirks.table_junction_squares = crate::quirks::TableJunctionSquares::Owned;
    let bdr = format!(
        concat!(
            r#"<w:tblBorders>"#,
            r#"<w:top w:val="single" w:sz="12" w:space="{space}" w:color="2F5496" w:shadow="1"/>"#,
            r#"<w:left w:val="single" w:sz="12" w:space="{space}" w:color="2F5496" w:shadow="1"/>"#,
            r#"<w:bottom w:val="single" w:sz="12" w:space="{space}" w:color="2F5496" w:shadow="1"/>"#,
            r#"<w:right w:val="single" w:sz="12" w:space="{space}" w:color="2F5496" w:shadow="1"/>"#,
            r#"<w:insideH w:val="single" w:sz="6" w:space="0" w:color="A6A6A6"/>"#,
            r#"<w:insideV w:val="single" w:sz="6" w:space="0" w:color="A6A6A6"/>"#,
            r#"</w:tblBorders>"#,
        ),
        space = space,
    );
    let body = table(
        &bdr,
        &[3000, 3000],
        &[("", &[&p("A"), &p("B")]), ("", &[&p("C"), &p("D")])],
    );
    let out = pass_with(
        &body,
        (NORMAL, Some(15)),
        None,
        Numbering::default(),
        (profile.device(), quirks),
    );
    drawn_items(out.list.pages().first().expect("page"))
}

#[test]
fn shadowed_and_spaced_t_across_junction_and_inside_v_stay_within_word_bands() {
    let items = shadow_space_border_items(5);
    let blue = Rgb {
        r: 0x2F,
        g: 0x54,
        b: 0x96,
    };
    let gray = Rgb {
        r: 0xA6,
        g: 0xA6,
        b: 0xA6,
    };
    let room_expected = Length::from_units(780 * (Length::UNITS_PER_POINT / 100)); // 4.92 + 1.44 + 1.44 = 7.80 pt
    // Interior insideV must not extend into the 5 pt horizontal w:space gap.
    let inside_v: Vec<&Rect> = items
        .iter()
        .filter_map(|it| match it {
            Item::Rect(r) if r.color == gray && r.height > r.width => Some(r),
            _ => None,
        })
        .collect();
    let v_left = inside_v.iter().map(|r| r.x).min().expect("insideV x");
    let v_top = inside_v.iter().map(|r| r.y).min().expect("insideV top");
    let v_bot = inside_v
        .iter()
        .map(|r| r.y + r.height)
        .max()
        .expect("insideV bottom");
    let top_blue_y = items
        .iter()
        .filter_map(|it| match it {
            Item::Rect(r) if r.color == blue && r.width > room_expected => Some(r.y),
            _ => None,
        })
        .min()
        .expect("top blue");
    assert!(
        v_top - top_blue_y >= Length::from_points(5).expect("5 pt"),
        "insideV must stop at cell body below top w:space"
    );
    // Both top and bottom T-across junctions emit a room-wide black shadow above a room-wide blue line at v_left.
    let junc_blacks: Vec<&Rect> = items
        .iter()
        .filter_map(|it| match it {
            Item::Rect(r) if r.color == Rgb::BLACK && r.x == v_left && r.width == room_expected => {
                Some(r)
            }
            _ => None,
        })
        .collect();
    assert_eq!(junc_blacks.len(), 2, "top and bottom T-across black caps");
    assert!(
        junc_blacks.iter().any(|r| r.y + r.height == top_blue_y),
        "top T-across black cap lies directly above top blue line"
    );
    assert!(
        junc_blacks.iter().any(|r| r.y == v_bot),
        "bottom T-across black cap starts at bottom_band_top (v_bot)"
    );
}

#[test]
fn shadowed_vertical_border_emits_shifted_seam_tick_without_shadow_at_inside_h() {
    let items = shadow_space_border_items(6);
    let blue = Rgb {
        r: 0x2F,
        g: 0x54,
        b: 0x96,
    };
    let gray = Rgb {
        r: 0xA6,
        g: 0xA6,
        b: 0xA6,
    };
    let inside_h = items
        .iter()
        .find_map(|it| match it {
            Item::Rect(r) if r.color == gray && r.width > r.height => Some(r),
            _ => None,
        })
        .expect("insideH rect");
    // No black vertical shadow passes through the insideH seam band.
    let black_in_seam = items.iter().any(|it| match it {
        Item::Rect(r) => {
            r.color == Rgb::BLACK
                && r.y < inside_h.y + inside_h.height
                && r.y + r.height > inside_h.y
        }
        _ => false,
    });
    assert!(!black_in_seam, "vertical shadow must stop at insideH seam");
    // Left and right colored seam ticks paint across insideH shifted left by (space - shadow) = 4.56 pt.
    let seam_ticks: Vec<&Rect> = items
        .iter()
        .filter_map(|it| match it {
            Item::Rect(r)
                if r.color == blue
                    && r.y == inside_h.y
                    && r.height >= inside_h.height
                    && r.height < Length::from_points(2).expect("2 pt") =>
            {
                Some(r)
            }
            _ => None,
        })
        .collect();
    assert_eq!(seam_ticks.len(), 2, "left and right outer seam ticks");
    let body_left_x = items
        .iter()
        .filter_map(|it| match it {
            Item::Rect(r)
                if r.color == blue && r.height > Length::from_points(10).expect("10 pt") =>
            {
                Some(r.x)
            }
            _ => None,
        })
        .min()
        .expect("left vertical body");
    let left_tick_x = seam_ticks.iter().map(|r| r.x).min().expect("left tick");
    let expected_shift = Length::from_units(456 * (Length::UNITS_PER_POINT / 100)); // 6.00 - 1.44 = 4.56 pt
    assert_eq!(body_left_x - left_tick_x, expected_shift);
}
