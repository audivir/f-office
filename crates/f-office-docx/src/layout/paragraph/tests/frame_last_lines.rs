//! Where the last line of a frame with a height sits (quirk `FrameLastLine`).

use crate::layout::testing::{find, on_base_with, p, pass_with};
use crate::numbering::Numbering;
use crate::quirks::FrameLastLine;

/// The lines of a frame of the tests.
#[derive(Clone, Copy, Debug)]
enum FrameLines {
    /// One line of single spacing in the fake font at 12.5 pt, whose height rounds down to whole
    /// dots.
    Single,
    /// One line of single spacing at 10 pt, whose height rounds up.
    SingleRoundsUp,
    /// One line of single spacing with space after.
    SpacedAfter,
    /// A line of 1.15 times single spacing above a line of single spacing.
    MultipleAbove,
    /// One line in the fake font at 12.5 pt, whose single line is 250 twips, of at-least
    /// spacing with the given minimum in twips.
    AtLeast(i64),
}

/// How tall a frame of the tests is.
#[derive(Clone, Copy, Debug)]
enum FrameHeight {
    /// Exactly the given twips (`w:hRule="exact"`).
    Exact(i64),
    /// At least the given twips (`w:hRule="atLeast"`).
    AtLeast(i64),
    /// As tall as its content.
    Content,
}

/// Where a frame placed from the page with `lines`, of `height`, puts the baseline of its last
/// line, the letter `a`, under `rule`, in dots.
fn last_line(height: FrameHeight, lines: FrameLines, rule: FrameLastLine) -> i64 {
    last_line_at(2003, height, lines, rule)
}

/// As [`last_line`], for a frame `y` twips down the page.
fn last_line_at(y: i64, height: FrameHeight, lines: FrameLines, rule: FrameLastLine) -> i64 {
    let h = match height {
        FrameHeight::Exact(twips) => format!(r#" w:h="{twips}" w:hRule="exact""#),
        FrameHeight::AtLeast(twips) => format!(r#" w:h="{twips}" w:hRule="atLeast""#),
        FrameHeight::Content => String::new(),
    };
    let sized = |size: i64, line: i64, after: i64, letter: char| {
        format!(
            r#"<w:p><w:pPr><w:framePr w:w="3000"{h} w:wrap="notBeside" w:vAnchor="page" w:hAnchor="page" w:x="1440" w:y="{y}"/><w:spacing w:before="0" w:after="{after}" w:line="{line}" w:lineRule="auto"/></w:pPr><w:r><w:rPr><w:sz w:val="{size}"/></w:rPr><w:t>{letter}</w:t></w:r></w:p>"#
        )
    };
    let paragraph = |line: i64, after: i64, letter: char| sized(25, line, after, letter);
    let blocks = match lines {
        FrameLines::AtLeast(minimum) => {
            paragraph(minimum, 0, 'a').replace(r#"w:lineRule="auto""#, r#"w:lineRule="atLeast""#)
        }
        FrameLines::Single => paragraph(240, 0, 'a'),
        FrameLines::SingleRoundsUp => sized(20, 240, 0, 'a'),
        FrameLines::SpacedAfter => paragraph(240, 120, 'a'),
        FrameLines::MultipleAbove => paragraph(276, 0, 'b') + &paragraph(240, 0, 'a'),
    };
    let body = format!("{blocks}{}", p("z"));
    let target = on_base_with(|p| p.with_variant(rule));
    let list = pass_with(&body, ("", None), None, Numbering::default(), target).list;
    find(&list, 'a').2
}

/// How many dots the last line moves under `FrameLastLine::RoomOnDots` against
/// `FrameLastLine::Spaced`, for each of the heights that `height` gives for 0 to 23 twips.
fn moves(height: fn(i64) -> FrameHeight, lines: FrameLines) -> Vec<i64> {
    (0..24)
        .map(|twips| {
            last_line(height(twips), lines, FrameLastLine::RoomOnDots)
                - last_line(height(twips), lines, FrameLastLine::Spaced)
        })
        .collect()
}

/// A height of 400 twips and `twips`, above the lines of the tests.
const fn exact_above(twips: i64) -> FrameHeight {
    FrameHeight::Exact(400 + twips)
}

/// At least 400 twips and `twips` tall, above the lines of the tests.
const fn at_least_above(twips: i64) -> FrameHeight {
    FrameHeight::AtLeast(400 + twips)
}

#[test]
fn moves_the_last_line_of_a_frame_with_a_height_by_the_room_below_it() {
    // Each twip of height moves the room below the line by a part of a dot: the line sits one
    // dot lower in some frames and keeps its place in the others.
    let single = moves(exact_above, FrameLines::Single);
    let lower = single.iter().filter(|&&dots| dots == 1).count();
    assert!((1..24).contains(&lower), "{single:?}");
    assert!(
        single.iter().all(|&dots| dots == 0 || dots == 1),
        "{single:?}"
    );
    // A line whose height rounds up sits from its rounded top too: one dot off its spacing's
    // place where its top's part of a dot and the room below it put it there.
    let rounds_up = moves(exact_above, FrameLines::SingleRoundsUp);
    let off_spacing = rounds_up.iter().filter(|&&dots| dots != 0).count();
    assert!((1..24).contains(&off_spacing), "{rounds_up:?}");
    assert!(
        rounds_up.iter().all(|&dots| dots.abs() <= 1),
        "{rounds_up:?}"
    );
    // A frame at least as tall as a height above its line has the same room below its line.
    for lines in [FrameLines::Single, FrameLines::SingleRoundsUp] {
        assert_eq!(
            moves(at_least_above, lines),
            moves(exact_above, lines),
            "{lines:?}"
        );
    }
}

#[test]
fn moves_the_last_line_of_at_least_spacing_at_most_its_single_line_as_a_single_line() {
    // A line of at-least spacing whose minimum lies at or below its single line is a single
    // line, and moves as one.
    let single = moves(exact_above, FrameLines::Single);
    for minimum in [0, 200, 250] {
        assert_eq!(
            moves(exact_above, FrameLines::AtLeast(minimum)),
            single,
            "{minimum}"
        );
    }
}

#[test]
fn keeps_the_last_line_of_other_frames_and_of_other_spacing_at_its_place() {
    // A line with space after, and a line below a line of other spacing, keep the place of
    // their spacing in a frame of a height.
    // So does a line of at-least spacing whose minimum lies above its single line.
    for lines in [
        FrameLines::SpacedAfter,
        FrameLines::MultipleAbove,
        FrameLines::AtLeast(300),
    ] {
        assert!(
            moves(exact_above, lines).iter().all(|&dots| dots == 0),
            "{lines:?}"
        );
    }
    // A frame as tall as its content, and a frame whose line is taller than its height, keep
    // their last line.
    let below: [fn(i64) -> FrameHeight; 3] = [
        |_| FrameHeight::Content,
        |twips| FrameHeight::AtLeast(100 + twips),
        |twips| FrameHeight::Exact(100 + twips),
    ];
    for height in below {
        assert!(
            moves(height, FrameLines::Single)
                .iter()
                .all(|&dots| dots == 0)
        );
    }
}

#[test]
fn moves_a_last_line_down_only_with_a_dot_of_room_below_it_on_the_dots() {
    // Frames from a fifth of a dot to five dots taller than their line, on the base target's
    // dots of 4.8 twips; frames 2003 to 2007 twips down the page put the line's top at five parts
    // of a dot.
    let moves_at = |y: i64, lines: FrameLines, line_twips: i64| -> Vec<i64> {
        (0..24)
            .map(|twips| {
                let height = FrameHeight::Exact(line_twips + 1 + twips);
                let line = |rule| last_line_at(y, height, lines, rule);
                line(FrameLastLine::RoomOnDots) - line(FrameLastLine::Spaced)
            })
            .collect()
    };
    // A frame two twips taller than its line of 250 twips, less than half a dot: the room below
    // the line moves it down on every top, but only on the tops where the frame's bottom on the
    // dots lies a dot below the line's bottom on the dots does it move.
    let tight: Vec<i64> = (2003..2008)
        .map(|y| moves_at(y, FrameLines::Single, 250)[1])
        .collect();
    assert!(tight.contains(&0) && tight.contains(&1), "{tight:?}");
    // A line whose height rounds up moves up where the room below it says so, whatever the room
    // on the dots.
    let rounds_up = moves_at(2003, FrameLines::SingleRoundsUp, 200);
    assert!(rounds_up.contains(&-1), "{rounds_up:?}");
    for y in 2003..2008 {
        for (lines, line_twips) in [(FrameLines::Single, 250), (FrameLines::SingleRoundsUp, 200)] {
            let moved = moves_at(y, lines, line_twips);
            assert!(moved.iter().all(|&dots| dots.abs() <= 1), "{y}: {moved:?}");
        }
    }
}
