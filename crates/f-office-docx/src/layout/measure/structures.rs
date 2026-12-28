//! The structures of equations whose parts the layout places once they are measured: the
//! radicals, accents, bar structures, phantoms, matrices and scripts that are still open in a
//! paragraph.

use super::accents::{self, OpenAccent};
use super::bars::{self, OpenBar};
use super::border_boxes::{self, OpenBorderBox};
use super::group_chrs::{self, OpenGroupChr};
use super::limits::{self, OpenLimit};
use super::matrices::{self, ColumnRoom, OpenMatrix};
use super::nary::{self, OpenNary};
use super::phantoms::{self, OpenPhantom};
use super::radicals::{self, OpenRadical};
use super::scripts::{self, OpenScripts};
use super::slashes::{self, OpenSlash};
use crate::body::{BarSide, Content};
use crate::grid::Device;
use crate::lines::Piece;
use crate::props::RunProps;
use crate::quirks::Quirks;
use crate::text::Shaper;
use f_office_units::Length;

/// The structures of each kind whose end is still to come in a paragraph, the innermost last,
/// and the index of the shift that ends the last bar or accent structure, with the side of its
/// bar (accents hand back their trailing shift like bottom bars so scripts kern on the base).
#[derive(Default)]
pub(in crate::layout) struct OpenStructures {
    radicals: Vec<OpenRadical>,
    accents: Vec<OpenAccent>,
    bars: Vec<OpenBar>,
    slashes: Vec<OpenSlash>,
    limits: Vec<OpenLimit>,
    naries: Vec<OpenNary>,
    group_chrs: Vec<OpenGroupChr>,
    border_boxes: Vec<OpenBorderBox>,
    phantoms: Vec<OpenPhantom>,
    matrices: Vec<OpenMatrix>,
    scripts: Vec<OpenScripts>,
    bar_end: Option<(usize, BarSide)>,
}

impl OpenStructures {
    /// Places `content`, a mark of a radical, an accent, a bar structure, a phantom, a matrix or
    /// scripts, in a paragraph's `pieces`, with the properties `props` of its run and the room `room`
    /// of its column, if it is known, on a target of the quirks `quirks`; nothing for other content.
    pub(in crate::layout) fn mark(
        &mut self,
        (shaper, device, quirks): (&mut Shaper, Device, &Quirks),
        pieces: &mut Vec<Piece>,
        content: &Content,
        (props, room): (&RunProps, Option<ColumnRoom>),
    ) {
        let at = (shaper, device);
        match content {
            Content::Radical(mark) => {
                let at = (at.0, at.1, quirks);
                radicals::mark(at, (&mut self.radicals, pieces), *mark, props);
            }
            Content::Accent(mark) => {
                if let Some(end) = accents::mark(at, (&mut self.accents, pieces), *mark, props) {
                    self.bar_end = Some(end);
                }
            }
            Content::MathBar(mark) => {
                let at = (at.0, at.1, quirks);
                if let Some(end) = bars::mark(at, (&mut self.bars, pieces), *mark, props) {
                    self.bar_end = Some(end);
                }
            }
            Content::MathSlash(mark) => {
                slashes::mark(at, (&mut self.slashes, pieces), *mark, props);
            }
            Content::MathLimit(mark) => {
                limits::mark(at, (&mut self.limits, pieces), *mark, props);
            }
            Content::MathNary(mark) => {
                nary::mark(at, (&mut self.naries, pieces), *mark, props);
            }
            Content::GroupChr(mark) => {
                group_chrs::mark(at, (&mut self.group_chrs, pieces), *mark, props);
            }
            Content::MathBox(mark) => {
                border_boxes::mark(at, (&mut self.border_boxes, pieces), *mark, props);
            }
            Content::MathPhantom(mark) => {
                phantoms::mark(at, (&mut self.phantoms, pieces), *mark, props);
            }
            Content::Matrix(mark) => {
                matrices::mark(at, (&mut self.matrices, pieces), *mark, (props, room));
            }
            Content::Scripts(mark) => {
                let ended = self.bar_end.filter(|&(end, _)| end + 1 == pieces.len());
                scripts::mark(at, (&mut self.scripts, pieces), (*mark, ended), props);
            }
            _ => {}
        }
    }
}

/// The index in `span` of the glyph that ends it for the italic correction after it: its last
/// piece but the later parts of a ligature, which draw nothing, when that piece is a glyph. A
/// span that ends in a structure, such as a fraction, a bar or a root, has none: the structure
/// ends past the italic correction of its own last glyph.
pub(super) fn ending_glyph(span: &[Piece]) -> Option<usize> {
    let at = span
        .iter()
        .rposition(|piece| !matches!(piece, Piece::Glyph(glyph) if glyph.part))?;
    matches!(span.get(at), Some(Piece::Glyph(_))).then_some(at)
}

/// The italic correction of the glyph that ends `span` ([`ending_glyph`]), or zero.
pub(super) fn last_italic_correction(shaper: &Shaper, span: &[Piece]) -> Length {
    match ending_glyph(span).and_then(|at| span.get(at)) {
        Some(Piece::Glyph(glyph))
            if glyph.math_marks.trailing_italic() != crate::text::TrailingItalic::Applied =>
        {
            shaper.trailing_italic_correction(glyph).unwrap_or_default()
        }
        _ => Length::ZERO,
    }
}

/// Gives the glyph that ends a paragraph's `pieces` ([`ending_glyph`]), when it is a glyph of an
/// equation, its italic correction, as [`close_italic_box`] does.
pub(super) fn close_equation_end(shaper: &Shaper, pieces: &mut [Piece]) {
    let math = ending_glyph(pieces)
        .and_then(|at| pieces.get(at))
        .is_some_and(|piece| {
            matches!(piece, Piece::Glyph(glyph) if shaper
                .faces()
                .get(glyph.face)
                .is_some_and(|face| face.math.is_equation()))
        });
    if math {
        close_italic_box(shaper, pieces);
    }
}

/// Applies the `MATH` italic correction of the glyph ending `pieces` (unless already applied)
/// when entering or leaving a math structure box.
pub(super) fn close_italic_box(shaper: &Shaper, pieces: &mut [Piece]) {
    if let Some(Piece::Glyph(glyph)) = ending_glyph(pieces).and_then(|at| pieces.get_mut(at))
        && glyph.math_marks.trailing_italic() != crate::text::TrailingItalic::Applied
    {
        let italic = shaper.trailing_italic_correction(glyph).unwrap_or_default();
        if italic != Length::ZERO {
            shaper.widen_glyph(glyph, italic);
            glyph.math_italic += italic;
            glyph.math_marks.set_trailing_applied();
        }
    }
}

#[cfg(test)]
mod tests {
    use f_office_units::Length;

    use super::ending_glyph;
    use crate::layout::testing::FakeScripts;
    use crate::lines::Piece;
    use crate::ns::{M, W};
    use crate::text::{FaceIndex, Glyph};

    #[test]
    fn a_span_ends_in_its_last_glyph_and_in_none_after_a_structure() {
        let part = || {
            let mut part = Glyph::plain(FaceIndex::nth(0), 'i');
            part.part = true;
            Piece::Glyph(part)
        };
        let letter = || Piece::Glyph(Glyph::plain(FaceIndex::nth(0), 'W'));
        let shift = Piece::Shift(Length::ZERO);
        assert_eq!(ending_glyph(&[letter(), letter()]), Some(1));
        assert_eq!(ending_glyph(&[letter(), part()]), Some(0));
        assert_eq!(ending_glyph(&[letter(), shift]), None);
        assert_eq!(ending_glyph(&[part()]), None);
        assert_eq!(ending_glyph(&[]), None);
    }

    #[test]
    fn structures_give_their_line_the_room_of_the_equations_size_once() {
        // the letters are smaller than the equation, whose size is that of the paragraph.
        const X: &str = r#"<m:r><w:rPr><w:sz w:val="8"/></w:rPr><m:t>x</m:t></m:r>"#;
        let struts = |math: &str| {
            let xml = format!(
                r#"<w:hdr xmlns:w="{W}" xmlns:m="{M}"><w:p><m:oMath>{math}</m:oMath></w:p></w:hdr>"#
            );
            super::super::tests::measured(&xml, &FakeScripts, Clone::clone, |layout, pieces| {
                pieces
                    .iter()
                    .filter_map(|piece| match piece {
                        Piece::MathStrut(face) => layout.shaper.faces().get(*face),
                        _ => None,
                    })
                    .map(|face| (face.size, face.rise))
                    .collect::<Vec<_>>()
            })
        };
        let equation = crate::props::RunProps::default().drawn_half_points();
        let room = vec![(Length::from_half_points(equation).unwrap(), Length::ZERO)];
        let bar = |base: &str| format!("<m:bar><m:e>{base}</m:e></m:bar>");
        let script = |base: &str| format!("<m:sSup><m:e>{base}</m:e><m:sup>{X}</m:sup></m:sSup>");
        let limit =
            |base: &str| format!("<m:limLow><m:e>{base}</m:e><m:lim>{X}</m:lim></m:limLow>");
        let nested = [
            bar(&bar(X)),
            script(&bar(X)),
            bar(&script(X)),
            limit(&script(X)),
        ];
        for math in [bar(X), script(X), limit(X)].iter().chain(&nested) {
            assert_eq!(struts(math), room, "{math}");
        }
        assert_eq!(struts(&(bar(X) + &bar(X))).len(), 2);
        // plain letters size their line alone, and a delimiter has its signs.
        assert_eq!(struts(X), []);
        assert_eq!(struts(&format!("<m:d><m:e>{}</m:e></m:d>", bar(X))), []);
    }
}
