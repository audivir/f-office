//! The lines of paragraph borders of a dash style, which a target can draw as their dashes, a
//! side line in pieces at the box's corners.

use crate::layout::testing::{NORMAL, pass_with, rects, target_at};
use crate::numbering::Numbering;
use crate::quirks::{NoneBorders, ParagraphBorderDashes, SmallGapBorders};

/// A rectangle of a page in device dots: x, y, width and height, as `rects` gives it.
type Rect = (i64, i64, i64, i64);

/// The rectangles of the first page, in order, of one paragraph whose `w:pBdr` holds `sides`,
/// laid out on a device of 300 dots an inch under `rule`, with the space of a border of none
/// kept.
fn boxed(sides: &str, rule: ParagraphBorderDashes) -> Vec<Rect> {
    let body = format!("<w:p><w:pPr><w:pBdr>{sides}</w:pBdr></w:pPr><w:r><w:t>a</w:t></w:r></w:p>");
    let target = target_at(300, |p| {
        p.with_variant(rule).with_variant(NoneBorders::KeepSpace)
    });
    let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
    let mut drawn = rects(&list, 0);
    drawn.sort_unstable();
    drawn
}

/// A side of `w:pBdr` named `name` of the style `style`, 3 pt wide, with a space of `space` pt.
fn side(name: &str, style: &str, space: u32) -> String {
    format!(r#"<w:{name} w:val="{style}" w:sz="24" w:space="{space}"/>"#)
}

/// The starts and ends of the dashes of `pattern`, in widths of a line `width` dots wide, from
/// a dash at `start` to `end`, the last one cut at `end`.
fn dashes(pattern: &[i64], (start, end): (i64, i64), width: i64) -> Vec<(i64, i64)> {
    let mut out = Vec::new();
    let mut at = start;
    for (index, widths) in pattern.iter().cycle().enumerate() {
        if at >= end {
            break;
        }
        let next = at + widths * width;
        if index % 2 == 0 {
            out.push((at, next.min(end)));
        }
        at = next;
    }
    out
}

/// The rectangles of the dashes of `pattern` along the side line `side` from `start` to `end`.
fn side_dashes(pattern: &[i64], side: Rect, (start, end): (i64, i64)) -> Vec<Rect> {
    dashes(pattern, (start, end), side.2)
        .into_iter()
        .map(|(a, z)| (side.0, a, side.2, z - a))
        .collect()
}

#[test]
fn draws_a_dotted_box_as_dashes_with_whole_corner_pieces_where_the_target_does() {
    let sides = [
        side("top", "dotted", 1),
        side("left", "dotted", 4),
        side("bottom", "dotted", 1),
        side("right", "dotted", 4),
    ]
    .concat();
    let solid = boxed(&sides, ParagraphBorderDashes::DrawsSolid);
    let [left, top, bottom, right] = solid[..] else {
        panic!("{solid:?}")
    };
    // A line of 3 pt, 12.5 dots, is drawn 12 dots wide. The side lines run from the top line's
    // top to within a dot of the bottom line's bottom, which lies on dots of its own.
    assert_eq!([left.2, top.3, bottom.3, right.2], [12; 4]);
    assert_eq!(left.1, top.1);
    assert!((left.1 + left.3 - bottom.1 - bottom.3).abs() <= 1);
    let mut expected = Vec::new();
    // The top and bottom lines: a dash of one width and a gap of one width from the left end.
    for line in [top, bottom] {
        for (a, z) in dashes(&[1, 1], (line.0, line.0 + line.2), 12) {
            expected.push((a, line.1, z - a, line.3));
        }
    }
    // Each side line: a corner piece as high as the top line, its dashes from below it, and a
    // corner piece from the bottom line's top to the side line's end.
    for line in [left, right] {
        expected.push((line.0, top.1, line.2, top.3));
        expected.extend(side_dashes(&[1, 1], line, (top.1 + top.3, bottom.1)));
        expected.push((line.0, bottom.1, line.2, line.1 + line.3 - bottom.1));
    }
    expected.sort_unstable();
    assert_eq!(boxed(&sides, ParagraphBorderDashes::BoxPieces), expected);
}

#[test]
fn dashes_a_side_line_from_its_top_where_the_box_draws_no_line_there() {
    // Dashed sides without a top line, below a top border of none with a space, and above a
    // single bottom line: no corner piece at the top, a whole one at the bottom.
    let sides = [
        r#"<w:top w:val="none" w:sz="0" w:space="10"/>"#.to_owned(),
        side("left", "dashed", 4),
        side("bottom", "single", 1),
        side("right", "dashed", 4),
    ]
    .concat();
    let solid = boxed(&sides, ParagraphBorderDashes::DrawsSolid);
    let [left, bottom, right] = solid[..] else {
        panic!("{solid:?}")
    };
    let mut expected = vec![bottom];
    for line in [left, right] {
        expected.extend(side_dashes(&[3, 1], line, (line.1, bottom.1)));
        expected.push((line.0, bottom.1, line.2, line.1 + line.3 - bottom.1));
    }
    expected.sort_unstable();
    assert_eq!(boxed(&sides, ParagraphBorderDashes::BoxPieces), expected);
}

#[test]
fn draws_a_box_of_solid_lines_whole_under_each_rule() {
    let sides = ["top", "left", "bottom", "right"]
        .map(|name| side(name, "single", 2))
        .concat();
    assert_eq!(
        boxed(&sides, ParagraphBorderDashes::BoxPieces),
        boxed(&sides, ParagraphBorderDashes::DrawsSolid)
    );
}

/// The rectangles of the first page, in order, of one paragraph with a box of `dashSmallGap`,
/// 3 pt wide, laid out as [`boxed`] lays it out under `ParagraphBorderDashes::BoxPieces`, on a
/// device that draws the lines of `dashSmallGap` as `rule` says.
fn small_gap_box(rule: SmallGapBorders) -> Vec<Rect> {
    let sides = [
        side("top", "dashSmallGap", 1),
        side("left", "dashSmallGap", 4),
        side("bottom", "dashSmallGap", 1),
        side("right", "dashSmallGap", 4),
    ]
    .concat();
    let body = format!("<w:p><w:pPr><w:pBdr>{sides}</w:pBdr></w:pPr><w:r><w:t>a</w:t></w:r></w:p>");
    let target = target_at(300, |p| {
        p.with_variant(ParagraphBorderDashes::BoxPieces)
            .with_variant(NoneBorders::KeepSpace)
            .with_variant(rule)
    });
    let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
    let mut drawn = rects(&list, 0);
    drawn.sort_unstable();
    drawn
}

/// The parts from `start` to `end` (in 300 dpi dots) of the dashes of `dashSmallGap`, of a line
/// `width` dots wide, quantized to Word's 200 dpi tile grid (`3/2` dots per pixel).
fn page_dashes((start, end): (i64, i64), width: i64) -> Vec<(i64, i64)> {
    let dot = crate::grid::DOT;
    let pixel = f_office_units::Length::UNITS_PER_INCH / 200;
    let (s, e, w) = (start * dot, end * dot, width * dot);
    let repeat = 5 * w;
    let n = repeat / pixel;
    let gap_at = i128::from(w) * 4 * i128::from(n);
    let period = i128::from(repeat) * i128::from(n);
    let mut runs = Vec::new();
    let mut run_start: Option<i64> = None;
    for i in 0..n {
        let phase =
            (i128::from(s) * i128::from(n) + i128::from(i) * i128::from(repeat)).rem_euclid(period);
        let at = i64::try_from((i128::from(i) * i128::from(repeat)) / i128::from(n)).unwrap();
        match (phase < gap_at, run_start) {
            (true, None) => run_start = Some(at),
            (false, Some(from)) => {
                runs.push((from, at));
                run_start = None;
            }
            _ => {}
        }
    }
    if let Some(from) = run_start {
        runs.push((from, repeat));
    }
    let mut spans: Vec<(i64, i64)> = Vec::new();
    let mut base = s;
    while base < e {
        for &(r0, r1) in &runs {
            let (from, to) = (base + r0, (base + r1).min(e));
            if from >= to {
                continue;
            }
            if let Some(last) = spans.last_mut()
                && last.1 == from
            {
                last.1 = to;
            } else {
                spans.push((from, to));
            }
        }
        base += repeat;
    }
    let dots = |u: i64| u / dot;
    spans
        .into_iter()
        .map(|(from, to)| (dots(from), dots(from) + dots(to - from)))
        .collect()
}

#[test]
fn draws_a_small_gap_box_as_dashes_fixed_to_the_page_with_whole_corner_squares() {
    let solid = small_gap_box(SmallGapBorders::DrawsSolid);
    let [left, top, bottom, right] = solid[..] else {
        panic!("{solid:?}")
    };
    let mut expected = Vec::new();
    // The top and bottom lines: a square as long as the line is wide at each end, and the
    // dashes fixed to the page between them.
    for line in [top, bottom] {
        let (start, end, width) = (line.0, line.0 + line.2, line.3);
        expected.push((start, line.1, width, width));
        for (a, z) in page_dashes((start + width, end - width), width) {
            expected.push((a, line.1, z - a, width));
        }
        expected.push((end - width, line.1, width, width));
    }
    // Each side line: the corner pieces as high as the top and bottom lines, and the dashes
    // fixed to the page between them.
    for line in [left, right] {
        expected.push((line.0, top.1, line.2, top.3));
        for (a, z) in page_dashes((top.1 + top.3, bottom.1), line.2) {
            expected.push((line.0, a, line.2, z - a));
        }
        // The last corner piece ends where the side line ends.
        expected.push((line.0, bottom.1, line.2, line.1 + line.3 - bottom.1));
    }
    expected.sort_unstable();
    assert_eq!(small_gap_box(SmallGapBorders::PageDashes), expected);
}
