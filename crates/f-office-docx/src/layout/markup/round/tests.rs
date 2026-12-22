use super::{RoundSizes, balloon, connector};
use crate::layout::decisions::RoundStrokes;
use crate::layout::markup::{AnchorLine, Transform};
use f_office_paint::{Item, PathCommand, Point, Rgb};
use f_office_units::{Length, div_round};

/// Hundredths of a point.
fn points(hundredths: i64) -> Length {
    Length::from_units(hundredths * Length::UNITS_PER_POINT / 100)
}

/// The transform of a page whose span of `span` hundredths of a point fills a paper `paper`
/// hundredths of a point wide, from the paper's top left corner.
fn transform(paper: i64, span: i64) -> Transform {
    Transform {
        scale: (points(paper).units(), points(span).units()),
        x0: Length::ZERO,
        y0: Length::ZERO,
    }
}

/// The points of the outlines of a path item.
fn path_points(item: &Item) -> Vec<Point> {
    let Item::Path(path) = item else {
        panic!("not a path: {item:?}");
    };
    path.commands
        .iter()
        .flat_map(|command| match *command {
            PathCommand::MoveTo(p) | PathCommand::LineTo(p) => vec![p],
            PathCommand::QuadTo(c, p) => vec![c, p],
            PathCommand::CubicTo(a, b, p) => vec![a, b, p],
            PathCommand::Close => Vec::new(),
        })
        .collect()
}

/// The left, top, right and bottom of points.
fn bounds(points: &[Point]) -> (Length, Length, Length, Length) {
    let xs = || points.iter().map(|p| p.x);
    let ys = || points.iter().map(|p| p.y);
    (
        xs().min().unwrap(),
        ys().min().unwrap(),
        xs().max().unwrap(),
        ys().max().unwrap(),
    )
}

#[test]
fn holds_a_balloons_line_on_whole_steps_of_1_3000_inch_on_the_paper() {
    // Letter with margins of 1 in: 612 pt hold 540 pt and the markup area's 266.4 pt.
    let letter = transform(61_200, 80_640);
    // 0.48 pt at 0.7589 is 0.364 pt on the paper, which holds 15 steps: 0.36 pt.
    let paper = |t: Transform| t.len(RoundSizes::of(t, RoundStrokes::Paper).line);
    let near = |a: Length, b: Length| (a - b).units().abs() <= 1;
    assert!(near(paper(letter), points(36)), "{:?}", paper(letter));
    // At 0.578 the paper holds 12 steps, 0.288 pt, and at 1.044 21 steps, 0.504 pt.
    let wide = transform(61_200, 105_840);
    let short = transform(84_189, 80_640);
    let steps = |n: i64| Length::from_units(div_round(n * Length::UNITS_PER_INCH, 3_000));
    assert!(near(paper(wide), steps(12)), "{:?}", paper(wide));
    assert!(near(paper(short), steps(21)), "{:?}", paper(short));
    // The squares of the connector keep their sizes on the paper.
    let sizes = RoundSizes::of(wide, RoundStrokes::Paper);
    assert!(near(wide.len(sizes.dot), points(14)));
    assert!(near(wide.len(sizes.step), points(28)));
}

#[test]
fn draws_the_connectors_and_marks_of_word_for_mac_in_dots_of_the_page() {
    let near = |a: Length, b: Length| (a - b).units().abs() <= 1;
    for t in [transform(61_200, 80_640), transform(61_200, 105_840)] {
        let sizes = RoundSizes::of(t, RoundStrokes::PageDots);
        // dashes of 0.72 pt, as far apart, in a line of 0.24 pt, whatever the paper's scale.
        assert!(near(sizes.dot, points(24)));
        assert!(near(sizes.dash, points(72)));
        assert!(near(sizes.step, points(144)));
        assert!(near(sizes.mark_line, points(24)));
        assert_eq!(sizes.mark_drop, Length::ZERO);
    }
}

#[test]
fn draws_a_balloon_as_a_fill_inside_the_middle_of_its_line_and_a_ring_about_it() {
    let sizes = RoundSizes::of(transform(61_200, 80_640), RoundStrokes::Paper);
    let edges = (points(57_087), points(7_200), points(80_380), points(8_820));
    let [fill, ring] = balloon(
        edges,
        (crate::params::ROUND_BALLOON_RADIUS, sizes),
        (Rgb::WHITE, Rgb::BLACK),
    );
    assert_eq!(bounds(&path_points(&fill)), edges);
    let half = sizes.line.div_round(2);
    let outer = (
        edges.0 - half,
        edges.1 - half,
        edges.2 + half,
        edges.3 + half,
    );
    assert_eq!(bounds(&path_points(&ring)), outer);
    let Item::Path(ring) = ring else {
        panic!("the ring is a path");
    };
    let starts = ring
        .commands
        .iter()
        .filter(|c| matches!(c, PathCommand::MoveTo(_)))
        .count();
    assert_eq!(starts, 2, "the ring's outer and inner outlines");
    assert_eq!(ring.color, Rgb::BLACK);
}

#[test]
fn runs_a_connector_from_the_balloon_down_to_the_elbow_and_along_the_line_to_its_anchor() {
    let sizes = RoundSizes::of(transform(61_200, 80_640), RoundStrokes::Paper);
    let right = points(54_000);
    let corner = Point {
        x: right + points(3_087),
        y: points(7_200),
    };
    let line = AnchorLine {
        top: points(7_200),
        bottom: points(8_543),
        level: points(8_543),
        at: Some(points(21_920)),
    };
    let items = connector(right, corner, line, sizes, (Rgb::BLACK, false));
    assert_eq!(items.len(), 2, "the slant and the level line");
    let slant = bounds(&path_points(&items[0]));
    let level = bounds(&path_points(&items[1]));
    // The slant starts at the balloon's left edge 6 pt below its top, and ends at the elbow
    // at the line's bottom.
    let (dot, elbow) = (sizes.dot, right + points(447));
    assert!(
        slant.2 <= corner.x + dot && slant.2 >= corner.x - dot,
        "{slant:?}"
    );
    assert!(slant.1 >= corner.y + points(600) - dot, "{slant:?}");
    assert!(
        slant.0 >= elbow - dot && slant.3 <= line.bottom + dot,
        "{slant:?}"
    );
    // The level line runs along the line's bottom from the elbow to the anchor.
    assert!(
        level.0 >= points(21_920) - dot && level.2 <= elbow + dot,
        "{level:?}"
    );
    assert!(
        level.1 >= line.bottom - dot && level.3 <= line.bottom + dot,
        "{level:?}"
    );
}

#[test]
fn runs_the_connector_of_an_anchor_without_a_place_to_the_middle_of_its_line() {
    let sizes = RoundSizes::of(transform(61_200, 80_640), RoundStrokes::Paper);
    let right = points(54_000);
    let corner = Point {
        x: right + points(3_087),
        y: points(7_200),
    };
    let line = AnchorLine {
        top: points(7_200),
        bottom: points(8_543),
        level: points(8_543),
        at: None,
    };
    let items = connector(right, corner, line, sizes, (Rgb::BLACK, false));
    assert_eq!(items.len(), 1, "the slant alone");
    let slant = bounds(&path_points(&items[0]));
    let middle = line.top + (line.bottom - line.top).div_round(2);
    assert!(
        slant.3 <= middle + sizes.dot && slant.3 >= middle - sizes.dot,
        "{slant:?}"
    );
    assert!(slant.0 >= right + points(447) - sizes.dot, "{slant:?}");
}

/// The corners of a triangle's fill: its first outline's points.
fn corners(item: &Item) -> Vec<Point> {
    path_points(item)
}

#[test]
fn marks_the_anchor_of_a_change_with_a_triangle_pointing_up_at_its_place() {
    // Letter at the scale 0.7589, where the triangle's drop of 0.06 pt on the paper is
    // 0.079 pt on the page.
    let t = transform(61_200, 80_640);
    let sizes = RoundSizes::of(t, RoundStrokes::Paper);
    let right = points(54_000);
    let corner = Point {
        x: right + points(3_087),
        y: points(7_200),
    };
    let line = AnchorLine {
        top: points(7_200),
        bottom: points(8_543),
        level: points(8_543),
        at: Some(points(21_920)),
    };
    let items = connector(right, corner, line, sizes, (Rgb::BLACK, true));
    assert_eq!(
        items.len(),
        4,
        "the slant, the level line, the fill and the ring"
    );
    let drop = sizes.mark_drop;
    assert!((t.len(drop) - points(6)).units().abs() <= 1, "{drop:?}");
    let fill = corners(&items[2]);
    let base = line.bottom + drop;
    assert_eq!(
        fill,
        [
            Point {
                x: points(21_920),
                y: base - points(300),
            },
            Point {
                x: points(21_920) - points(144),
                y: base,
            },
            Point {
                x: points(21_920) + points(144),
                y: base,
            },
        ]
    );
    // The ring reaches half its line, 0.072 pt on the paper, past the fill on each side.
    let ring = bounds(&path_points(&items[3]));
    let half = sizes.mark_line.div_round(2);
    assert!((t.len(half * 2) - points(14)).units().abs() <= Length::UNITS_PER_POINT / 200);
    assert_eq!(ring.0, points(21_920) - points(144) - half);
    assert_eq!(ring.3, base + half);
}

#[test]
fn marks_a_change_of_a_paragraph_with_a_short_level_line_to_a_triangle_pointing_left() {
    let sizes = RoundSizes::of(transform(61_200, 80_640), RoundStrokes::Paper);
    let right = points(54_000);
    let corner = Point {
        x: right + points(3_087),
        y: points(7_200),
    };
    let line = AnchorLine {
        top: points(7_200),
        bottom: points(8_543),
        level: points(8_543),
        at: None,
    };
    let items = connector(right, corner, line, sizes, (Rgb::BLACK, true));
    assert_eq!(
        items.len(),
        4,
        "the slant, the short level line, the fill and the ring"
    );
    let middle = line.top + (line.bottom - line.top).div_round(2);
    // The short level line runs from the elbow at 4.47 pt to the triangle's base at 3.09 pt.
    let level = bounds(&path_points(&items[1]));
    let dot = sizes.dot;
    assert!(
        level.0 >= right + points(309) - dot && level.2 <= right + points(447) + dot,
        "{level:?}"
    );
    assert!(
        level.1 >= middle - dot && level.3 <= middle + dot,
        "{level:?}"
    );
    let y = middle + sizes.mark_drop;
    assert_eq!(
        corners(&items[2]),
        [
            Point {
                x: right + points(9),
                y,
            },
            Point {
                x: right + points(309),
                y: y - points(144),
            },
            Point {
                x: right + points(309),
                y: y + points(144),
            },
        ]
    );
}
