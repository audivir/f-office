//! Run fit-to-width (`w:rPr/w:fitText`): merges immediately adjacent runs sharing the same
//! `w:id` into one atomic span and fits its glyphs to the first run's target width by expanding
//! inner character gaps (when narrower) or applying horizontal character scaling (when wider).

use std::num::NonZeroU16;

use f_office_units::{Length, div_round, div_round_i128, scale::PERCENT};

use crate::lines::Piece;
use crate::params::{FIT_TEXT_QUARTER_CELLS, FIT_TEXT_RESIDUAL_FLOOR};
use crate::props::FitText;
use crate::styles::FullWidthSpacing;
use crate::text::{PunctuationHalf, Shaper, SpaceKind};

/// One paragraph run carrying an active `w:rPr/w:fitText` (`width > 0`), recorded before its
/// `w:spacing` and `w:w` are cleared for unscaled measurement.
#[derive(Clone, Copy, Debug)]
pub(super) struct FitRun {
    /// Index of the run in `Paragraph::runs`.
    pub(super) run: u32,
    /// Parsed `w:fitText` target width and grouping ID.
    pub(super) spec: FitText,
    /// Original `w:w` scale percentage (other than 100%) before `fitText` cleared it.
    pub(super) original_scale: Option<i64>,
    /// Original non-zero `w:spacing` before `fitText` cleared it.
    pub(super) original_spacing: Option<Length>,
}

/// Records an active `w:fitText` run before shaping strips its `spacing` and `scale`.
pub(super) fn record_run(fit_runs: &mut Vec<FitRun>, run: u32, props: &crate::props::RunProps) {
    if let Some(spec) = props.fit_text().filter(|ft| ft.width > Length::ZERO) {
        fit_runs.push(FitRun {
            run,
            spec,
            original_scale: props.scale.filter(|&p| p > 0 && p != PERCENT),
            original_spacing: props.spacing.filter(|&s| s != Length::ZERO),
        });
    }
}

/// One merged contiguous span of pieces sharing the same `w:fitText` `w:id`.
struct FitSpan {
    start: usize,
    end: usize,
    target: Length,
}

/// Applies `w:rPr/w:fitText` to all active fitted runs in `pieces[offset..]`, whose spaces at the
/// indices `balanced_spaces`, counted from `offset`, have their balanced width.
///
/// Fast-paths out with zero work when `fit_runs` is empty.
pub(super) fn apply(
    shaper: &mut Shaper<'_>,
    pieces: &mut [Piece],
    offset: usize,
    (fit_runs, balanced_spaces): (&[FitRun], &[usize]),
) {
    if fit_runs.is_empty() {
        return;
    }
    let spans = collect_spans(pieces, offset, fit_runs);
    let is_balanced_space = |at: usize| {
        at.checked_sub(offset)
            .is_some_and(|at| balanced_spaces.contains(&at))
    };
    for (index, span) in spans.into_iter().enumerate() {
        let Some(group_id) = u16::try_from(index + 1).ok().and_then(NonZeroU16::new) else {
            break;
        };
        fit_span(
            shaper,
            pieces,
            &span,
            (fit_runs, &is_balanced_space),
            group_id,
        );
    }
}

/// Looks up the `FitRun` entry for `run`, if any.
fn find_fit_run(fit_runs: &[FitRun], run: Option<u32>) -> Option<FitRun> {
    let run = run?;
    fit_runs.iter().copied().find(|entry| entry.run == run)
}

/// Groups immediately adjacent glyph pieces whose runs carry active `w:fitText` with the same
/// `w:id` into contiguous spans, keeping the first run's target width. A tab inside a `w:fitText`
/// run ends the span and leaves the rest of that run unfitted.
fn collect_spans(pieces: &[Piece], offset: usize, fit_runs: &[FitRun]) -> Vec<FitSpan> {
    let mut collector = SpanCollector::default();
    for (i, piece) in pieces.iter().enumerate().skip(offset) {
        collector.step(i, piece, fit_runs);
    }
    collector.finish()
}

/// Stateful accumulator for [`collect_spans`].
#[derive(Default)]
struct SpanCollector {
    spans: Vec<FitSpan>,
    open: Option<(FitSpan, i64, u32)>,
    tab_ended_run: Option<u32>,
}

impl SpanCollector {
    fn close(&mut self) -> Option<u32> {
        let (span, _, run) = self.open.take()?;
        self.spans.push(span);
        Some(run)
    }

    fn step(&mut self, i: usize, piece: &Piece, fit_runs: &[FitRun]) {
        if matches!(piece, Piece::Tab(_)) {
            if let Some(run) = self.close() {
                self.tab_ended_run = Some(run);
            }
            return;
        }
        let Some(fit) = self.fit_entry(piece, fit_runs) else {
            self.close();
            return;
        };
        if let Some((span, id, run)) = self.open.as_mut()
            && *id == fit.spec.id
            && span.end == i
        {
            span.end = i + 1;
            *run = fit.run;
            return;
        }
        self.close();
        let span = FitSpan {
            start: i,
            end: i + 1,
            target: fit.spec.width,
        };
        self.open = Some((span, fit.spec.id, fit.run));
    }

    fn fit_entry(&self, piece: &Piece, fit_runs: &[FitRun]) -> Option<FitRun> {
        let Piece::Glyph(glyph) = piece else {
            return None;
        };
        (glyph.place.run != self.tab_ended_run)
            .then(|| find_fit_run(fit_runs, glyph.place.run))
            .flatten()
    }

    fn finish(mut self) -> Vec<FitSpan> {
        self.close();
        self.spans
    }
}

/// Strips `w:docGrid/@w:charSpace` pitch from glyphs inside a `w:fitText` span.
fn strip_grid_pitch(pieces: &mut [Piece], indices: &[usize]) {
    for &idx in indices {
        if let Some(Piece::Glyph(g)) = pieces.get_mut(idx)
            && g.grid_pitch != Length::ZERO
        {
            g.advance -= g.grid_pitch;
            g.grid_pitch = Length::ZERO;
        }
    }
}

/// Whether `glyph` occupies a full East Asian cell in `w:fitText`: true for
/// [`Shaper::is_full_width_cell`], and also for non-Latin-1 glyphs whose resolved East Asian face
/// has a full-em unscaled advance (`own_unscaled == face.size`), covering Cyrillic, Greek, and
/// geometric symbols in East Asian fonts when `w:hint="eastAsia"` is omitted.
fn is_full_width_cell(
    shaper: &Shaper<'_>,
    glyph: &crate::text::Glyph,
    own_unscaled: Length,
) -> bool {
    if shaper.is_full_width_cell(glyph) {
        return true;
    }
    glyph.ch > '\u{00FF}'
        && shaper.faces().get(glyph.face).is_some_and(|face| {
            face.metrics.east_asian && face.size > Length::ZERO && own_unscaled == face.size
        })
}

/// Applies horizontal compression (when `natural - span.target > FIT_TEXT_RESIDUAL_FLOOR`) and
/// expansion / residual spacing to a multi-character span.
/// When `tail_only_residual` is set (a mismatched pre-fitted compressed span carrying `w:w < 100`
/// and negative `w:spacing`), post-compression shortfall is placed on the final glyph rather than
/// distributed across inner gaps.
fn fit_multi_span(
    shaper: &mut Shaper<'_>,
    pieces: &mut [Piece],
    span: &FitSpan,
    glyphs: &[(usize, bool)],
    (last_idx, last_ext_auto, natural): (usize, Length, Length),
    tail_only_residual: bool,
) {
    let compressed = natural - span.target > FIT_TEXT_RESIDUAL_FLOOR && natural > Length::ZERO;
    if compressed {
        let pct = i64::try_from(
            (i128::from(span.target.units()) * i128::from(PERCENT)) / i128::from(natural.units()),
        )
        .unwrap_or(1)
        .clamp(1, PERCENT);
        if pct < PERCENT {
            compress_span(shaper, pieces, span, last_idx, last_ext_auto, pct);
        }
    }
    let current = span_current_width(pieces, glyphs, last_idx, last_ext_auto);
    let deficit = span.target - current;
    if compressed && tail_only_residual && deficit > Length::ZERO {
        adjust_span_tail(shaper, pieces, last_idx, last_ext_auto, deficit);
    } else if compressed && deficit > FIT_TEXT_RESIDUAL_FLOOR {
        expand_compressed_residual(shaper, pieces, glyphs, deficit, last_idx, last_ext_auto);
    } else if !compressed && deficit > Length::ZERO {
        expand_span(shaper, pieces, glyphs, deficit, last_idx);
    }
}

/// Fits a single merged span `span` inside `pieces` to `span.target`. A space that
/// `is_balanced_space` finds counts as a full-width cell.
fn fit_span(
    shaper: &mut Shaper<'_>,
    pieces: &mut [Piece],
    span: &FitSpan,
    (fit_runs, is_balanced_space): (&[FitRun], &dyn Fn(usize) -> bool),
    group_id: NonZeroU16,
) {
    let indices: Vec<usize> = (span.start..span.end)
        .filter(|&i| matches!(pieces.get(i), Some(Piece::Glyph(g)) if !g.part))
        .collect();
    let Some(&last_idx) = indices.last() else {
        return;
    };
    strip_grid_pitch(pieces, &indices);
    let last_ext_auto = match pieces.get(last_idx) {
        Some(Piece::Glyph(g)) => g.trailing_auto_space,
        _ => Length::ZERO,
    };
    if indices.len() == 1 {
        fit_single_glyph(shaper, pieces, last_idx, span.target, last_ext_auto);
        mark_span_pieces(pieces, span, group_id);
        return;
    }
    let glyphs: Vec<(usize, bool)> = indices
        .iter()
        .map(|&idx| {
            let full = match pieces.get(idx) {
                Some(Piece::Glyph(g)) => {
                    let auto_part = if idx == last_idx {
                        last_ext_auto
                    } else {
                        g.trailing_auto_space
                    };
                    is_balanced_space(idx) || is_full_width_cell(shaper, g, g.advance - auto_part)
                }
                _ => false,
            };
            (idx, full)
        })
        .collect();
    let mut has_pos_spacing = false;
    let mut has_neg_spacing = false;
    let mut has_compress_scale = false;
    for &(i, _) in &glyphs {
        let Some(Piece::Glyph(g)) = pieces.get(i) else {
            continue;
        };
        let Some(entry) = find_fit_run(fit_runs, g.place.run) else {
            continue;
        };
        if let Some(sp) = entry.original_spacing {
            has_pos_spacing |= sp > Length::ZERO;
            has_neg_spacing |= sp < Length::ZERO;
        }
        has_compress_scale |= entry.original_scale.is_some_and(|p| p < PERCENT);
    }
    let prefit = span_natural_width(
        shaper,
        pieces,
        &glyphs,
        (last_idx, last_ext_auto),
        fit_runs,
        has_pos_spacing,
    );
    if has_pos_spacing && (prefit - span.target).units().abs() <= FIT_TEXT_RESIDUAL_FLOOR.units() {
        restore_original_fit(
            shaper,
            pieces,
            span,
            &glyphs,
            (last_idx, last_ext_auto),
            fit_runs,
        );
        mark_span_pieces(pieces, span, group_id);
        return;
    }
    // A span that is fitted again leaves out the spacing that its characters had.
    let prefit = if has_pos_spacing {
        span_natural_width(
            shaper,
            pieces,
            &glyphs,
            (last_idx, last_ext_auto),
            fit_runs,
            false,
        )
    } else {
        prefit
    };
    let tail_only_residual = has_compress_scale && has_neg_spacing;
    let natural = if tail_only_residual || (has_compress_scale && prefit < span.target) {
        span_current_width(pieces, &glyphs, last_idx, last_ext_auto)
    } else {
        prefit
    };
    fit_multi_span(
        shaper,
        pieces,
        span,
        &glyphs,
        (last_idx, last_ext_auto, natural),
        tail_only_residual,
    );
    mark_span_pieces(pieces, span, group_id);
}

/// Restores each glyph's pre-fit `w:w` horizontal scale and `w:spacing` when those
/// properties already place the span within `FIT_TEXT_RESIDUAL_FLOOR` of `target`.
fn restore_original_fit(
    shaper: &mut Shaper<'_>,
    pieces: &mut [Piece],
    span: &FitSpan,
    glyphs: &[(usize, bool)],
    (last_idx, last_ext_auto): (usize, Length),
    fit_runs: &[FitRun],
) {
    for idx in span.start..span.end {
        let Some(Piece::Glyph(glyph)) = pieces.get_mut(idx) else {
            continue;
        };
        let Some(entry) = find_fit_run(fit_runs, glyph.place.run) else {
            continue;
        };
        let auto_part = if idx == last_idx {
            last_ext_auto
        } else {
            glyph.trailing_auto_space
        };
        let full = glyphs.iter().any(|&(at, full)| at == idx && full);
        if let Some(pct) = entry.original_scale {
            shaper.record_own_width(glyph);
            glyph.face = shaper.scaled_face(glyph.face, Some(pct));
            if !glyph.part {
                glyph.advance -= auto_part;
                shaper.scale_single_glyph(glyph, pct);
                glyph.advance += auto_part;
            }
        }
        if !glyph.part
            && let Some(sp) = entry.original_spacing
        {
            let cells = saved_spacing_cells(shaper, glyph, full);
            let own_adv = glyph.advance - auto_part;
            let extra = (sp * cells).max(-own_adv);
            shaper.record_own_width(glyph);
            glyph.advance += extra;
            if let Some(own) = shaper.settings().spacing_on_its_own(extra) {
                glyph.spacing += own;
            }
        }
    }
}

/// Fits a one-character `w:fitText` span: keeps the glyph unscaled at the left edge and sets its
/// advance to `target` (preserving any trailing East Asian auto-space after the span).
fn fit_single_glyph(
    shaper: &Shaper<'_>,
    pieces: &mut [Piece],
    idx: usize,
    target: Length,
    last_ext_auto: Length,
) {
    let Some(Piece::Glyph(glyph)) = pieces.get_mut(idx) else {
        return;
    };
    shaper.record_own_width(glyph);
    let own = glyph.advance - last_ext_auto;
    let delta = target - own;
    glyph.advance = target + last_ext_auto;
    if let Some(own_delta) = shaper.settings().spacing_on_its_own(delta) {
        glyph.spacing += own_delta;
    }
}

/// Natural width of `glyphs` before fitting, honoring pre-fit `w:w` (> 100%, or any `w:w` when
/// positive `w:spacing` is present on the span) and signed `w:spacing` when positive `w:spacing`
/// is present on the span.
fn span_natural_width(
    shaper: &Shaper<'_>,
    pieces: &[Piece],
    glyphs: &[(usize, bool)],
    (last_idx, last_ext_auto): (usize, Length),
    fit_runs: &[FitRun],
    has_pos_spacing: bool,
) -> Length {
    let mut total = Length::ZERO;
    for &(idx, full) in glyphs {
        let Some(Piece::Glyph(g)) = pieces.get(idx) else {
            continue;
        };
        let auto_part = if idx == last_idx {
            last_ext_auto
        } else {
            g.trailing_auto_space
        };
        let own = g.advance - auto_part;
        let entry = find_fit_run(fit_runs, g.place.run);
        let orig_scale = entry
            .and_then(|e| e.original_scale)
            .filter(|&p| has_pos_spacing || p > PERCENT);
        let scaled = match orig_scale {
            Some(percent) => {
                let mut copy = *g;
                copy.advance = own;
                shaper.scale_single_glyph(&mut copy, percent);
                copy.advance
            }
            None => own,
        };
        let spacing = if has_pos_spacing {
            match entry.and_then(|e| e.original_spacing) {
                Some(sp) => {
                    let cells = saved_spacing_cells(shaper, g, full);
                    (sp * cells).max(-scaled)
                }
                None => Length::ZERO,
            }
        } else {
            Length::ZERO
        };
        let internal_auto = if idx == last_idx {
            Length::ZERO
        } else {
            auto_part
        };
        total += scaled + spacing + internal_auto;
    }
    total
}

/// Sum of the current glyph advances inside `glyphs`, excluding external `last_ext_auto`.
fn span_current_width(
    pieces: &[Piece],
    glyphs: &[(usize, bool)],
    last_idx: usize,
    last_ext_auto: Length,
) -> Length {
    let mut total = Length::ZERO;
    for &(idx, _) in glyphs {
        if let Some(Piece::Glyph(g)) = pieces.get(idx) {
            total += if idx == last_idx {
                g.advance - last_ext_auto
            } else {
                g.advance
            };
        }
    }
    total
}

/// Compresses every glyph in `span` horizontally by `pct` (`1..100`), reusing the shaper's
/// `w:w` scaling and scaling any internal East Asian auto-space proportionally.
fn compress_span(
    shaper: &mut Shaper<'_>,
    pieces: &mut [Piece],
    span: &FitSpan,
    last_idx: usize,
    last_ext_auto: Length,
    pct: i64,
) {
    for idx in span.start..span.end {
        let Some(Piece::Glyph(glyph)) = pieces.get_mut(idx) else {
            continue;
        };
        shaper.record_own_width(glyph);
        glyph.face = shaper.scaled_face(glyph.face, Some(pct));
        if glyph.part {
            continue;
        }
        let is_last = idx == last_idx;
        let auto_part = if is_last {
            last_ext_auto
        } else {
            glyph.trailing_auto_space
        };
        glyph.advance -= auto_part;
        shaper.scale_single_glyph(glyph, pct);
        if is_last {
            glyph.advance += last_ext_auto;
        } else if glyph.trailing_auto_space > Length::ZERO {
            let scaled_trailing =
                Length::from_units(div_round(glyph.trailing_auto_space.units() * pct, PERCENT));
            let scaled_extra =
                Length::from_units(div_round(glyph.auto_space.units() * pct, PERCENT));
            glyph.trailing_auto_space = scaled_trailing;
            glyph.auto_space = scaled_extra;
            glyph.advance += scaled_trailing;
        }
    }
}

/// Applies post-compression residual spacing (`deficit > FIT_TEXT_RESIDUAL_FLOOR`): Word computes
/// per-gap spacing in whole twips (`1/20 pt`) across the `n - 1` inner gaps, doubles it on
/// full-width cells under `balanceSingleByteDoubleByteWidth`, and trims any overrun from the last
/// glyph's advance so the span still ends at `target`.
fn expand_compressed_residual(
    shaper: &Shaper<'_>,
    pieces: &mut [Piece],
    glyphs: &[(usize, bool)],
    deficit: Length,
    last_idx: usize,
    last_ext_auto: Length,
) {
    let inner = glyphs.get(..glyphs.len().saturating_sub(1)).unwrap_or(&[]);
    let gaps = i64::try_from(inner.len()).unwrap_or(0);
    let twip = Length::UNITS_PER_TWIP;
    let step = if deficit > FIT_TEXT_RESIDUAL_FLOOR && gaps > 0 {
        Length::from_units((deficit.units() / gaps / twip) * twip)
    } else {
        Length::ZERO
    };
    let balanced = shaper.settings().full_width_spacing == FullWidthSpacing::Twice;
    let mut added = Length::ZERO;
    if step > Length::ZERO {
        for &(idx, full) in inner {
            let Some(Piece::Glyph(glyph)) = pieces.get_mut(idx) else {
                continue;
            };
            let cells = if balanced && full { 2 } else { 1 };
            let extra = step * cells;
            shaper.record_own_width(glyph);
            glyph.advance += extra;
            if let Some(own) = shaper.settings().spacing_on_its_own(extra) {
                glyph.spacing += own;
            }
            added += extra;
        }
    }
    // Keep total span width equal to `target` (absorbs both under-shoot and balanced overrun).
    adjust_span_tail(shaper, pieces, last_idx, last_ext_auto, deficit - added);
}

/// Adjusts the final glyph's advance by `tail_adjust` (clamped so its own width stays non-negative)
/// so the fitted span ends at `target`.
fn adjust_span_tail(
    shaper: &Shaper<'_>,
    pieces: &mut [Piece],
    last_idx: usize,
    last_ext_auto: Length,
    tail_adjust: Length,
) {
    if tail_adjust != Length::ZERO
        && let Some(Piece::Glyph(last)) = pieces.get_mut(last_idx)
    {
        let min_delta = -(last.advance - last_ext_auto);
        let delta = tail_adjust.max(min_delta);
        shaper.record_own_width(last);
        last.advance += delta;
        if let Some(own) = shaper.settings().spacing_on_its_own(delta) {
            last.spacing += own;
        }
    }
}

/// Distributes `deficit` (`> 0`) across the `n - 1` inner character gaps of `indices`, weighting
/// full-width cells 2:1 when `balanceSingleByteDoubleByteWidth` is active and giving internal
/// East Asian auto-space a quarter-em share. Word quantizes the base per-unit character spacing
/// down to whole twips (`1/20 pt`), placing any remaining sub-twip rounding shortfall after the
/// last glyph so the span ends at `target`.
fn expand_span(
    shaper: &Shaper<'_>,
    pieces: &mut [Piece],
    glyphs: &[(usize, bool)],
    deficit: Length,
    last_idx: usize,
) {
    let balanced = shaper.settings().full_width_spacing == FullWidthSpacing::Twice;
    let inner = glyphs.get(..glyphs.len().saturating_sub(1)).unwrap_or(&[]);
    let weights: Vec<i64> = inner
        .iter()
        .map(|&(idx, full)| match pieces.get(idx) {
            Some(Piece::Glyph(g)) => gap_weight(g, full, balanced),
            _ => 0,
        })
        .collect();
    let total_weight: i64 = weights.iter().sum();
    if total_weight <= 0 {
        return;
    }
    // `weight` is in quarter-units (`FIT_TEXT_QUARTER_CELLS` = 1 half-cell / 1 character), so
    // `unit_twips` is the whole-twip spacing per character unit. When the deficit is below one
    // whole twip per unit, Word leaves the span unexpanded.
    let deficit_twips = deficit.units() / Length::UNITS_PER_TWIP;
    let unit_twips = (deficit_twips * FIT_TEXT_QUARTER_CELLS) / total_weight;
    if unit_twips <= 0 {
        return;
    }
    let mut added = Length::ZERO;
    for (&(idx, _), &weight) in inner.iter().zip(&weights) {
        let extra = Length::from_units(
            i64::try_from(div_round_i128(
                i128::from(unit_twips) * i128::from(Length::UNITS_PER_TWIP) * i128::from(weight),
                i128::from(FIT_TEXT_QUARTER_CELLS),
            ))
            .unwrap_or(0),
        );
        if extra == Length::ZERO {
            continue;
        }
        added += extra;
        if let Some(Piece::Glyph(glyph)) = pieces.get_mut(idx) {
            shaper.record_own_width(glyph);
            glyph.advance += extra;
            if let Some(own) = shaper.settings().spacing_on_its_own(extra) {
                glyph.spacing += own;
            }
        }
    }
    let remainder = deficit - added;
    if remainder > Length::ZERO
        && let Some(Piece::Glyph(last)) = pieces.get_mut(last_idx)
    {
        shaper.record_own_width(last);
        last.advance += remainder;
        if let Some(own) = shaper.settings().spacing_on_its_own(remainder) {
            last.spacing += own;
        }
    }
}

/// How many times `glyph` takes the `w:spacing` that its run had before the fit.
fn saved_spacing_cells(shaper: &Shaper<'_>, glyph: &crate::text::Glyph, full_width: bool) -> i64 {
    let twice = shaper.settings().full_width_spacing == FullWidthSpacing::Twice
        && full_width
        && !shaper.takes_half_cell(glyph);
    if twice { 2 } else { 1 }
}

/// Gap expansion weight in quarter-cells for `glyph`. A mark whose blank half the next mark closed
/// takes half the room of a whole one.
fn gap_weight(glyph: &crate::text::Glyph, full_width: bool, balanced: bool) -> i64 {
    let base = if balanced && full_width {
        2 * FIT_TEXT_QUARTER_CELLS
    } else {
        FIT_TEXT_QUARTER_CELLS
    };
    let base = if glyph.punctuation_half.is_shortened() {
        base / 2
    } else {
        base
    };
    let auto = if glyph.trailing_auto_space > Length::ZERO {
        if balanced { 2 } else { 1 }
    } else {
        0
    };
    base + auto
}

/// Marks every glyph in `span` with `group_id` and fixes spaces inside the span so line breaking
/// and justification treat the fitted span as an atomic unit. Its punctuation gives a line no room:
/// no mark shrinks or hangs, and the line doesn't count its blank half.
fn mark_span_pieces(pieces: &mut [Piece], span: &FitSpan, group_id: NonZeroU16) {
    for idx in span.start..span.end {
        if let Some(Piece::Glyph(glyph)) = pieces.get_mut(idx) {
            glyph.fit_text = Some(group_id);
            glyph.punctuation_half = PunctuationHalf::Absent;
            if glyph.ch.is_whitespace() {
                glyph.space = SpaceKind::Fixed;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{FIT_TEXT_QUARTER_CELLS, gap_weight};
    use crate::text::{FaceIndex, Glyph, PunctuationHalf};
    use f_office_units::Length;

    #[test]
    fn a_mark_without_its_blank_half_takes_half_the_room_of_a_fitted_span() {
        let mut mark = Glyph::plain(FaceIndex::nth(0), '」');
        assert_eq!(gap_weight(&mark, true, false), FIT_TEXT_QUARTER_CELLS);
        mark.punctuation_half = PunctuationHalf::OpenShortened(Length::from_units(5));
        assert_eq!(gap_weight(&mark, true, false), FIT_TEXT_QUARTER_CELLS / 2);
        assert_eq!(gap_weight(&mark, true, true), FIT_TEXT_QUARTER_CELLS);
    }
}
