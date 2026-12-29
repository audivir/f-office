use f_office_paint::{Glyph, GlyphRun, Join, Outline, Rgb};
use f_office_units::Length;

use super::BoldOutline;
use crate::text::Face;

#[test]
fn a_bold_outline_keeps_the_left_and_lower_edges_and_the_em_of_the_glyph() {
    let size = Length::from_units(51_000);
    let form = BoldOutline::of(size);
    // The glyph shrinks to 50/51, and its line of a 51st makes up for the rest.
    assert_eq!(form.size, Length::from_units(50_000));
    assert_eq!(form.line, Length::from_units(1_000));
    assert_eq!(form.size + form.line, size);
    // Half the line lies outside the glyph, so the shift puts its left and lower edges back.
    assert_eq!(form.shift * 2, form.line);
}

/// Two glyphs of 1 and 2 em steps with the outline `outline`, drawn at 51,000 units.
fn run(outline: Option<Outline>) -> GlyphRun {
    let glyph = |id, x| Glyph {
        id,
        x: Length::from_units(x),
        y: Length::from_units(90_000),
        text_start: id - 1,
        text_end: id,
    };
    GlyphRun {
        font: f_office_fonts::FontId::from_index(0),
        size: Length::from_units(51_000),
        color: Rgb::BLACK,
        text: "ab".to_owned(),
        glyphs: vec![glyph(1, 0), glyph(2, 51_000)],
        outline,
        filled: true,
        effect: false,
        turn: None,
    }
}

/// A line `width` units wide.
fn line(width: i64, color: Rgb, join: Join) -> Outline {
    Outline {
        width: Length::from_units(width),
        color,
        join,
    }
}

#[test]
fn a_bold_run_drawn_as_paths_keeps_its_text_at_its_places_without_ink() {
    let form = BoldOutline::of(Length::from_units(51_000));
    let face = Face::for_tests(Length::from_units(51_000));
    let bold = Some(line(1_000, Rgb::BLACK, Join::Miter));
    let drawn = form.runs(run(bold), &face);
    let seen: Vec<_> = (drawn.iter())
        .map(|run| {
            let first = run
                .glyphs
                .first()
                .map(|glyph| (glyph.x.units(), glyph.y.units()));
            (run.text.as_str(), run.filled, run.outline, first)
        })
        .collect();
    assert_eq!(
        seen,
        [
            ("ab", false, None, Some((0, 90_000))),
            ("", true, bold, Some((500, 89_500)))
        ]
    );
}

#[test]
fn a_bold_runs_own_line_lies_under_its_interior_and_half_inside_the_bold_outline() {
    let form = BoldOutline::of(Length::from_units(51_000));
    let red = Rgb { r: 255, g: 0, b: 0 };
    let mut face = Face::for_tests(Length::from_units(51_000));
    face.outline = Some(line(400, red, Join::Round));
    let drawn = form.runs(run(face.outline), &face);
    let lines: Vec<_> = drawn.iter().map(|run| run.outline).collect();
    // A line as wide as both together, and over it the interior up to the half of its own.
    let both = line(1_400, red, Join::Round);
    let interior = line(600, Rgb::BLACK, Join::Miter);
    assert_eq!(lines, [None, Some(both), Some(interior)]);
}

#[test]
fn the_text_carrier_marks_effect_only_for_filled_runs_with_a_text_outline() {
    let form = BoldOutline::of(Length::from_units(51_000));
    let red = Rgb { r: 255, g: 0, b: 0 };

    let plain_face = Face::for_tests(Length::from_units(51_000));
    let plain = form.runs(run(None), &plain_face);
    assert!(!plain[0].effect);

    let mut outlined_face = Face::for_tests(Length::from_units(51_000));
    outlined_face.outline = Some(line(400, red, Join::Round));
    let outlined_filled = form.runs(run(outlined_face.outline), &outlined_face);
    assert!(outlined_filled[0].effect);

    let mut unfilled_run = run(outlined_face.outline);
    unfilled_run.filled = false;
    let outlined_unfilled = form.runs(unfilled_run, &outlined_face);
    assert!(!outlined_unfilled[0].effect);
}
