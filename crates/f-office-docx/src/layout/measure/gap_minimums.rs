//! The gap minimums of fractions: a part of a fraction whose ink comes closer to the bar than
//! the `MATH` table's gap minimum moves away from the bar, with all that it holds.

use std::collections::HashMap;
use std::ops::Range;

use f_office_units::Length;

use crate::body::GapMinimum;
use crate::grid::{Device, GapInk};
use crate::layout::decisions::BarExtent;
use crate::lines::{Piece, VinculumOf};
use crate::params;
use crate::text::{FaceIndex, GapRowRole, Shaper};

/// The top and the bottom edge of the bar of a fraction of this size, above the fraction's own
/// baseline, on dots of the device: its middle lies at the math axis and it is the fraction rule
/// thickness thick, at the size or at the size rounded up to whole dots, as the device places a
/// fraction's bar ([`Device::fraction_bar_edges`]).
pub(in crate::layout) fn bar_edges(device: &Device, size: Length) -> (Length, Length) {
    device.fraction_bar_edges(
        size,
        (params::MATH_AXIS_HEIGHT, params::MATH_AXIS_HEIGHT_DEVICE),
        params::MATH_FRACTION_RULE_THICKNESS,
    )
}

/// The top and the bottom edge of the bar of a fraction of this size, above the fraction's own
/// baseline, before the rounding to dots.
fn exact_bar_edges(size: Length) -> (Length, Length) {
    crate::grid::exact_fraction_bar_edges(
        size,
        params::MATH_AXIS_HEIGHT,
        params::MATH_FRACTION_RULE_THICKNESS,
    )
}

/// What lies between the parts of a fraction: its bar, by its index among a paragraph's pieces,
/// or a gap alone, with the face of the fraction.
#[derive(Clone, Copy)]
pub(in crate::layout) enum Between {
    Bar(usize),
    Gap(FaceIndex),
}

/// A fraction whose parts are measured: what lies between its parts, the gap minimum that they
/// keep from the bar or, without one, from each other, and the ranges of the pieces of its numerator
/// and of its denominator.
pub(in crate::layout) struct Stacked {
    pub(in crate::layout) between: Between,
    pub(in crate::layout) minimum: GapMinimum,
    pub(in crate::layout) numerator: Range<usize>,
    pub(in crate::layout) denominator: Range<usize>,
}

/// Moves each part of the fraction `stacked` that comes closer to the bar's edge than the
/// fraction's gap minimum away from the bar, until it keeps the gap, at the fraction's size.
/// The numerator keeps the gap with the bottom of its ink, and the denominator with the top of
/// its box: its ink with the white space that a radical or a bar over its base holds above its
/// own bar. The glyphs and the bars of the fractions inside the part move with it, by whole dots
/// as the device's gap minimum and ink give them ([`GapRule::part_move`]). The part's shift rest
/// takes the move that its exact place needs: from the exact edge of the bar to the ink or the
/// box of its glyphs at their exact shifts, with the gap minimum at the fraction's size.
pub(in crate::layout) fn keep(
    (shaper, device): (&mut Shaper, Device),
    pieces: &mut [Piece],
    stacked: &Stacked,
) {
    let bar = match stacked.between {
        Between::Bar(bar) => bar,
        Between::Gap(face) => {
            keep_apart((shaper, device), pieces, stacked, face);
            return;
        }
    };
    let Some(&Piece::Bar { face, .. }) = pieces.get(bar) else {
        return;
    };
    let Some(bar) = shaper.faces().get(face) else {
        return;
    };
    let (units, em) = match stacked.minimum {
        GapMinimum::Display => params::MATH_FRACTION_DISPLAY_GAP_MIN,
        GapMinimum::Line => params::MATH_FRACTION_GAP_MIN,
    };
    let (minimum, ink) = device.fraction_gap_minimum(bar.size, (units, em));
    let rule = GapRule {
        ink,
        minimum,
        exact_minimum: (bar.size * units).div_round(em),
        lift: bar.math.drawn_lift,
    };
    let (top, bottom) = bar_edges(&device, bar.size);
    let (exact_top, exact_bottom) = exact_bar_edges(bar.size);
    let base = device.shift_dots(bar.rise);
    let exact_base = bar.rise + bar.math.shift_rest;
    for (range, side, edges) in [
        (
            stacked.numerator.clone(),
            Side::Numerator,
            (base + top, exact_base + exact_top),
        ),
        (
            stacked.denominator.clone(),
            Side::Denominator,
            (base + bottom, exact_base + exact_bottom),
        ),
    ] {
        let part = pieces.get(range.clone()).unwrap_or(&[]);
        let Some(moves) = rule.part_move((shaper, &device), part, side, edges) else {
            continue;
        };
        if let Some(part) = pieces.get_mut(range) {
            move_part_exactly(shaper, part, moves);
        }
    }
}

/// Moves the parts of the fraction `stacked` without a bar, whose own face is `face`, away from
/// each other until the bottom of the ink of the upper one and the top of the box of the lower
/// one keep the gap minimum at the fraction's size: each by half of what the gap lacks.
fn keep_apart(
    (shaper, device): (&mut Shaper, Device),
    pieces: &mut [Piece],
    stacked: &Stacked,
    face: FaceIndex,
) {
    let Some(size) = shaper.faces().get(face).map(|face| face.size) else {
        return;
    };
    let (units, em) = match stacked.minimum {
        GapMinimum::Display => params::MATH_STACK_DISPLAY_GAP_MIN,
        GapMinimum::Line => params::MATH_STACK_GAP_MIN,
    };
    let part = |range: &Range<usize>, side: Side| {
        let part = pieces.get(range.clone()).unwrap_or(&[]);
        extent(shaper, Place::Exact, part, side.clear())
    };
    let upper = part(&stacked.numerator, Side::Numerator);
    let lower = part(&stacked.denominator, Side::Denominator);
    let (Some((bottom, _)), Some((_, top))) = (upper, lower) else {
        return;
    };
    let lacks = (size * units).div_round(em) - (bottom - top);
    if lacks <= Length::ZERO {
        return;
    }
    let half = lacks.div_round(2);
    for (range, side) in [
        (stacked.numerator.clone(), Side::Numerator),
        (stacked.denominator.clone(), Side::Denominator),
    ] {
        let by = side.away(half);
        if let Some(part) = pieces.get_mut(range) {
            move_part_exactly(shaper, part, (device.snap(by), by, Length::ZERO));
        }
    }
}

/// The gap rule of the parts of one fraction: the ink from which it measures the gap, the gap
/// minimum by which the device places the part's glyphs and that by which their exact places
/// move, and the bar's drawn lift.
struct GapRule {
    ink: GapInk,
    minimum: Length,
    exact_minimum: Length,
    lift: Length,
}

impl GapRule {
    /// The move of the part `part` on the `side` of the bar whose `edges` on that side are the
    /// drawn edge, from the fraction's whole-dot baseline without the bar's drawn lift, and the
    /// exact edge, each above the line's baseline: the whole dots by which its glyphs move, the
    /// move of their exact places, and the change of their drawn lifts; none when the part has no
    /// ink. The whole dots measure the gap from the ink of its glyphs at their whole-dot
    /// baselines, and the part's drawn lift changes as the target gives a gap rule's move
    /// ([`GapInk::DrawnBaselines`]), or from the ink at the exact places of its glyphs from the
    /// part's own drawn row to the bar's drawn edge, and the part's drawn lifts stay
    /// ([`GapInk::OnDrawnRow`]); each is the shortfall to the nearest dot.
    fn part_move(
        &self,
        (shaper, device): (&Shaper, &Device),
        part: &[Piece],
        side: Side,
        (edge, exact_edge): (Length, Length),
    ) -> Option<(Length, Length, Length)> {
        let exact_extent = extent(shaper, Place::Exact, part, side.clear())?;
        let exact = (self.exact_minimum - side.gap(exact_edge, exact_extent)).max(Length::ZERO);
        let (gap, reference) = match self.ink {
            GapInk::DrawnBaselines => {
                let drawn = extent(shaper, Place::Drawn(device), part, side.clear())?;
                (side.gap(edge, drawn), Some(self.lift))
            }
            GapInk::OnDrawnRow => {
                let row = row_of(shaper, device, part)?;
                let settings = shaper.settings();
                let measured = part
                    .iter()
                    .filter_map(|piece| {
                        let face = shaper.faces().get(face_of(piece)?)?;
                        if settings.gap_row_role(face.math.place) == GapRowRole::Drawn {
                            let lift = face.math.drawn_lift;
                            let (low, high) =
                                piece_extent(shaper, Place::Drawn(device), piece, side.clear())?;
                            Some((low + lift, high + lift))
                        } else {
                            let (low, high) =
                                piece_extent(shaper, Place::Exact, piece, side.clear())?;
                            Some((
                                row.drawn + (low - row.exact),
                                row.drawn + (high - row.exact),
                            ))
                        }
                    })
                    .reduce(widest)?;
                (side.gap(edge + self.lift, measured), None)
            }
        };
        let by = device.snap(side.away((self.minimum - gap).max(Length::ZERO)));
        let change = reference.map_or(Length::ZERO, |reference| {
            lift_change(shaper, part, by, reference)
        });
        Some((by, side.away(exact), change))
    }
}

/// A part of a fraction: the numerator over the bar or the denominator under it.
#[derive(Clone, Copy)]
enum Side {
    Numerator,
    Denominator,
}

impl Side {
    /// The white space of bars that the part's extent holds: none for the numerator, which keeps
    /// the gap with its ink, and the white space above every bar for the denominator, which keeps
    /// it with its box.
    const fn clear(self) -> Clear {
        match self {
            Self::Numerator => Clear::Never,
            Self::Denominator => Clear::Every,
        }
    }

    /// The gap from the bar's edge `edge` to the part whose lowest and highest point are
    /// `(low, high)`, each above the line's baseline.
    fn gap(self, edge: Length, (low, high): (Length, Length)) -> Length {
        match self {
            Self::Numerator => low - edge,
            Self::Denominator => edge - high,
        }
    }

    /// The move `by` away from the bar: up for the numerator, down for the denominator.
    fn away(self, by: Length) -> Length {
        match self {
            Self::Numerator => by,
            Self::Denominator => -by,
        }
    }
}

/// The own row of a part of a fraction: where the device draws it above the line's baseline,
/// with its drawn lift, and its exact place.
#[derive(Clone, Copy)]
struct Row {
    drawn: Length,
    exact: Length,
}

/// The own row of the part `pieces` ([`row_face`]).
fn row_of(shaper: &Shaper, device: &Device, pieces: &[Piece]) -> Option<Row> {
    let face = shaper.faces().get(row_face(shaper, pieces)?)?;
    Some(Row {
        drawn: device.shift_dots(face.rise) + face.math.drawn_lift,
        exact: face.rise + face.math.shift_rest,
    })
}

/// The face of a piece that draws something, to change: a glyph, a bar of a fraction or a
/// radical, or a strut.
fn face_mut(piece: &mut Piece) -> Option<&mut FaceIndex> {
    match piece {
        Piece::Glyph(glyph) => Some(&mut glyph.face),
        Piece::Bar { face, .. }
        | Piece::Vinculum { face, .. }
        | Piece::Diagonal { face, .. }
        | Piece::Strut(face)
        | Piece::MathStrut(face) => Some(face),
        _ => None,
    }
}

/// Where [`extent`] takes each piece: at its drawn baseline in whole dots of the device, each
/// glyph by its ink and each bar at its place in the layout; for a radical's box in whole dots,
/// each ordinary glyph at its exact place and each inner radical by its unrounded `exact_box`; or
/// as the device draws the bar of a bar structure over or under them, each glyph by its ink as
/// that bar takes it ([`Shaper::bar_ink`]) and each bar at its drawn place; or at its exact shift,
/// the drawn baseline with its shift rest.
#[derive(Clone, Copy)]
pub(super) enum Place<'a> {
    Drawn(&'a Device),
    DrawnDots(&'a Device),
    BarBase(&'a Device),
    Exact,
    ExactBox,
}

/// The lowest and the highest point of the ink of the glyphs and the drawn bars over or under
/// an expression among `pieces` above the line's baseline, each at its drawn baseline; none
/// when nothing among them has ink.
pub(super) fn ink(shaper: &Shaper, device: &Device, pieces: &[Piece]) -> Option<(Length, Length)> {
    extent(shaper, Place::Drawn(device), pieces, Clear::Never)
}

/// As [`ink`], with each glyph and bar at its exact shift: its drawn baseline with its shift
/// rest.
pub(super) fn exact_ink(shaper: &Shaper, pieces: &[Piece]) -> Option<(Length, Length)> {
    extent(shaper, Place::Exact, pieces, Clear::Never)
}

/// As [`exact_ink`], with the white space above a bar that the box of its structure holds, as a
/// radical's does.
pub(super) fn exact_box(shaper: &Shaper, pieces: &[Piece]) -> Option<(Length, Length)> {
    extent(shaper, Place::Exact, pieces, Clear::Every)
}

/// The lowest and the highest point of `pieces` above the line's baseline as the growth of a
/// delimiter around them and the place of a bar over or under them measure it: their ink
/// ([`ink`]), with the white space that the box of each bar structure among them holds above an
/// overbar and below an underbar, a radical's bar by its ink; none when nothing among them has
/// ink.
pub(super) fn with_bar_boxes(
    shaper: &Shaper,
    device: &Device,
    pieces: &[Piece],
) -> Option<(Length, Length)> {
    extent(shaper, Place::Drawn(device), pieces, Clear::BarBoxes)
}

/// The lowest and the highest point of the base `pieces` of a bar structure above the line's
/// baseline as the device draws its bar from them: as [`with_bar_boxes`], with each glyph's ink
/// as the bar takes it, in the whole dots of the glyph's box where the target's
/// `BarStructureDots` gives one ([`Shaper::bar_ink`]), and each bar at its drawn place; none
/// when nothing among them has ink.
pub(super) fn bar_base(
    shaper: &Shaper,
    device: &Device,
    pieces: &[Piece],
) -> Option<(Length, Length)> {
    extent(shaper, Place::BarBase(device), pieces, Clear::BarBoxes)
}

/// The lowest and the highest point of the box of `pieces` above the line's baseline: their ink
/// ([`ink`]), with the white space above a bar that the box of its structure holds, as a
/// radical's does; none when nothing among them has ink.
pub(super) fn boxed(
    shaper: &Shaper,
    device: &Device,
    pieces: &[Piece],
) -> Option<(Length, Length)> {
    extent(shaper, Place::Drawn(device), pieces, Clear::Every)
}

/// The lowest and the highest point of `pieces` above the line's baseline as a radical around
/// them measures its element, each piece taken at `place`: their ink ([`ink`]), with the white
/// space that the box of each radical among them holds above its bar, and the bar of each bar
/// structure by what `bars` says, at its place in the layout; none when nothing among them has
/// ink. [`Place::DrawnDots`] takes each ordinary glyph and bar at its exact place and each inner
/// radical by its unrounded `exact_box` (skipping its `DrawnOwn` sign glyph), as the device places
/// a radical's root sign in whole dots from its element's box.
pub(super) fn with_radical_boxes(
    shaper: &Shaper,
    place: Place<'_>,
    pieces: &[Piece],
    bars: BarExtent,
) -> Option<(Length, Length)> {
    let clear = match bars {
        BarExtent::Ink => Clear::RadicalBoxes,
        BarExtent::Box => Clear::RadicalAndBarBoxes,
    };
    extent(shaper, place, pieces, clear)
}

/// The box of `pieces` as [`boxed`] measures it, where only the bars whose runs lie in a part
/// of a fraction when `in_fraction` is set, and outside one when it is not, hold the white
/// space above them: the box of the pieces on the line of a structure that `in_fraction` says.
pub(super) fn boxed_on_line(
    shaper: &Shaper,
    device: &Device,
    pieces: &[Piece],
    in_fraction: bool,
) -> Option<(Length, Length)> {
    extent(
        shaper,
        Place::Drawn(device),
        pieces,
        Clear::InFraction(in_fraction),
    )
}

/// Which bars of an extent hold the white space that the box of their structure holds: none,
/// as the ink has it; the white space above every bar; the white space above those whose runs
/// lie in a part of a fraction or outside one, as the value says; the white space above and
/// below the bars of bar structures alone; the white space above the bars of radicals alone; or
/// the white space above the bars of radicals and above and below those of bar structures.
#[derive(Clone, Copy)]
enum Clear {
    Never,
    Every,
    InFraction(bool),
    BarBoxes,
    RadicalBoxes,
    RadicalAndBarBoxes,
}

impl Clear {
    /// The white space below and above a bar that the extent holds, of `below` and `above`,
    /// the white space that the box of its structure holds below and above it: the bar draws
    /// the line of `of`, and its run has the face `face`.
    fn held(
        self,
        shaper: &Shaper,
        (face, of): (FaceIndex, VinculumOf),
        (below, above): (Length, Length),
    ) -> (Length, Length) {
        let none = Length::ZERO;
        match self {
            Self::Every => (none, above),
            Self::InFraction(inside) => {
                let on_side = shaper
                    .faces()
                    .get(face)
                    .is_some_and(|f| f.math.in_fraction == inside);
                (none, if on_side { above } else { none })
            }
            Self::BarBoxes | Self::RadicalAndBarBoxes if of == VinculumOf::Bar => (below, above),
            Self::RadicalBoxes | Self::RadicalAndBarBoxes if of == VinculumOf::Radical => {
                (none, above)
            }
            Self::Never | Self::BarBoxes | Self::RadicalBoxes | Self::RadicalAndBarBoxes => {
                (none, none)
            }
        }
    }
}

/// The ink of `pieces`, with the white space of the boxes of the bars that `clear` names, each
/// piece at its `place`.
fn extent(
    shaper: &Shaper,
    place: Place,
    pieces: &[Piece],
    clear: Clear,
) -> Option<(Length, Length)> {
    pieces
        .iter()
        .filter_map(|piece| piece_extent(shaper, place, piece, clear))
        .reduce(widest)
}

/// The lower and the higher of two extents' lowest and highest points.
fn widest((low, high): (Length, Length), (l, h): (Length, Length)) -> (Length, Length) {
    (low.min(l), high.max(h))
}

/// The ink of `glyph` at `place`; none when skipped or without ink.
fn glyph_extent(
    shaper: &Shaper,
    place: Place,
    glyph: &crate::text::Glyph,
) -> Option<(FaceIndex, (Length, Length))> {
    let bounds = match place {
        Place::BarBase(_) => shaper.bar_ink(glyph)?,
        Place::DrawnDots(_) => {
            if is_drawn_own(shaper, glyph.face) {
                return None;
            }
            shaper.ink_dots(glyph)?
        }
        Place::ExactBox => {
            if is_drawn_own(shaper, glyph.face) {
                return None;
            }
            shaper.ink(glyph)?
        }
        Place::Drawn(_) | Place::Exact => shaper.ink(glyph)?,
    };
    Some((glyph.face, bounds))
}

fn is_drawn_own(shaper: &Shaper, face: FaceIndex) -> bool {
    shaper
        .faces()
        .get(face)
        .is_some_and(|f| f.math.place == crate::text::MathPlace::DrawnOwn)
}

/// The base rise of `face` at `place`, using `shift_rest` when an inner radical passes its
/// unrounded `exact_box`.
fn extent_base(face: &crate::text::Face, place: Place, use_exact_base: bool) -> Length {
    if use_exact_base {
        return face.rise + face.math.shift_rest;
    }
    match place {
        Place::Drawn(device) | Place::DrawnDots(device) => device.shift_dots(face.rise),
        Place::BarBase(device) => device.face_rise(face),
        Place::Exact | Place::ExactBox => face.rise + face.math.shift_rest,
    }
}

/// The ink of `piece`, with the white space of the box of its bar that `clear` names, at its
/// `place`; none for a piece that draws no ink.
fn piece_extent(
    shaper: &Shaper,
    place: Place,
    piece: &Piece,
    clear: Clear,
) -> Option<(Length, Length)> {
    let mut use_exact_base = false;
    let (face, (low, high)) = match piece {
        Piece::Glyph(glyph) => glyph_extent(shaper, place, glyph)?,
        Piece::Vinculum {
            face,
            top,
            thickness,
            drawn,
            beyond: (_, below),
            clear: above,
            exact_box,
            of,
            ..
        } if *thickness > Length::ZERO => {
            let (below, above) = clear.held(shaper, (*face, *of), (*below, *above));
            let (low, high) = match place {
                Place::BarBase(_) => (drawn.0 - drawn.1 - below, drawn.0 + above),
                Place::DrawnDots(_) | Place::ExactBox => {
                    if let Some((bot, top)) = *exact_box {
                        use_exact_base = true;
                        (bot - below, top + above)
                    } else {
                        (*top - *thickness - below, *top + above)
                    }
                }
                Place::Drawn(_) | Place::Exact => (*top - *thickness - below, *top + above),
            };
            (*face, (low, high))
        }
        _ => return None,
    };
    let face = shaper.faces().get(face)?;
    let (low, high) = face.math.room_limit.of((low, high))?;
    let base = extent_base(face, place, use_exact_base);
    Some((base + low, base + high))
}

/// Raises `pieces` by `by`, or lowers them when it is negative, to the nearest dot: each glyph,
/// bar of a fraction or a radical and strut among them takes its face moved by as much.
pub(super) fn move_part((shaper, device): (&mut Shaper, Device), pieces: &mut [Piece], by: Length) {
    move_faces((shaper, device), pieces, by, Shaper::moved);
}

/// Raises `pieces` by `by`, or lowers them when it is negative, as [`move_part`] does, and moves
/// the room that their line needs with them ([`Shaper::lifted`]).
pub(super) fn lift_part((shaper, device): (&mut Shaper, Device), pieces: &mut [Piece], by: Length) {
    move_faces((shaper, device), pieces, by, Shaper::lifted);
}

/// As [`lift_part`], with `leading` as the room above the lifted ink.
pub(super) fn lift_part_with_leading(
    (shaper, device): (&mut Shaper, Device),
    pieces: &mut [Piece],
    by: Length,
    leading: Length,
) {
    move_faces((shaper, device), pieces, by, |shaper, face, by| {
        shaper.lifted_with_leading(face, by, leading)
    });
}

/// As [`lift_part_with_leading`], for a row of a matrix ([`Shaper::lifted_in_row`]).
pub(super) fn lift_row(
    (shaper, device): (&mut Shaper, Device),
    row: &mut [Piece],
    by: Length,
    leading: Length,
) {
    move_faces((shaper, device), row, by, |shaper, face, by| {
        shaper.lifted_in_row(face, by, leading)
    });
}

/// As [`lift_part_with_leading`], moving glyphs by `by` (rounded to a dot) while keeping
/// `exact - by` in their shift rest under `InkRoomShift::Exact`.
pub(super) fn lift_part_with_leading_exact(
    (shaper, device): (&mut Shaper, Device),
    pieces: &mut [Piece],
    (by, exact): (Length, Length),
    leading: Length,
) {
    let by = device.snap(by);
    let rest = device.ink_room_rest(exact - by);
    if by == Length::ZERO && rest == Length::ZERO {
        return;
    }
    let mut faces = HashMap::new();
    for face in pieces.iter_mut().filter_map(face_mut) {
        *face = *faces.entry(*face).or_insert_with(|| {
            let lifted = shaper.lifted_with_leading(*face, by, leading);
            if rest == Length::ZERO {
                lifted
            } else {
                shaper.moved_by_gap(lifted, (Length::ZERO, rest), Length::ZERO)
            }
        });
    }
}

/// Raises `pieces` by `by` whole dots, or lowers them when it is negative, where their exact
/// places move by `exact`: each glyph, bar of a fraction or a radical and strut among them takes
/// its face moved by the dots, its shift rest grown by `exact` less them and its drawn lift
/// changed by `change` ([`Shaper::moved_by_gap`]).
pub(super) fn move_part_exactly(
    shaper: &mut Shaper,
    pieces: &mut [Piece],
    (by, exact, change): (Length, Length, Length),
) {
    let rest = exact - by;
    if by == Length::ZERO && rest == Length::ZERO && change == Length::ZERO {
        return;
    }
    let mut faces = HashMap::new();
    for face in pieces.iter_mut().filter_map(face_mut) {
        *face = *faces
            .entry(*face)
            .or_insert_with(|| shaper.moved_by_gap(*face, (by, rest), change));
    }
}

/// The face of a piece among `pieces` that draws something: a glyph, a bar of a fraction or a
/// radical, or a strut.
fn face_of(piece: &Piece) -> Option<FaceIndex> {
    match piece {
        Piece::Glyph(glyph) => Some(glyph.face),
        Piece::Bar { face, .. }
        | Piece::Vinculum { face, .. }
        | Piece::Diagonal { face, .. }
        | Piece::Strut(face)
        | Piece::MathStrut(face) => Some(*face),
        _ => None,
    }
}

/// How much the drawn lift of each run of the part `pieces` changes when a gap rule moves it by
/// `by` (whole dots) away from its base or its bar, whose drawn lift is `reference`, taken at
/// the part's own row ([`row_face`]).
fn lift_change(shaper: &Shaper, pieces: &[Piece], by: Length, reference: Length) -> Length {
    row_face(shaper, pieces).map_or(Length::ZERO, |main| {
        shaper.gap_lift_change(main, by, reference)
    })
}

/// The face of the own row of the part `pieces`: its first face of the lowest script level,
/// below the scripts and the parts of fractions that the part holds, of those that can give the
/// row where one can ([`crate::text::ShaperSettings::gap_row_role`]).
fn row_face(shaper: &Shaper, pieces: &[Piece]) -> Option<FaceIndex> {
    let settings = shaper.settings();
    let rank = |face: FaceIndex| {
        shaper.faces().get(face).map_or((0, false), |found| {
            let level = match found.math.script_level {
                None => 0,
                Some(f_office_fonts::ScriptLevel::Script) => 1,
                Some(f_office_fonts::ScriptLevel::ScriptOfScript) => 2,
            };
            (
                level,
                settings.gap_row_role(found.math.place) != GapRowRole::Row,
            )
        })
    };
    pieces
        .iter()
        .filter_map(face_of)
        .min_by_key(|face| rank(*face))
}

/// Raises the script `pieces` by `by`, or lowers it when it is negative, to the nearest dot, as
/// a gap rule of scripts moves it away from a base whose drawn lift is `reference`, where the
/// rule moves its exact place by `exact`: each glyph, bar of a fraction or a radical and strut
/// among them takes its face moved by the dots, with the shift rest that the device gives a
/// moved script ([`Device::script_move_rest`]) and the drawn lift that the move leaves it
/// ([`Shaper::moved_by_gap`]).
pub(super) fn move_script(
    (shaper, device): (&mut Shaper, Device),
    pieces: &mut [Piece],
    (by, exact): (Length, Length),
    reference: Length,
) {
    let by = device.snap(by);
    if by == Length::ZERO && exact == Length::ZERO {
        return;
    }
    let change = lift_change(shaper, pieces, by, reference);
    let mut faces = HashMap::new();
    for face in pieces.iter_mut().filter_map(face_mut) {
        *face = *faces.entry(*face).or_insert_with(|| {
            let rest = shaper
                .faces()
                .get(*face)
                .map_or(Length::ZERO, |moved| moved.math.shift_rest);
            let kept = device.script_move_rest(rest, (by, exact));
            shaper.moved_by_gap(*face, (by, kept - rest), change)
        });
    }
}

/// Gives each glyph, bar of a fraction or a radical and strut among `pieces` its face that
/// `mover` moves by `by`, to the nearest dot.
fn move_faces<'a>(
    (shaper, device): (&mut Shaper<'a>, Device),
    pieces: &mut [Piece],
    by: Length,
    mut mover: impl FnMut(&mut Shaper<'a>, FaceIndex, Length) -> FaceIndex,
) {
    let by = device.snap(by);
    if by == Length::ZERO {
        return;
    }
    let mut faces = HashMap::new();
    for face in pieces.iter_mut().filter_map(face_mut) {
        *face = *faces
            .entry(*face)
            .or_insert_with(|| mover(shaper, *face, by));
    }
}
