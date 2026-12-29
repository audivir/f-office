//! The bar structures of equations (`m:bar`): once a bar structure's base is measured, its bar
//! runs over or under the base's width, a gap away from the base's ink, or from the boxes of its
//! glyphs in whole dots, and from the boxes of the bar structures in it.

use f_office_units::Length;

use super::gap_minimums;
use super::structures::{close_italic_box, last_italic_correction};
use crate::body::{BarMark, BarSide};
use crate::grid::Device;
use crate::layout::decisions;
use crate::lines::{Piece, VinculumOf, advance};
use crate::props::RunProps;
use crate::quirks::Quirks;
use crate::text::{BarLengths, Shaper};

/// A bar structure whose end is still to come: the side of its bar, its lengths, and the index
/// of its bar among a paragraph's pieces, before the base's pieces.
pub(in crate::layout) struct OpenBar {
    side: BarSide,
    lengths: Option<BarLengths>,
    bar: Option<usize>,
}

/// Places a mark of a bar structure in a paragraph's `pieces`, with the properties `props` of
/// its run, on a target of the quirks `quirks`. The bar takes its place before the base, and at
/// the structure's end it runs from there over the base's width and the italic correction of
/// its last glyph, where what comes after the structure starts: an overbar with its bottom `gap`
/// above the top of the base's ink, an underbar with its top `gap` below the bottom of the base's
/// ink, on a dot, `rule` thick, with the room `room` beyond it. The device draws it there, or
/// from the boxes of the base's glyphs in whole dots, as the target's `BarStructureDots` says
/// ([`decisions::bar_drawn`]). A bar structure in the base counts with the white
/// space of its box, above an overbar and below an underbar. A bar structure in a font without
/// the bars' constants of a `MATH` table draws no bar. At the structure's end, gives the index of
/// the shift that ends it and the side of its bar.
pub(in crate::layout) fn mark(
    (shaper, device, quirks): (&mut Shaper, Device, &Quirks),
    (open, pieces): (&mut Vec<OpenBar>, &mut Vec<Piece>),
    mark: BarMark,
    props: &RunProps,
) -> Option<(usize, BarSide)> {
    match mark {
        BarMark::Start(side) => {
            close_italic_box(shaper, pieces);
            let lengths = shaper.bar_lengths(props, side);
            let face = shaper.face(props, true);
            let bar = match (face, lengths) {
                (Some(face), Some(_)) => {
                    pieces.push(Piece::Vinculum {
                        face,
                        width: Length::ZERO,
                        top: Length::ZERO,
                        thickness: Length::ZERO,
                        drawn: (Length::ZERO, Length::ZERO),
                        beyond: (Length::ZERO, Length::ZERO),
                        clear: Length::ZERO,
                        exact_box: None,
                        of: VinculumOf::Bar,
                    });
                    Some(pieces.len() - 1)
                }
                _ => None,
            };
            open.push(OpenBar { side, lengths, bar });
            None
        }
        BarMark::End => {
            let bar = open.pop()?;
            end((&*shaper, device, quirks), pieces, &bar).map(|at| (at, bar.side))
        }
    }
}

/// Draws the bar of the bar structure `bar`, whose base's pieces run from its bar to the end of
/// `pieces`, and ends the structure at the bar's end, by a shift whose index it gives.
fn end(
    (shaper, device, quirks): (&Shaper, Device, &Quirks),
    pieces: &mut Vec<Piece>,
    bar: &OpenBar,
) -> Option<usize> {
    let (Some(lengths), Some(at)) = (bar.lengths, bar.bar) else {
        return None;
    };
    let base = pieces.get(at + 1..).unwrap_or(&[]);
    let correction = last_italic_correction(shaper, base);
    let width = base.iter().map(advance).sum::<Length>() + correction;
    let (low, high) = gap_minimums::with_bar_boxes(shaper, &device, base).unwrap_or_default();
    let (box_low, box_high) = gap_minimums::bar_base(shaper, &device, base).unwrap_or_default();
    let Some(Piece::Vinculum { face, .. }) = pieces.get(at).copied() else {
        return None;
    };
    let rise = shaper
        .faces()
        .get(face)
        .map_or(Length::ZERO, |f| device.shift_dots(f.rise));
    let (top, beyond) = match bar.side {
        BarSide::Top => (
            high - rise + lengths.gap + lengths.rule,
            (lengths.room, Length::ZERO),
        ),
        BarSide::Bottom => (low - rise - lengths.gap, (Length::ZERO, lengths.room)),
    };
    let snapped = device.snap(top);
    let top = snapped + device.ink_room_rest(top - snapped);
    let drawn = decisions::bar_drawn(
        quirks,
        &device,
        (bar.side, (top, lengths.rule)),
        ((box_low - rise, box_high - rise), lengths.drawn),
    );
    if let Some(piece) = pieces.get_mut(at) {
        *piece = Piece::Vinculum {
            face,
            width,
            top,
            thickness: lengths.rule,
            drawn,
            beyond,
            clear: lengths.clear,
            exact_box: None,
            of: VinculumOf::Bar,
        };
    }
    pieces.push(Piece::Shift(correction));
    Some(pieces.len() - 1)
}

#[cfg(test)]
mod tests {
    use f_office_units::Length;

    use crate::layout::testing::{FakeScripts, MATH_X, SHALLOW_SHORT, SHALLOW_TALL, on_base_with};
    use crate::lines::Piece;
    use crate::ns::{M, W};
    use crate::profile::Profile;
    use crate::quirks::{BarStructureDots, InkRoomShift};

    /// The bar of a bar structure: its top, its thickness, the room below it and the white space
    /// above it in the layout, and the top with which the device draws it.
    struct Bar {
        top: Length,
        thickness: Length,
        below: Length,
        above: Length,
        drawn_top: Length,
    }

    /// The bars of the equation `math`, alone in a paragraph, in the order of their pieces, and
    /// the lowest and the highest point of the ink of its x, with the fonts [`FakeScripts`].
    fn bars(math: &str) -> (Vec<Bar>, (Length, Length)) {
        bars_on(math, Clone::clone)
    }

    /// The bars of [`bars`] on the base target with some quirks of another variant (`change`).
    fn bars_on(
        math: &str,
        change: impl FnOnce(&Profile) -> Profile,
    ) -> (Vec<Bar>, (Length, Length)) {
        let xml = format!(
            r#"<w:hdr xmlns:w="{W}" xmlns:m="{M}"><w:p><m:oMath>{math}</m:oMath></w:p></w:hdr>"#
        );
        super::super::tests::measured(&xml, &FakeScripts, change, |layout, pieces| {
            let drawn = pieces
                .iter()
                .filter_map(|piece| match *piece {
                    Piece::Vinculum {
                        top,
                        thickness,
                        drawn: (drawn_top, _),
                        beyond: (_, below),
                        clear,
                        ..
                    } => Some(Bar {
                        top,
                        thickness,
                        below,
                        above: clear,
                        drawn_top,
                    }),
                    _ => None,
                })
                .collect();
            let ink = pieces
                .iter()
                .find_map(|piece| match piece {
                    Piece::Glyph(glyph) if glyph.ch == MATH_X => layout.shaper.ink(glyph),
                    _ => None,
                })
                .unwrap_or_default();
            (drawn, ink)
        })
    }

    /// A bar structure with its bar on `side` (`top` or `bot`) over or under `base`.
    fn bar(side: &str, base: &str) -> String {
        format!(r#"<m:bar><m:barPr><m:pos m:val="{side}"/></m:barPr><m:e>{base}</m:e></m:bar>"#)
    }

    const X: &str = "<m:r><m:t>x</m:t></m:r>";

    #[test]
    fn keeps_a_bar_its_gap_from_the_box_of_a_bar_structure_in_its_base() {
        let dot = Length::UNITS_PER_DOT;
        let (over, (low, high)) = bars(&bar("top", X));
        let (under, _) = bars(&bar("bot", X));
        let (Some(over), Some(under)) = (over.first(), under.first()) else {
            panic!("no bar");
        };
        // Over x, the step from the ink's top to the bar's top is the gap and the rule, and
        // under x the step from the bar's top to the ink's bottom is the gap.
        let (over_gap, under_gap) = (over.top - high, low - under.top);
        // An overbar over an overbar stands the gap above the top of the inner bar's box: its
        // top and the white space above it.
        let (nested, _) = bars(&bar("top", &bar("top", X)));
        let [outer, inner] = &nested[..] else {
            panic!("{} bars", nested.len());
        };
        assert!(inner.above.units() > 2 * dot);
        let error = outer.top - (inner.top + inner.above + over_gap);
        assert!(error.units().abs() <= dot, "{error:?}");
        // An underbar under an underbar stands the gap below the bottom of the inner bar's
        // box: its bottom and the room below it.
        let (nested, _) = bars(&bar("bot", &bar("bot", X)));
        let [outer, inner] = &nested[..] else {
            panic!("{} bars", nested.len());
        };
        assert!(inner.below.units() > 2 * dot);
        let error = outer.top - (inner.top - inner.thickness - inner.below - under_gap);
        assert!(error.units().abs() <= dot, "{error:?}");
        // The box of an underbar holds no white space above it, nor that of an overbar below
        // it, so an overbar over an underbar and an underbar under an overbar keep the places
        // that they take at x alone.
        let (mixed, _) = bars(&bar("top", &bar("bot", X)));
        assert_eq!(mixed.first().map(|b| b.top), Some(over.top));
        let (mixed, _) = bars(&bar("bot", &bar("top", X)));
        assert_eq!(mixed.first().map(|b| b.top), Some(under.top));
    }

    #[test]
    fn draws_a_bar_on_the_dots_from_the_boxes_of_the_glyphs_of_its_base() {
        let device = on_base_with(Clone::clone).0;
        // The top of the underbar under the glyph of `ch` at 10 pt in the layout and as the
        // device draws it, with the quirk `variant`, where the line takes
        // the ink as drawn.
        let tops = |ch: char, variant: BarStructureDots| {
            let base = format!(r#"<m:r><w:rPr><w:sz w:val="20"/></w:rPr><m:t>{ch}</m:t></m:r>"#);
            let (drawn, _) = bars_on(&bar("bot", &base), |p| {
                p.with_variant(variant).with_variant(InkRoomShift::Drawn)
            });
            drawn.first().map(|bar| (bar.top, bar.drawn_top))
        };
        let under = |ch, variant| tops(ch, variant).map(|(_, drawn)| drawn);
        // Both glyphs have ink to 30 units below their baseline, 1.25 dots of the base device at
        // 10 pt (41.67 dots). In whole dots at 42 dots to the em, the tall glyph's box has its top
        // 29 dots up (700 units, 29.4 dots) and is 31 dots high (730 units, 30.66 dots), so its
        // bottom is 2 dots down; the short glyph's box has its top 17 dots up (400 units, 16.8
        // dots) and is 18 dots high (430 units, 18.06 dots), so its bottom is 1 dot down. The gap
        // of 100 units at 10.08 pt, the size in whole dots up, is 4.2 dots, so 4: the bar under the
        // tall glyph has its top 6 dots down, one dot below the bar under the short glyph.
        let boxes = BarStructureDots::GlyphBoxes;
        assert_eq!(under(SHALLOW_TALL, boxes), Some(device.dots(-6)));
        assert_eq!(under(SHALLOW_SHORT, boxes), Some(device.dots(-5)));
        // From the exact ink, both bars stand the gap, 4.17 dots, below the same bottom: at 5.42
        // dots down, so 5.
        let exact = BarStructureDots::Exact;
        assert_eq!(under(SHALLOW_TALL, exact), Some(device.dots(-5)));
        assert_eq!(under(SHALLOW_SHORT, exact), Some(device.dots(-5)));
        // In the layout, which gives the line its room, each bar keeps that place.
        for ch in [SHALLOW_TALL, SHALLOW_SHORT] {
            for variant in [boxes, exact] {
                assert_eq!(tops(ch, variant).map(|(top, _)| top), Some(device.dots(-5)));
            }
        }
    }

    #[test]
    fn keeps_exact_bar_edge_for_line_room_under_ink_room_shift_exact() {
        let device = on_base_with(Clone::clone).0;
        let top_for = |dots: BarStructureDots, shift: InkRoomShift| {
            let base = format!(
                r#"<m:r><w:rPr><w:sz w:val="20"/></w:rPr><m:t>{SHALLOW_SHORT}</m:t></m:r>"#
            );
            let (drawn, _) = bars_on(&bar("bot", &base), |p| {
                p.with_variant(dots).with_variant(shift)
            });
            drawn.first().map(|bar| (bar.top, bar.drawn_top))
        };
        let snapped = top_for(BarStructureDots::Exact, InkRoomShift::Drawn);
        let exact = top_for(BarStructureDots::GlyphBoxes, InkRoomShift::Exact);
        // Under Drawn, the layout top rounds to whole dots (-5 dots).
        // Under Exact with GlyphBoxes, the layout top stays at the exact unsnapped
        // edge (-5.42 dots = -33,020 half-EMUs) while drawn_top stays on whole dots (-5 dots).
        assert_eq!(snapped, Some((device.dots(-5), device.dots(-5))));
        let (Some((exact_top, exact_drawn)), Some((snapped_top, _))) = (exact, snapped) else {
            panic!("missing bars");
        };
        assert_eq!(exact_drawn, device.dots(-5));
        assert_ne!(exact_top, snapped_top);
        assert!((exact_top - snapped_top).units().abs() < device.dots(1).units());
    }
}
