//! Phantoms of equations (`m:phant`): once a phantom's content is measured, the phantom takes
//! away the measures of its content that it does not keep. Without its width, what follows the
//! phantom starts where the phantom starts, over the content when it is shown. Without its
//! room above or below its baseline, the runs of its content give that room neither to their
//! line nor to the structures around the phantom, such as parentheses that grow around it.

use std::collections::HashMap;

use f_office_units::Length;

use super::structures::{close_italic_box, ending_glyph};
use crate::body::{PhantomMark, PhantomZeros};
use crate::grid::Device;
use crate::lines::{Piece, advance};
use crate::props::RunProps;
use crate::text::{RoomLimit, Shaper};

/// A phantom whose end is still to come: the index of the first piece of its content among a
/// paragraph's pieces.
pub(in crate::layout) struct OpenPhantom {
    start: usize,
}

/// Places a mark of a phantom in a paragraph's `pieces`, with the properties `props` of its
/// run, whose face's baseline is the phantom's. At its start, the glyph before it takes its
/// italic correction; at its end, the phantom takes away from its content the measures that
/// `PhantomZeros` names.
pub(in crate::layout) fn mark(
    (shaper, _): (&mut Shaper, Device),
    (open, pieces): (&mut Vec<OpenPhantom>, &mut Vec<Piece>),
    mark: PhantomMark,
    props: &RunProps,
) {
    match mark {
        PhantomMark::Start => {
            // The glyph before the phantom takes its italic correction, whatever the phantom
            // keeps of its width.
            close_italic_box(shaper, pieces);
            open.push(OpenPhantom {
                start: pieces.len(),
            });
        }
        PhantomMark::End(zeros) => {
            let Some(phantom) = open.pop() else {
                return;
            };
            let content = pieces.get_mut(phantom.start..).unwrap_or_default();
            close_italic_box(shaper, content);
            mark_phantom_edges(content);
            if zeros.ascent || zeros.descent {
                let baseline = shaper
                    .face(props, true)
                    .and_then(|face| shaper.faces().get(face))
                    .map_or(Length::ZERO, |face| face.rise);
                let content = pieces.get_mut(phantom.start..).unwrap_or_default();
                limit_room(shaper, content, zeros, baseline);
            }
            if zeros.width {
                let content = pieces.get(phantom.start..).unwrap_or_default();
                let width: Length = content.iter().map(advance).sum();
                if width != Length::ZERO {
                    pieces.push(Piece::Shift(-width));
                }
            }
        }
    }
}

/// Gives each glyph, bar and strut among the `content` of a phantom whose baseline stands
/// `baseline` above the line's a face whose room ends at that baseline on the sides that
/// `zeros` takes away.
fn limit_room(shaper: &mut Shaper, content: &mut [Piece], zeros: PhantomZeros, baseline: Length) {
    let mut faces = HashMap::new();
    for piece in content {
        let face = match piece {
            Piece::Glyph(glyph) => &mut glyph.face,
            Piece::Bar { face, .. }
            | Piece::Vinculum { face, .. }
            | Piece::Diagonal { face, .. }
            | Piece::Strut(face)
            | Piece::MathStrut(face) => face,
            _ => continue,
        };
        *face = *faces.entry(*face).or_insert_with(|| {
            let rise = shaper.faces().get(*face).map_or(Length::ZERO, |f| f.rise);
            let at = baseline - rise;
            let limit = RoomLimit {
                top: zeros.ascent.then_some(at),
                bottom: zeros.descent.then_some(at),
            };
            shaper.limited(*face, limit)
        });
    }
}

/// Marks every glyph inside a phantom's measured `content` (distinguishing real `m:phant`
/// glyphs from empty-slot placeholders), tagging its first glyph (entry) and last glyph (exit) so
/// the line stepper snaps on entry and clamps forward after italic correction on exit.
fn mark_phantom_edges(content: &mut [Piece]) {
    for piece in content.iter_mut() {
        if let Piece::Glyph(glyph) = piece {
            let next = glyph.math_marks.phantom_edge().with_inside();
            glyph.math_marks.set_phantom_edge(next);
        }
    }
    if let Some(first) = content.iter_mut().find_map(|piece| match piece {
        Piece::Glyph(glyph) if !glyph.part => Some(glyph),
        _ => None,
    }) {
        let next = first.math_marks.phantom_edge().with_enter();
        first.math_marks.set_phantom_edge(next);
    }
    if let Some(last) = ending_glyph(content)
        && let Some(Piece::Glyph(glyph)) = content.get_mut(last)
    {
        let next = glyph.math_marks.phantom_edge().with_exit();
        glyph.math_marks.set_phantom_edge(next);
    }
}
