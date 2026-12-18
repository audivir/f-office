//! Horizontal runs (`w:eastAsianLayout` with `w:vert` on) that stand upright in a vertical line:
//! each run is one block, its glyphs side by side across the line, which takes along the line
//! the single line of its faces, in whole dots.

use f_office_units::Length;

use crate::grid::Device;
use crate::lines::{Piece, Placed};
use crate::text::{Faces, Glyph, HorizontalGlyph, HorizontalPart, LineSizing};

/// Where a glyph of a horizontal run that stands upright lies in its vertical line, from the
/// run's start along the line and from the run's left side across it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) struct HorizontalPlace {
    /// The run's width across the line: the sum of its glyphs' steps across.
    pub(in crate::layout) width: Length,
    /// The glyph's distance across from the run's left side: the steps across of the run's
    /// glyphs before it.
    pub(in crate::layout) from_left: Length,
    /// The distance along the line from the run's start to its baseline.
    pub(in crate::layout) baseline: Length,
    /// The distance along the line from the run's start to the place that the line gives the
    /// glyph: none for the run's first glyph, which takes the run's length as its advance, and
    /// that length for the others.
    pub(in crate::layout) along: Length,
}

/// Marks the glyphs of `pieces`, the text of one horizontal run, as the glyphs of that run: the
/// first starts it and the others continue it, each with no step across until the run stands
/// ([`stand`]). Their faces size no line: the run's width gives the line its room across.
pub(in crate::layout) fn mark(pieces: &mut [Piece]) {
    for (index, glyph) in glyphs_mut(pieces).enumerate() {
        let part = if index == 0 {
            HorizontalPart::Starts
        } else {
            HorizontalPart::Continues
        };
        glyph.horizontal = Some(HorizontalGlyph {
            part,
            across: Length::ZERO,
        });
        glyph.sizing = LineSizing::Nothing;
    }
}

/// Stands each horizontal run of `pieces` upright: each glyph keeps its advance, as the run's
/// text measures it, as its step across the line to the next glyph of the run; the run's first
/// glyph takes the run's length along the line ([`length_and_baseline`]) as its advance and the
/// others take none, with no spacing, kerning or space between East Asian and Latin text along
/// the line.
pub(in crate::layout) fn stand(faces: Faces<'_>, device: &Device, pieces: &mut [Piece]) {
    for run in pieces.chunk_by_mut(|a, b| match (a, b) {
        (Piece::Glyph(a), Piece::Glyph(b)) => HorizontalPart::continues(a, b),
        _ => false,
    }) {
        stand_run(faces, device, run);
    }
}

/// Stands the glyphs of `run`, all of one horizontal run or none, as [`stand`] says.
fn stand_run(faces: Faces<'_>, device: &Device, run: &mut [Piece]) {
    let (length, _) = length_and_baseline(faces, device, glyphs_of(run));
    let stood = glyphs_mut(run).filter(|glyph| glyph.horizontal.is_some());
    for (index, glyph) in stood.enumerate() {
        glyph.horizontal = glyph.horizontal.map(|horizontal| HorizontalGlyph {
            across: glyph.advance,
            ..horizontal
        });
        glyph.advance = if index == 0 { length } else { Length::ZERO };
        glyph.spacing = Length::ZERO;
        glyph.kerning = Length::ZERO;
        glyph.auto_space = Length::ZERO;
        glyph.trailing_auto_space = Length::ZERO;
    }
}

/// The length along the line of a horizontal run of the glyphs `glyphs` and the distance from
/// its start to its baseline: the single line of its faces (the largest ascent and descent of
/// its faces) to the nearest whole dot of `device`, and that length less the descent, rounded up
/// to a whole dot.
pub(in crate::layout) fn length_and_baseline<'g>(
    faces: Faces<'_>,
    device: &Device,
    glyphs: impl Iterator<Item = &'g Glyph>,
) -> (Length, Length) {
    let (ascent, descent) = glyphs
        .filter_map(|glyph| faces.get(glyph.face))
        .fold((Length::ZERO, Length::ZERO), |(ascent, descent), face| {
            (ascent.max(face.ascent()), descent.max(face.descent()))
        });
    let length = device.snap(ascent + descent);
    (length, device.floor(length - descent))
}

/// The place of the glyph at `index` of the pieces `placed` of a line, where it is of a
/// horizontal run that stands upright: the run's width and the glyph's distance from its left
/// side from its glyphs' steps across ([`HorizontalGlyph::across`]), and its length and baseline
/// along the line from its faces ([`length_and_baseline`]).
pub(in crate::layout) fn place_in(
    placed: &[Placed],
    index: usize,
    (faces, device): (Faces<'_>, &Device),
) -> Option<HorizontalPlace> {
    let part_at = |at: usize| match placed.get(at).map(|placed| &placed.piece) {
        Some(Piece::Glyph(glyph)) => glyph.horizontal_part().map(|part| (glyph, part)),
        _ => None,
    };
    let start = (0..=index)
        .rev()
        .take_while(|&at| part_at(at).is_some())
        .find(|&at| part_at(at).is_some_and(|(_, part)| part == HorizontalPart::Starts))?;
    let run: Vec<&Glyph> = (start..)
        .map_while(|at| {
            part_at(at)
                .filter(|&(_, part)| at == start || part == HorizontalPart::Continues)
                .map(|(glyph, _)| glyph)
        })
        .collect();
    let advances = |glyphs: &[&Glyph]| {
        glyphs.iter().fold(Length::ZERO, |sum, glyph| {
            sum + glyph
                .horizontal
                .map_or(Length::ZERO, |horizontal| horizontal.across)
        })
    };
    let before = run.get(..index.saturating_sub(start)).unwrap_or_default();
    let (length, baseline) = length_and_baseline(faces, device, run.iter().copied());
    Some(HorizontalPlace {
        width: advances(&run),
        from_left: advances(before),
        baseline,
        along: if index == start { Length::ZERO } else { length },
    })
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

    use super::{HorizontalPlace, length_and_baseline, mark, place_in, stand};
    use crate::grid::base_device;
    use crate::lines::{Piece, Placed, advance};
    use crate::text::{Face, FaceIndex, Faces, Glyph, HorizontalGlyph, HorizontalPart, LineSizing};

    fn pt(points: i64) -> Length {
        Length::from_units(points * Length::UNITS_PER_POINT)
    }

    fn glyph(ch: char, advance: i64) -> Piece {
        Piece::Glyph(Glyph {
            advance: pt(advance),
            ..Glyph::plain(FaceIndex::nth(0), ch)
        })
    }

    fn glyphs(pieces: &[Piece]) -> Vec<(Length, Option<HorizontalGlyph>, LineSizing)> {
        pieces
            .iter()
            .filter_map(|piece| match piece {
                Piece::Glyph(glyph) => Some((glyph.advance, glyph.horizontal, glyph.sizing)),
                _ => None,
            })
            .collect()
    }

    fn part(part: HorizontalPart, across: i64) -> HorizontalGlyph {
        HorizontalGlyph {
            part,
            across: pt(across),
        }
    }

    #[test]
    fn stands_a_horizontal_run_as_one_block_of_its_faces_single_line_in_whole_dots() {
        let device = base_device();
        let face = Face::for_tests(pt(11));
        let faces = [face];
        let mut pieces = vec![glyph('a', 11), glyph('1', 5), glyph('2', 6), glyph('b', 11)];
        if let Some(run) = pieces.get_mut(1..3) {
            mark(run);
        }
        stand(Faces::from_slice(&faces), &device, &mut pieces);
        let length = device.snap(face.ascent() + face.descent());
        assert_eq!(
            glyphs(&pieces),
            [
                (pt(11), None, LineSizing::ByFace),
                (
                    length,
                    Some(part(HorizontalPart::Starts, 5)),
                    LineSizing::Nothing
                ),
                (
                    Length::ZERO,
                    Some(part(HorizontalPart::Continues, 6)),
                    LineSizing::Nothing
                ),
                (pt(11), None, LineSizing::ByFace),
            ]
        );
    }

    #[test]
    fn places_a_glyph_of_a_horizontal_run_by_the_steps_across_of_the_runs_glyphs() {
        let device = base_device();
        let face = Face::for_tests(pt(11));
        let faces = [face];
        let mut pieces = vec![glyph('a', 11), glyph('1', 6), glyph('2', 8), glyph('b', 11)];
        if let Some(run) = pieces.get_mut(1..3) {
            mark(run);
        }
        stand(Faces::from_slice(&faces), &device, &mut pieces);
        let placed: Vec<Placed> = pieces
            .iter()
            .map(|&piece| Placed {
                piece,
                x: Length::ZERO,
                advance: advance(&piece),
                leader: None,
                tab: None,
            })
            .collect();
        let glyph = Glyph::plain(FaceIndex::nth(0), '1');
        let (length, baseline) =
            length_and_baseline(Faces::from_slice(&faces), &device, [&glyph].into_iter());
        let place = |index| place_in(&placed, index, (Faces::from_slice(&faces), &device));
        let run_place = |from_left, along| HorizontalPlace {
            width: pt(14),
            from_left,
            baseline,
            along,
        };
        assert_eq!(place(0), None);
        assert_eq!(place(1), Some(run_place(Length::ZERO, Length::ZERO)));
        assert_eq!(place(2), Some(run_place(pt(6), length)));
        assert_eq!(place(3), None);
    }

    #[test]
    fn puts_a_horizontal_runs_baseline_its_descent_in_whole_dots_before_its_end() {
        let device = base_device();
        let face = Face::for_tests(pt(11));
        let faces = [face];
        let glyph = Glyph::plain(FaceIndex::nth(0), '1');
        let (length, baseline) =
            length_and_baseline(Faces::from_slice(&faces), &device, [&glyph].into_iter());
        assert_eq!(device.snap(length), length);
        assert_eq!(device.snap(baseline), baseline);
        assert!(length - baseline >= face.descent());
        assert!(length - baseline < face.descent() + device.dots(1));
    }
}
