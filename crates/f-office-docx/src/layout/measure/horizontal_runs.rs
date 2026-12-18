//! Horizontal runs (`w:eastAsianLayout` with `w:vert` on) that stand upright in a vertical line:
//! each run is one block, its glyphs side by side across the line, which takes along the line
//! the single line of its face, as a line of horizontal text in that face.

use f_office_units::Length;

use crate::grid::Device;
use crate::lines::Piece;
use crate::text::{Faces, Glyph, HorizontalPlace, LineSizing};

/// Marks the glyphs of `pieces`, the text of one horizontal run whose first piece is the piece
/// `run` of its paragraph, as glyphs of that run. Their face sizes no line: the run's width gives
/// the line its room across.
pub(super) fn mark(pieces: &mut [Piece], run: u32) {
    for glyph in glyphs_mut(pieces) {
        glyph.horizontal = Some(HorizontalPlace {
            run,
            width: Length::ZERO,
            from_left: Length::ZERO,
            baseline: Length::ZERO,
            along: Length::ZERO,
        });
        glyph.sizing = LineSizing::Nothing;
    }
}

/// Stands each horizontal run of `pieces` upright: each glyph keeps its advance as its distance
/// from the next across the line, and the run takes along the line the single line of its faces
/// (the largest ascent and descent of its faces), to the nearest whole dot of `device`, with its
/// baseline its descent before its end, the descent rounded up to a whole dot. The run's first
/// glyph takes that length as its advance and the others take none, with no spacing, kerning or
/// space between East Asian and Latin text in them.
pub(super) fn stand(faces: Faces<'_>, device: &Device, pieces: &mut [Piece]) {
    for run in pieces.chunk_by_mut(|a, b| match (a, b) {
        (Piece::Glyph(a), Piece::Glyph(b)) => HorizontalPlace::same_run(a, b),
        _ => false,
    }) {
        stand_run(faces, device, run);
    }
}

/// Stands the glyphs of `run`, all of one horizontal run or none, as [`stand`] says.
fn stand_run(faces: Faces<'_>, device: &Device, run: &mut [Piece]) {
    let width = glyphs_of(run).fold(Length::ZERO, |width, glyph| width + glyph.advance);
    let (ascent, descent) = glyphs_of(run)
        .filter_map(|glyph| faces.get(glyph.face))
        .fold((Length::ZERO, Length::ZERO), |(ascent, descent), face| {
            (ascent.max(face.ascent()), descent.max(face.descent()))
        });
    let length = device.snap(ascent + descent);
    let baseline = device.floor(length - descent);
    let mut from_left = Length::ZERO;
    let stood = glyphs_mut(run).filter(|glyph| glyph.horizontal.is_some());
    for (index, glyph) in stood.enumerate() {
        let along = if index == 0 { Length::ZERO } else { length };
        glyph.horizontal = glyph.horizontal.map(|place| HorizontalPlace {
            width,
            from_left,
            baseline,
            along,
            ..place
        });
        from_left += glyph.advance;
        glyph.advance = if index == 0 { length } else { Length::ZERO };
        glyph.spacing = Length::ZERO;
        glyph.kerning = Length::ZERO;
        glyph.auto_space = Length::ZERO;
        glyph.trailing_auto_space = Length::ZERO;
    }
}

/// The glyphs of `pieces` that are of a horizontal run.
fn glyphs_of(pieces: &[Piece]) -> impl Iterator<Item = &Glyph> {
    pieces.iter().filter_map(|piece| match piece {
        Piece::Glyph(glyph) if glyph.horizontal.is_some() => Some(glyph),
        _ => None,
    })
}

/// The glyphs of `pieces`.
fn glyphs_mut(pieces: &mut [Piece]) -> impl Iterator<Item = &mut Glyph> {
    pieces.iter_mut().filter_map(|piece| match piece {
        Piece::Glyph(glyph) => Some(glyph),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use f_office_units::Length;

    use super::{mark, stand};
    use crate::grid::base_device;
    use crate::lines::Piece;
    use crate::text::{Face, FaceIndex, Faces, Glyph, HorizontalPlace, LineSizing};

    fn pt(points: i64) -> Length {
        Length::from_units(points * Length::UNITS_PER_POINT)
    }

    fn glyph(ch: char, advance: i64) -> Piece {
        Piece::Glyph(Glyph {
            advance: pt(advance),
            ..Glyph::plain(FaceIndex::nth(0), ch)
        })
    }

    fn glyphs(pieces: &[Piece]) -> Vec<(Length, Option<HorizontalPlace>, LineSizing)> {
        pieces
            .iter()
            .filter_map(|piece| match piece {
                Piece::Glyph(glyph) => Some((glyph.advance, glyph.horizontal, glyph.sizing)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn stands_a_horizontal_run_as_one_block_of_its_faces_single_line_in_whole_dots() {
        let device = base_device();
        let face = Face::for_tests(pt(11));
        let faces = [face];
        let mut pieces = vec![glyph('a', 11), glyph('1', 5), glyph('2', 6), glyph('b', 11)];
        if let Some(run) = pieces.get_mut(1..3) {
            mark(run, 1);
        }
        stand(Faces::from_slice(&faces), &device, &mut pieces);
        let length = device.snap(face.ascent() + face.descent());
        let baseline = device.floor(length - face.descent());
        let place = |from_left: i64, along: Length| {
            Some(HorizontalPlace {
                run: 1,
                width: pt(11),
                from_left: pt(from_left),
                baseline,
                along,
            })
        };
        assert_eq!(
            glyphs(&pieces),
            [
                (pt(11), None, LineSizing::ByFace),
                (length, place(0, Length::ZERO), LineSizing::Nothing),
                (Length::ZERO, place(5, length), LineSizing::Nothing),
                (pt(11), None, LineSizing::ByFace),
            ]
        );
        assert_eq!(device.snap(length), length);
        assert_eq!(device.snap(baseline), baseline);
        assert!(length - baseline >= face.descent());
    }
}
