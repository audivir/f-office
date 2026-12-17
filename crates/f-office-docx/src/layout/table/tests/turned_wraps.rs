//! The wrap of a floating rectangle turned by 270 degrees, whose frame before the turn reaches
//! into the column while its turned box lies in the left margin. Where the target wraps around
//! the turned box (`TurnedWrapBox::Turned`), neither an inline table nor a body line beside it
//! moves; where it wraps around the frame (`TurnedWrapBox::Frame`), both move right of the
//! frame.

use f_office_paint::DisplayList;

use crate::layout::testing::{AnchoredShape, NORMAL, SQUARE_WRAP, find, p, pass_with, table};
use crate::numbering::Numbering;
use crate::quirks::{InlineTableWraps, TurnedWrapBox};

/// One point in EMU.
const PT: i64 = 12_700;

/// A rectangle of 142 by 32 pt turned by 270 degrees with square wrap, its frame from 119 pt
/// left of the column to 23 pt into it and `down` points down the page.
fn turned(down: i64) -> String {
    AnchoredShape {
        across: ("column", -119 * PT),
        down: ("page", down * PT),
        size: (142 * PT, 32 * PT),
        wrap: SQUARE_WRAP,
        outline: None,
        text: None,
    }
    .drawing()
    .replacen("<wps:spPr>", r#"<wps:spPr><a:xfrm rot="16200000"/>"#, 1)
}

/// Three body lines "p", "q" and "r", the second anchoring `drawing`, a table of three cells
/// of 100 pt in one row of at least 1 inch holding "a", "b" and "c", and four body lines "w",
/// "x", "y" and "z".
fn body(drawing: &str) -> String {
    let row = r#"<w:trHeight w:val="1440" w:hRule="atLeast"/>"#;
    let cells = [p("a"), p("b"), p("c")];
    let refs: Vec<&str> = cells.iter().map(String::as_str).collect();
    let anchor = format!("<w:p><w:r>{drawing}</w:r><w:r><w:t>q</w:t></w:r></w:p>");
    let lines = |text: &str| {
        text.chars()
            .map(|ch| p(&ch.to_string()))
            .collect::<String>()
    };
    lines("p") + &anchor + &lines("r") + &table("", &[2000; 3], &[(row, &refs)]) + &lines("wxyz")
}

/// The layout of `body` in compatibility mode 15 where the wrap of a turned drawing keeps to
/// the box that `turned` says.
fn laid(body: &str, turned: TurnedWrapBox) -> DisplayList {
    let target = crate::layout::testing::on_base_with(|p| {
        p.with_variant(InlineTableWraps::InsideHeight)
            .with_variant(turned)
    });
    pass_with(body, (NORMAL, Some(15)), None, Numbering::default(), target).list
}

/// Where each of `chars` lies across, in units, with the turned rectangle that `drawing` gives
/// under each variant, less where it lies without the rectangle: first the turned box, then the
/// frame.
fn shifts(drawing: &str, chars: &str) -> Vec<(i64, i64)> {
    let alone = laid(&body(""), TurnedWrapBox::Turned);
    let box_list = laid(&body(drawing), TurnedWrapBox::Turned);
    let frame_list = laid(&body(drawing), TurnedWrapBox::Frame);
    chars
        .chars()
        .map(|ch| {
            let x = find(&alone, ch).1;
            (find(&box_list, ch).1 - x, find(&frame_list, ch).1 - x)
        })
        .collect()
}

#[test]
fn leaves_a_table_beside_a_turned_drawing_in_the_margin() {
    // The frame before the turn lies from 140 to 172 pt down, inside the table's row.
    for (ch, (turned, frame)) in "abc".chars().zip(shifts(&turned(140), "abc")) {
        assert_eq!(turned, 0, "{ch}");
        assert!(frame > 0, "{ch} {frame}");
    }
}

#[test]
fn leaves_body_lines_beside_a_turned_drawing_in_the_margin() {
    // The frame before the turn lies from 200 to 232 pt down, beside the lines "y" and "z"
    // after the table.
    let moved = shifts(&turned(200), "yz");
    assert_eq!(moved.iter().map(|m| m.0).collect::<Vec<_>>(), [0, 0]);
    assert!(moved.iter().all(|m| m.1 > 0), "{moved:?}");
}
