//! The scripts after a base of an equation (`m:sSub`, `m:sSup` and `m:sSubSup`): once a script
//! is measured, it starts where the corners of the base's last glyph and of its own first glyph
//! put it, the two scripts of one base move apart when their inks come near each other, and the
//! scripts leave a space after them. The limits of an n-ary operator inside a line stand beside
//! it as scripts do, moved by the operator's ink or apart.

use std::ops::Range;

use f_office_units::Length;

use super::gap_minimums;
use super::structures::{close_italic_box, ending_glyph};
use crate::body::{BarSide, BaseBox, PreBaseBoxes, ScriptMark, ScriptSide};
use crate::grid::Device;
use crate::lines::{Piece, ScriptPart};
use crate::params;
use crate::props::RunProps;
use crate::text::{Glyph, Shaper};

/// The scripts of a base whose end is still to come: the index of the base's last glyph among a
/// paragraph's pieces, if the base ends in a glyph; the italic correction that the base holds as
/// its own when it ends in an overbar; whether the scripts are the parts of a
/// stack; whether a glyph of the same equation follows them; and the side of the script being
/// measured, with the index of its first piece; the pieces of the subscript of a stack once
/// it is measured; the index of the first piece of a base that may be a box, with its kind, and
/// the pieces of the base once it ends as a box; and, for the limits of an n-ary operator,
/// whether they take the drops from the operator's ink.
pub(in crate::layout) struct OpenScripts {
    base: Option<usize>,
    held: Length,
    stacked: bool,
    aligned: bool,
    script: Option<(ScriptSide, usize)>,
    subscript: Option<Range<usize>>,
    superscript: Option<Range<usize>>,
    box_start: Option<(usize, BaseBox)>,
    base_box: Option<Range<usize>>,
    pre_base: Option<(usize, PreBaseBoxes)>,
    limits: Option<Drops>,
}

impl OpenScripts {
    /// The scripts of a base that ends in `base`, before the first of them.
    fn new(base: Option<usize>, stacked: bool) -> Self {
        Self {
            base,
            held: Length::ZERO,
            stacked,
            aligned: false,
            script: None,
            subscript: None,
            superscript: None,
            box_start: None,
            base_box: None,
            pre_base: None,
            limits: None,
        }
    }
}

/// Whether the limits of an n-ary operator inside a line take the drops from the operator's
/// ink, as an integral's do, or move apart as the two scripts of a base do.
#[derive(Clone, Copy)]
enum Drops {
    Ink,
    Apart,
}

/// Places a mark of the scripts of a base in a paragraph's `pieces`, with the properties
/// `props` of its run, at the size of the base. At a script's end, its last glyph takes its
/// italic correction when a glyph of the same equation follows the scripts, and the space
/// between the end of the base's last glyph and the script's start ([`Shaper::script_lead`]) goes into the
/// advance of that glyph, or, in a stack, into a shift at the start of the script's part, as
/// each part of the stack starts at its own place. At the end of the scripts, the math font's
/// space after scripts ([`Shaper::space_after_script`]) goes into the advance of the last glyph,
/// or into the shift that ends a stack. At the end of the superscript of a stack, the two
/// scripts move apart ([`keep_apart`]). Each script of a base that is a box keeps the math
/// font's drops from it ([`keep_from_box`]). A base that ends in a bar structure, at the shift
/// `ended` with the side of its bar, readies its scripts by that bar ([`on_bar`]).
/// The limits of an n-ary operator take neither the
/// corners nor the space after them: at its end, each limit of an integral moves away from
/// the operator's ink ([`keep_from_ink`]), and the two limits of another operator move apart.
pub(in crate::layout) fn mark(
    (shaper, device): (&mut Shaper, Device),
    (open, pieces): (&mut Vec<OpenScripts>, &mut Vec<Piece>),
    (mark, ended): (ScriptMark, Option<(usize, BarSide)>),
    props: &RunProps,
) {
    match mark {
        ScriptMark::BoxStart(kind) => {
            close_italic_box(shaper, pieces);
            let mut scripts = OpenScripts::new(None, false);
            scripts.box_start = Some((pieces.len(), kind));
            open.push(scripts);
        }
        ScriptMark::Base {
            stacked,
            followed: _,
            boxed,
            aligned,
        } => {
            end_base(shaper, (open, pieces), (stacked, boxed, aligned), props);
            if let (Some(scripts), Some(ended)) = (open.last_mut(), ended) {
                on_bar(shaper, (pieces, scripts), ended, props);
            }
        }
        ScriptMark::Operator { stacked, drops } => {
            let mut scripts = OpenScripts::new(ending_glyph(pieces), stacked);
            scripts.limits = Some(if drops { Drops::Ink } else { Drops::Apart });
            open.push(scripts);
        }
        ScriptMark::Start(side) => {
            if let Some(scripts) = open.last_mut() {
                if scripts.limits.is_none() {
                    let marker = match (scripts.stacked, side) {
                        (true, ScriptSide::Sub) => ScriptPart::Save,
                        (true, ScriptSide::Sup) => ScriptPart::Restore(Length::ZERO),
                        (false, _) => ScriptPart::Lead(Length::ZERO),
                    };
                    pieces.push(Piece::ScriptPart(marker));
                    scripts.script = Some((side, pieces.len()));
                    pieces.push(Piece::Shift(Length::ZERO));
                } else {
                    scripts.script = Some((side, pieces.len()));
                }
            }
        }
        ScriptMark::End => {
            if let Some(scripts) = open.last_mut() {
                end((shaper, device), pieces, scripts, props);
            }
        }
        ScriptMark::After => after(shaper, (open, pieces), props),
        ScriptMark::PreStart => {
            close_italic_box(shaper, pieces);
            start_pre(shaper, (open, pieces), props);
        }
        ScriptMark::PreBase(boxes) => mark_pre_base((open, pieces.len()), boxes),
        ScriptMark::PreEnd => {
            end_pre((shaper, device), (open, pieces), props);
            close_italic_box(shaper, pieces);
        }
    }
}

/// Starts a pre-sub-superscript (`m:sPre`): reserves `SpaceAfterScript` before the pre-scripts
/// and opens a stacked script entry that moves `m:sub` and `m:sup` apart.
fn start_pre(
    shaper: &mut Shaper,
    (open, pieces): (&mut Vec<OpenScripts>, &mut Vec<Piece>),
    props: &RunProps,
) {
    if let Some(space) = shaper
        .face(props, true)
        .map(|face| shaper.space_after_script(face))
    {
        pieces.push(Piece::Shift(space));
    }
    let mut scripts = OpenScripts::new(None, true);
    scripts.limits = Some(Drops::Apart);
    open.push(scripts);
}

/// Records the start of an `m:sPre` base that may be a box, with its kinds, so [`end_pre`] can
/// clear the pre-scripts from it.
fn mark_pre_base((open, start): (&mut [OpenScripts], usize), boxes: PreBaseBoxes) {
    if let (Some(_), Some(scripts)) = (boxes.kinds().next(), open.last_mut()) {
        scripts.pre_base = Some((start, boxes));
    }
}

/// Shifts pre-scripts away from an `m:sPre` base that is a box once the base has been measured,
/// when one of its kinds makes it a box ([`is_box`]): a base that starts with normal text by its
/// first glyph, beside which the pre-scripts stand, where the target takes such a base as a box
/// (`ShaperSettings::pre_base_box`), and a base that ends in delimiters by its closing
/// delimiter.
fn end_pre(
    (shaper, device): (&mut Shaper, Device),
    (open, pieces): (&mut Vec<OpenScripts>, &mut [Piece]),
    props: &RunProps,
) {
    let Some(scripts) = open.pop() else {
        return;
    };
    let Some((base_start, marked)) = scripts.pre_base else {
        return;
    };
    let base = pieces.get(base_start..).unwrap_or(&[]);
    let is_boxed = marked
        .kinds()
        .filter_map(|kind| shaper.settings().pre_base_box(kind))
        .any(|kind| {
            let beside = match kind {
                BaseBox::NormalText => base
                    .iter()
                    .position(|piece| matches!(piece, Piece::Glyph(_))),
                BaseBox::Structure | BaseBox::Delimited => ending_glyph(base),
            };
            let glyph = match beside.and_then(|at| base.get(at)) {
                Some(Piece::Glyph(glyph)) => Some(glyph),
                _ => None,
            };
            is_box(shaper, kind, glyph)
        });
    if !is_boxed {
        return;
    }
    let drops = shaper
        .face(props, true)
        .and_then(|face| shaper.limit_drops(face));
    let extent = gap_minimums::boxed(shaper, &device, pieces.get(base_start..).unwrap_or(&[]));
    let (Some(drops), Some(extent)) = (drops, extent) else {
        return;
    };
    for (side, range) in [
        (ScriptSide::Sub, scripts.subscript.clone()),
        (ScriptSide::Sup, scripts.superscript.clone()),
    ] {
        if let Some(part) = range.and_then(|r| pieces.get_mut(r)) {
            keep_clear((shaper, device), part, side, (extent, drops));
        }
    }
}

/// Closes the scripts of a base: unless they are the limits of an operator, the math font's
/// space after scripts goes into the advance of the last glyph, or into the shift that ends a
/// stack.
fn after(
    shaper: &mut Shaper,
    (open, pieces): (&mut Vec<OpenScripts>, &mut Vec<Piece>),
    props: &RunProps,
) {
    if let Some(scripts) = open.pop()
        && scripts.limits.is_none()
    {
        if let Some(face) = shaper.face(props, true) {
            let space = shaper.space_after_script(face);
            if let Some(Piece::Glyph(glyph)) =
                ending_glyph(pieces).and_then(|at| pieces.get_mut(at))
            {
                shaper.widen_glyph(glyph, space);
            } else {
                add_space(pieces, space);
            }
        }
        if scripts.stacked {
            pieces.push(Piece::ScriptPart(ScriptPart::End));
        }
    }
}

/// Opens the scripts of a base whose end has come, the last of `pieces`, which are `stacked`. A
/// base that may be a box (`boxed`) ends the scripts that its start opened, whose box then runs
/// from the base's start to its end when the base is one ([`BaseBox`]): a base that ends in
/// delimiters when its last glyph, the closing delimiter, draws a grown glyph
/// ([`Shaper::draws_grown_glyph`]), and a base that ends in a run of normal text when its last
/// glyph is normal text in a font without a `MATH` table ([`plain_text`]). A base whose last
/// glyph stands on the structure's baseline at another size than the structure's control size
/// (`props`) is otherwise a box around that glyph.
fn end_base(
    shaper: &mut Shaper,
    (open, pieces): (&mut Vec<OpenScripts>, &[Piece]),
    (stacked, boxed, aligned): (bool, bool, bool),
    props: &RunProps,
) {
    let raw_base = ending_glyph(pieces);
    let last = match raw_base.and_then(|at| pieces.get(at)) {
        Some(Piece::Glyph(glyph)) => Some(glyph),
        _ => None,
    };
    let opened = open
        .last()
        .filter(|_| boxed)
        .and_then(|scripts| scripts.box_start)
        .filter(|&(_, kind)| is_box(shaper, kind, last))
        .map(|(start, _)| start..pieces.len());
    let sized = sized_base_box(shaper, pieces, raw_base, props);
    let base = raw_base.filter(|&at| on_structure_baseline(shaper, pieces, at, props));
    if let Some(scripts) = open.last_mut().filter(|_| boxed) {
        *scripts = OpenScripts {
            base_box: opened.or(sized),
            aligned,
            ..OpenScripts::new(base, stacked)
        };
    } else {
        let mut scripts = OpenScripts::new(base, stacked);
        scripts.base_box = sized;
        scripts.aligned = aligned;
        open.push(scripts);
    }
}

/// Whether a base that may be a box of `kind` is one, by `glyph`, its glyph beside the scripts
/// (its last glyph for scripts after it, the first for pre-scripts of normal text) or its closing
/// delimiter: a base of structures always, a base that ends in delimiters when its closing
/// delimiter draws a grown glyph ([`Shaper::draws_grown_glyph`]), and a base of normal text when
/// that glyph is normal text in a font without a `MATH` table ([`plain_text`]).
fn is_box(shaper: &Shaper, kind: BaseBox, glyph: Option<&Glyph>) -> bool {
    match kind {
        BaseBox::Structure => true,
        BaseBox::Delimited => glyph.is_some_and(|glyph| shaper.draws_grown_glyph(glyph)),
        BaseBox::NormalText => glyph.is_some_and(|glyph| plain_text(shaper, glyph)),
    }
}

/// Whether `glyph` is normal text (`m:nor`) in a font without a `MATH` table, whose face is not
/// that of a math run.
fn plain_text(shaper: &Shaper, glyph: &Glyph) -> bool {
    shaper
        .faces()
        .get(glyph.face)
        .is_some_and(|face| !face.math.is_equation())
        && !shaper.has_math_table(glyph.face)
}

/// Whether the glyph piece at `at` stands on the structure's control baseline (not shifted as a
/// nested subscript or superscript), so an outer script may corner-kern against it.
fn on_structure_baseline(
    shaper: &mut Shaper,
    pieces: &[Piece],
    at: usize,
    props: &RunProps,
) -> bool {
    let Some(Piece::Glyph(glyph)) = pieces.get(at) else {
        return false;
    };
    let Some(glyph_rise) = shaper.faces().get(glyph.face).map(|face| face.rise) else {
        return false;
    };
    let Some(ctrl_rise) = shaper
        .face(props, true)
        .and_then(|face| shaper.faces().get(face))
        .map(|face| face.rise)
    else {
        return true;
    };
    glyph_rise == ctrl_rise
}

/// The single-glyph box of a script base's last glyph when it stands on the structure's baseline
/// at a different size than the structure's control face (`props`).
fn sized_base_box(
    shaper: &mut Shaper,
    pieces: &[Piece],
    base: Option<usize>,
    props: &RunProps,
) -> Option<Range<usize>> {
    let at = base?;
    let Some(Piece::Glyph(glyph)) = pieces.get(at) else {
        return None;
    };
    let (glyph_rise, glyph_size) = shaper
        .faces()
        .get(glyph.face)
        .map(|face| (face.rise, face.size))?;
    let ctrl_face = shaper
        .face(props, true)
        .and_then(|face| shaper.faces().get(face))?;
    (glyph_rise == ctrl_face.rise && glyph_size != ctrl_face.size).then_some(at..at + 1)
}

/// Ends the script whose end has come ([`end_script`]), drops the subscript of a base without a
/// superscript below the font's top limit ([`keep_below`]), and keeps the pieces of a stack's
/// subscript until the stack's superscript ends, when the two move apart ([`keep_apart`]).
fn end(
    (shaper, device): (&mut Shaper, Device),
    pieces: &mut [Piece],
    scripts: &mut OpenScripts,
    props: &RunProps,
) {
    let script = scripts.script;
    match scripts.limits {
        Some(Drops::Ink) => {
            if let Some((side, start)) = scripts.script.take() {
                keep_from_ink((shaper, device), pieces, scripts.base, (side, start));
            }
            return;
        }
        Some(Drops::Apart) => scripts.script = None,
        None => end_attached((shaper, device), pieces, scripts, props),
    }
    match script {
        Some((ScriptSide::Sub, start)) if scripts.stacked => {
            scripts.subscript = Some(start..pieces.len());
        }
        Some((ScriptSide::Sub, start)) if scripts.limits.is_none() => {
            let moved = [(ScriptSide::Sub, start..pieces.len())];
            kerned_where_they_end((shaper, device), pieces, (scripts, &moved), |by, pieces| {
                keep_below(by, pieces, start..pieces.len(), props);
            });
        }
        Some((ScriptSide::Sup, start)) => {
            end_superscript((shaper, device), pieces, (scripts, start), props);
        }
        _ => {}
    }
}

/// Ends a superscript whose first piece is at `start`: the two scripts of a stack move apart
/// ([`keep_apart`]), a lone superscript rises ([`keep_above`]), and each script of a base that
/// is not an operator takes its corner kerns where it ends ([`kerned_where_they_end`]).
fn end_superscript(
    (shaper, device): (&mut Shaper, Device),
    pieces: &mut [Piece],
    (scripts, start): (&mut OpenScripts, usize),
    props: &RunProps,
) {
    let superscript = start..pieces.len();
    scripts.superscript = Some(superscript.clone());
    let attached = scripts.limits.is_none();
    if let Some(subscript) = scripts.subscript.clone() {
        let both = [
            (ScriptSide::Sub, subscript.clone()),
            (ScriptSide::Sup, superscript.clone()),
        ];
        let moved = if attached { &both[..] } else { &[] };
        kerned_where_they_end((shaper, device), pieces, (scripts, moved), |by, pieces| {
            keep_apart(by, pieces, (subscript.clone(), superscript.clone()), props);
        });
        if scripts.aligned {
            align_script_starts(pieces, &subscript, &superscript);
        }
    } else if !scripts.stacked && attached {
        let moved = [(ScriptSide::Sup, superscript.clone())];
        kerned_where_they_end((shaper, device), pieces, (scripts, &moved), |by, pieces| {
            keep_above(by, pieces, superscript, props);
        });
    }
}

/// Aligns the leading horizontal shifts of a sub-superscript's subscript and superscript
/// (`m:sSubSupPr/m:alnScr="1"`), moving the further-left script right to match the other.
fn align_script_starts(pieces: &mut [Piece], subscript: &Range<usize>, superscript: &Range<usize>) {
    let (Some(Piece::Shift(sub)), Some(Piece::Shift(sup))) =
        (pieces.get(subscript.start), pieces.get(superscript.start))
    else {
        return;
    };
    let target = (*sub).max(*sup);
    if let Some(Piece::Shift(s)) = pieces.get_mut(subscript.start) {
        *s = target;
    }
    if let Some(Piece::Shift(s)) = pieces.get_mut(superscript.start) {
        *s = target;
    }
}

/// Ends the script of an attached base whose end has come ([`end_script`]) and, when the base is
/// a box, keeps the script's drop from the box ([`keep_from_box`]).
fn end_attached(
    (shaper, device): (&mut Shaper, Device),
    pieces: &mut [Piece],
    scripts: &mut OpenScripts,
    props: &RunProps,
) {
    let script = scripts.script;
    end_script((shaper, device), pieces, scripts);
    if let (Some(script), Some(base)) = (script, scripts.base_box.clone()) {
        keep_from_box((shaper, device), pieces, (base, script), props);
    }
}

/// Ends the script whose end has come: its last glyph takes its italic correction at the
/// script's size, and the script starts by the base's last glyph and the script's first glyph.
fn end_script(
    (shaper, device): (&Shaper, Device),
    pieces: &mut [Piece],
    scripts: &mut OpenScripts,
) {
    let Some((side, start)) = scripts.script.take() else {
        return;
    };
    close_italic_box(shaper, pieces.get_mut(start..).unwrap_or(&mut []));
    let script = (side, start..pieces.len());
    let Some(lead) = lead_of((shaper, device), pieces, scripts, script) else {
        give_back(pieces, scripts, (side, start));
        return;
    };
    if scripts.limits.is_none()
        && side == ScriptSide::Sup
        && let Some(base) = scripts.base.and_then(|at| match pieces.get(at) {
            Some(Piece::Glyph(glyph)) => Some(*glyph),
            _ => None,
        })
        && let Some(italic) = shaper.glyph_italic_correction(&base)
        && let Some(Piece::ScriptPart(ScriptPart::Restore(slot) | ScriptPart::Lead(slot))) =
            start.checked_sub(1).and_then(|at| pieces.get_mut(at))
    {
        *slot = italic;
    }
    add_lead(shaper, pieces, scripts, (start, lead));
}

/// The space between the end of the base's last glyph and the start of the script on `side`
/// whose pieces are `script` ([`Shaper::script_lead`]), by the ink of the whole script at its
/// place; nothing when the base or the script has no glyph.
fn lead_of(
    (shaper, device): (&Shaper, Device),
    pieces: &[Piece],
    scripts: &OpenScripts,
    (side, script): (ScriptSide, Range<usize>),
) -> Option<Length> {
    let script = pieces.get(script)?;
    let first = script.iter().find_map(|piece| match piece {
        Piece::Glyph(glyph) if !glyph.part => Some(*glyph),
        _ => None,
    })?;
    let base = scripts.base.and_then(|at| match pieces.get(at) {
        Some(Piece::Glyph(glyph)) => Some(*glyph),
        _ => None,
    })?;
    let rise = device.shift_dots(shaper.faces().get(first.face)?.rise);
    let ink =
        gap_minimums::ink(shaper, &device, script).map(|(low, high)| (low - rise, high - rise));
    Some(shaper.script_lead(&base, (&first, ink), side))
}

/// Moves scripts by `step`, such as the two scripts of a base that move apart, and then starts
/// each script of `moved`, its side and the range of its pieces, by its corner kerns where
/// it ends: the lead that [`end_script`] gave it changes by as much as the lead at its new height
/// differs from the lead at its old one.
fn kerned_where_they_end<'a>(
    (shaper, device): (&mut Shaper<'a>, Device),
    pieces: &mut [Piece],
    (scripts, moved): (&OpenScripts, &[(ScriptSide, Range<usize>)]),
    step: impl FnOnce((&mut Shaper<'a>, Device), &mut [Piece]),
) {
    let before: Vec<Option<Length>> = moved
        .iter()
        .map(|script| lead_of((shaper, device), pieces, scripts, script.clone()))
        .collect();
    step((shaper, device), pieces);
    for (script, before) in moved.iter().zip(before) {
        let after = lead_of((shaper, device), pieces, scripts, script.clone());
        if let Some(change) = after.zip(before).map(|(after, before)| after - before) {
            add_lead(shaper, pieces, scripts, (script.1.start, change));
        }
    }
}

/// Adds `change` to the lead of the script whose first piece is at `start`: in a stack to the
/// shift that starts the script's part, else to the advance of the base's last glyph.
fn add_lead(
    shaper: &Shaper,
    pieces: &mut [Piece],
    scripts: &OpenScripts,
    (start, change): (usize, Length),
) {
    let at = if scripts.limits.is_none() {
        Some(start)
    } else {
        scripts.base
    };
    match at.and_then(|at| pieces.get_mut(at)) {
        Some(Piece::Shift(shift)) => *shift += change,
        Some(Piece::Glyph(glyph)) => shaper.widen_glyph(glyph, change),
        _ => {}
    }
}

/// Readies the scripts of a base that ends in a bar structure, whose end is the shift at `at`
/// and whose bar is on `side`. Past an overbar the scripts start at the bar's end, and the
/// italic correction that the shift holds is the structure's own, which a subscript gives back
/// ([`give_back`]). An underbar leaves its base's last glyph to the scripts, which start from
/// the end of that glyph's advance, as on the glyph alone.
fn on_bar(
    shaper: &mut Shaper,
    (pieces, scripts): (&mut [Piece], &mut OpenScripts),
    (at, side): (usize, BarSide),
    props: &RunProps,
) {
    let Some(Piece::Shift(held)) = pieces.get_mut(at) else {
        return;
    };
    match side {
        BarSide::Top => scripts.held = *held,
        BarSide::Bottom => {
            *held = Length::ZERO;
            scripts.base = pieces
                .get(..at)
                .and_then(ending_glyph)
                .filter(|&idx| on_structure_baseline(shaper, pieces, idx, props));
        }
    }
}

/// Starts a subscript, whose first piece is at `start`, on a base that ends in an overbar back
/// by the italic correction that the bar holds past the base's advance: a superscript and the
/// glyph after the structure take it, and a subscript does not. A lone subscript moves by the
/// shift that ends the bar, one of a stack by the shift that starts its part.
fn give_back(pieces: &mut [Piece], scripts: &OpenScripts, (side, start): (ScriptSide, usize)) {
    if !matches!(side, ScriptSide::Sub) {
        return;
    }
    let at = if scripts.limits.is_none() {
        Some(start)
    } else {
        start.checked_sub(1)
    };
    if let Some(Piece::Shift(shift)) = at.and_then(|at| pieces.get_mut(at)) {
        *shift -= scripts.held;
    }
}

/// Moves the subscript `subscript` and the superscript `superscript` of one base, ranges of
/// `pieces`, apart when the gap from the bottom of the superscript's ink down to the top of the
/// subscript's ink is less than the math font's `SubSuperscriptGapMin`, at the size of the base
/// of the run `props`: the subscript drops by half of the shortfall, and the superscript rises
/// by half of it, or until the bottom of its ink lies `SuperscriptBottomMaxWithSubscript` above
/// the base's baseline when that is more. Each moves to the nearest dot. The rule measures the
/// same at the exact places of the scripts and the base, and moves the scripts' exact places by
/// what it finds there ([`gap_minimums::move_script`]).
fn keep_apart(
    (shaper, device): (&mut Shaper, Device),
    pieces: &mut [Piece],
    (subscript, superscript): (Range<usize>, Range<usize>),
    props: &RunProps,
) {
    let Some(base) = shaper
        .face(props, true)
        .and_then(|face| shaper.faces().get(face))
    else {
        return;
    };
    let at = |(units, em): (i64, i64)| (base.size * units).div_round(em);
    let (minimum, bottom_max) = (
        at(params::MATH_SUB_SUPERSCRIPT_GAP_MIN),
        at(params::MATH_SUPERSCRIPT_BOTTOM_MAX_WITH_SUBSCRIPT),
    );
    let baseline = device.shift_dots(base.rise);
    let exact_baseline = base.rise + base.math.shift_rest;
    let reference = base.math.drawn_lift;
    let part = |range: &Range<usize>| pieces.get(range.clone()).unwrap_or(&[]);
    let (Some((_, top)), Some((bottom, _)), Some((_, exact_top)), Some((exact_bottom, _))) = (
        gap_minimums::ink(shaper, &device, part(&subscript)),
        gap_minimums::ink(shaper, &device, part(&superscript)),
        gap_minimums::exact_ink(shaper, part(&subscript)),
        gap_minimums::exact_ink(shaper, part(&superscript)),
    ) else {
        return;
    };
    let moves = |(short, bottom, baseline): (Length, Length, Length)| {
        if short <= Length::ZERO {
            return (Length::ZERO, Length::ZERO);
        }
        let half = short.div_toward_zero(2);
        (-half, half.max(bottom_max - (bottom - baseline)))
    };
    let (drop, rise) = moves((minimum - (bottom - top), bottom, baseline));
    let (exact_drop, exact_rise) = moves((
        minimum - (exact_bottom - exact_top),
        exact_bottom,
        exact_baseline,
    ));
    if let Some(part) = pieces.get_mut(subscript) {
        gap_minimums::move_script((shaper, device), part, (drop, exact_drop), reference);
    }
    if let Some(part) = pieces.get_mut(superscript) {
        gap_minimums::move_script((shaper, device), part, (rise, exact_rise), reference);
    }
}

/// Raises the superscript `superscript` of a base without a subscript, a range of `pieces`, until
/// the bottom of its ink lies the math font's `SuperscriptBottomMin` above the base's baseline,
/// at the size of the base of the run `props`, to the nearest dot. A superscript whose ink lies
/// higher keeps its place. The rule measures the same at the exact places of the superscript and
/// the base, and moves the superscript's exact place by what it finds there
/// ([`gap_minimums::move_script`]).
fn keep_above(
    (shaper, device): (&mut Shaper, Device),
    pieces: &mut [Piece],
    superscript: Range<usize>,
    props: &RunProps,
) {
    let Some(base) = shaper
        .face(props, true)
        .and_then(|face| shaper.faces().get(face))
    else {
        return;
    };
    let (units, em) = params::MATH_SUPERSCRIPT_BOTTOM_MIN;
    let bottom_min = (base.size * units).div_round(em);
    let baseline = device.shift_dots(base.rise);
    let exact_baseline = base.rise + base.math.shift_rest;
    let reference = base.math.drawn_lift;
    let Some(part) = pieces.get_mut(superscript) else {
        return;
    };
    let (Some((bottom, _)), Some((exact_bottom, _))) = (
        gap_minimums::ink(shaper, &device, part),
        gap_minimums::exact_ink(shaper, part),
    ) else {
        return;
    };
    let rise = (bottom_min - (bottom - baseline)).max(Length::ZERO);
    let exact_rise = (bottom_min - (exact_bottom - exact_baseline)).max(Length::ZERO);
    gap_minimums::move_script((shaper, device), part, (rise, exact_rise), reference);
}

/// Drops the subscript `subscript` of a base without a superscript, a range of `pieces`, until
/// the top of its ink lies
/// no more than the math font's `SubscriptTopMax` above the base's baseline, at the size of the
/// base of the run `props`, to the nearest dot. A subscript whose ink lies lower keeps its place.
/// The rule measures the same at the exact places of the subscript and the base, and moves the
/// subscript's exact place by what it finds there ([`gap_minimums::move_script`]).
fn keep_below(
    (shaper, device): (&mut Shaper, Device),
    pieces: &mut [Piece],
    subscript: Range<usize>,
    props: &RunProps,
) {
    let Some(base) = shaper
        .face(props, true)
        .and_then(|face| shaper.faces().get(face))
    else {
        return;
    };
    let (units, em) = params::MATH_SUBSCRIPT_TOP_MAX;
    let top_max = (base.size * units).div_round(em);
    let baseline = device.shift_dots(base.rise);
    let exact_baseline = base.rise + base.math.shift_rest;
    let reference = base.math.drawn_lift;
    let Some(part) = pieces.get_mut(subscript) else {
        return;
    };
    let (Some((_, top)), Some((_, exact_top))) = (
        gap_minimums::ink(shaper, &device, part),
        gap_minimums::exact_ink(shaper, part),
    ) else {
        return;
    };
    let drop = (top_max - (top - baseline)).min(Length::ZERO);
    let exact_drop = (top_max - (exact_top - exact_baseline)).min(Length::ZERO);
    gap_minimums::move_script((shaper, device), part, (drop, exact_drop), reference);
}

/// Moves a limit of an integral inside a line, the pieces of `pieces` from `start` on, on the
/// side `side`, away from the ink of the operator's glyph at `operator`, by the drops of the
/// operator's math font at its size ([`Shaper::limit_drops`], [`keep_clear`]).
fn keep_from_ink(
    (shaper, device): (&mut Shaper, Device),
    pieces: &mut [Piece],
    operator: Option<usize>,
    (side, start): (ScriptSide, usize),
) {
    let Some(Piece::Glyph(glyph)) = operator.and_then(|at| pieces.get(at)) else {
        return;
    };
    let glyph = *glyph;
    let (Some(drops), Some(ink)) = (
        shaper.limit_drops(glyph.face),
        gap_minimums::ink(shaper, &device, std::slice::from_ref(&Piece::Glyph(glyph))),
    ) else {
        return;
    };
    if let Some(part) = pieces.get_mut(start..) {
        keep_clear((shaper, device), part, side, (ink, drops));
    }
}

/// Moves a script of a base that is a box, the pieces of `pieces` from `start` on, on the side
/// `side`, away from the box of the base's pieces `base` ([`gap_minimums::boxed`]), by the
/// drops of the math font at the size of the base of the run `props` ([`keep_clear`]).
fn keep_from_box(
    (shaper, device): (&mut Shaper, Device),
    pieces: &mut [Piece],
    (base, (side, start)): (Range<usize>, (ScriptSide, usize)),
    props: &RunProps,
) {
    let drops = shaper
        .face(props, true)
        .and_then(|face| shaper.limit_drops(face));
    let extent = gap_minimums::boxed(shaper, &device, pieces.get(base).unwrap_or(&[]));
    let (Some(drops), Some(extent)) = (drops, extent) else {
        return;
    };
    if let Some(part) = pieces.get_mut(start..) {
        keep_clear((shaper, device), part, side, (extent, drops));
    }
}

/// Moves the script `part` on the side `side` away from `extent`, the bottom and the top of the
/// ink or the box that it keeps from, by `drops`, the drops of the superscript and of the
/// subscript: the superscript rises until its baseline lies no further below the top than its
/// drop, and the subscript drops until its baseline lies at least its drop below the bottom,
/// each to the nearest dot. A script already that far keeps its place.
fn keep_clear(
    (shaper, device): (&mut Shaper, Device),
    part: &mut [Piece],
    side: ScriptSide,
    ((bottom, top), (upper, lower)): ((Length, Length), (Length, Length)),
) {
    let Some(baseline) = part.iter().find_map(|piece| match piece {
        Piece::Glyph(glyph) if !glyph.part => shaper.faces().get(glyph.face).map(|face| face.rise),
        _ => None,
    }) else {
        return;
    };
    let by = match side {
        ScriptSide::Sup => (top - upper - baseline).max(Length::ZERO),
        ScriptSide::Sub => (bottom - lower - baseline).min(Length::ZERO),
    };
    if by != Length::ZERO {
        gap_minimums::move_part((shaper, device), part, by);
    }
}

/// Adds `space` to the shift that ends the pieces, or after them when they end in another piece.
fn add_space(pieces: &mut Vec<Piece>, space: Length) {
    match pieces.last_mut() {
        Some(Piece::Shift(shift)) => *shift += space,
        _ => pieces.push(Piece::Shift(space)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn align_script_starts_moves_the_further_left_script_to_the_larger_lead() {
        let shift = |piece: &Piece| match piece {
            Piece::Shift(s) => s.units(),
            _ => panic!("expected shift"),
        };
        for (sub, sup, expected) in [(100, 250, 250), (300, 120, 300)] {
            let mut pieces = [
                Piece::Shift(Length::from_units(sub)),
                Piece::Shift(Length::from_units(sup)),
            ];
            align_script_starts(&mut pieces, &(0..1), &(1..2));
            assert_eq!([shift(&pieces[0]), shift(&pieces[1])], [expected, expected]);
        }
    }
}
